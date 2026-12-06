use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;

use crate::models::metadata::{CastMember, MovieMetadata, TitleSearchResult};

const CINEMETA_BASE: &str = "https://v3-cinemeta.strem.io";
const CACHE_TTL_SECS: u64 = 600;

static YEAR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(19\d{2}|20\d{2})\b").unwrap());
static RUNTIME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)").unwrap());
static NON_ALNUM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^a-z0-9\s]").unwrap());

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CinemetaError {
    Upstream(String),
}

pub struct CinemetaService {
    http: reqwest::Client,
    search_cache: Arc<RwLock<HashMap<String, (u64, Vec<TitleSearchResult>)>>>,
    meta_cache: Arc<RwLock<HashMap<String, (u64, MovieMetadata)>>>,
    catalog_cache: Arc<RwLock<HashMap<String, (u64, Vec<MovieMetadata>)>>>,
}

impl Default for CinemetaService {
    fn default() -> Self {
        Self::new()
    }
}

impl CinemetaService {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(7))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            http,
            search_cache: Arc::new(RwLock::new(HashMap::new())),
            meta_cache: Arc::new(RwLock::new(HashMap::new())),
            catalog_cache: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub async fn get_catalog(
        &self,
        media_type: &str,
        catalog_id: &str,
    ) -> Result<Vec<MovieMetadata>, CinemetaError> {
        self.get_catalog_page(media_type, catalog_id, 1).await
    }

    pub async fn get_catalog_page(
        &self,
        media_type: &str,
        catalog_id: &str,
        page: i64,
    ) -> Result<Vec<MovieMetadata>, CinemetaError> {
        self.get_catalog_page_with_genre(media_type, catalog_id, page, None)
            .await
    }

    pub async fn get_catalog_page_with_genre(
        &self,
        media_type: &str,
        catalog_id: &str,
        page: i64,
        genre: Option<&str>,
    ) -> Result<Vec<MovieMetadata>, CinemetaError> {
        let cinemeta_type = to_cinemeta_type(media_type);
        let clean_catalog = match catalog_id.trim() {
            "year" => "year",
            "imdbRating" => "imdbRating",
            _ => "top",
        };
        let clean_genre = genre.map(str::trim).filter(|g| !g.is_empty());
        let page = page.max(1);
        let skip = (page - 1) * 50;
        let cache_key = format!(
            "{}:{}:{}:{}",
            cinemeta_type,
            clean_catalog,
            clean_genre.unwrap_or(""),
            page
        );
        let now = now_secs();

        {
            let cache = self.catalog_cache.read().await;
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if now.saturating_sub(*ts) < CACHE_TTL_SECS {
                    return Ok(cached.clone());
                }
            }
        }

        let url = match (clean_genre, skip) {
            (Some(g), 0) => format!(
                "{}/catalog/{}/{}/genre={}.json",
                CINEMETA_BASE,
                cinemeta_type,
                clean_catalog,
                g.replace(' ', "%20")
            ),
            (Some(g), s) => format!(
                "{}/catalog/{}/{}/genre={}&skip={}.json",
                CINEMETA_BASE,
                cinemeta_type,
                clean_catalog,
                g.replace(' ', "%20"),
                s
            ),
            (None, 0) => format!(
                "{}/catalog/{}/{}.json",
                CINEMETA_BASE, cinemeta_type, clean_catalog
            ),
            (None, s) => format!(
                "{}/catalog/{}/{}/skip={}.json",
                CINEMETA_BASE, cinemeta_type, clean_catalog, s
            ),
        };
        let resp = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| CinemetaError::Upstream(format!("Cinemeta catalog failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(CinemetaError::Upstream(format!(
                "Cinemeta catalog returned HTTP {}",
                resp.status()
            )));
        }

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| CinemetaError::Upstream(format!("Invalid Cinemeta JSON: {e}")))?;

        let parsed = parse_catalog_to_movie_metadata(&payload, cinemeta_type);
        {
            let mut cache = self.catalog_cache.write().await;
            cache.insert(cache_key, (now, parsed.clone()));
        }

        Ok(parsed)
    }

    pub async fn search_titles(
        &self,
        query: &str,
        media_type: Option<&str>,
    ) -> Result<Vec<TitleSearchResult>, CinemetaError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let type_filter = media_type.map(|t| t.trim().to_lowercase());
        let cache_key = format!(
            "{}:{}",
            type_filter.as_deref().unwrap_or("all"),
            trimmed.to_lowercase()
        );
        let now = now_secs();

        {
            let cache = self.search_cache.read().await;
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if now.saturating_sub(*ts) < CACHE_TTL_SECS {
                    return Ok(cached.clone());
                }
            }
        }

        let want_movie = matches!(type_filter.as_deref(), None | Some("all") | Some("movie"));
        let want_series = matches!(
            type_filter.as_deref(),
            None | Some("all") | Some("tv") | Some("series")
        );

        let encoded = urlencoding_encode(trimmed);
        let movie_fut = async {
            if want_movie {
                Some(
                    self.fetch_catalog_search("movie", &encoded)
                        .await,
                )
            } else {
                None
            }
        };
        let series_fut = async {
            if want_series {
                Some(
                    self.fetch_catalog_search("series", &encoded)
                        .await,
                )
            } else {
                None
            }
        };

        let (movie_res, series_res) = tokio::join!(movie_fut, series_fut);

        let mut combined = Vec::new();
        let mut any_success = false;
        let mut last_err: Option<CinemetaError> = None;

        for res in [movie_res, series_res].into_iter().flatten() {
            match res {
                Ok(items) => {
                    any_success = true;
                    combined.extend(items);
                }
                Err(err) => last_err = Some(err),
            }
        }

        if !any_success {
            return Err(last_err.unwrap_or_else(|| {
                CinemetaError::Upstream("Cinemeta search unavailable".to_string())
            }));
        }

        let filtered = score_and_filter_results(trimmed, combined);
        {
            let mut cache = self.search_cache.write().await;
            cache.insert(cache_key, (now, filtered.clone()));
        }

        Ok(filtered)
    }

    pub async fn get_meta(
        &self,
        media_type: &str,
        imdb_id: &str,
    ) -> Result<Option<MovieMetadata>, CinemetaError> {
        let clean_id = imdb_id.trim();
        if clean_id.is_empty() {
            return Ok(None);
        }

        let cinemeta_type = to_cinemeta_type(media_type);
        let cache_key = format!("{}:{}", cinemeta_type, clean_id);
        let now = now_secs();

        {
            let cache = self.meta_cache.read().await;
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if now.saturating_sub(*ts) < CACHE_TTL_SECS {
                    return Ok(Some(cached.clone()));
                }
            }
        }

        let url = format!("{}/meta/{}/{}.json", CINEMETA_BASE, cinemeta_type, clean_id);
        let resp = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| CinemetaError::Upstream(format!("Cinemeta request failed: {e}")))?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(CinemetaError::Upstream(format!(
                "Cinemeta meta returned HTTP {}",
                resp.status()
            )));
        }

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| CinemetaError::Upstream(format!("Invalid Cinemeta JSON: {e}")))?;

        let Some(meta_val) = payload.get("meta").filter(|v| v.is_object()) else {
            return Ok(None);
        };

        let parsed = parse_meta_to_movie_metadata(meta_val);
        {
            let mut cache = self.meta_cache.write().await;
            cache.insert(cache_key, (now, parsed.clone()));
        }

        Ok(Some(parsed))
    }

    async fn fetch_catalog_search(
        &self,
        cinemeta_type: &str,
        encoded_query: &str,
    ) -> Result<Vec<TitleSearchResult>, CinemetaError> {
        let url = format!(
            "{}/catalog/{}/top/search={}.json",
            CINEMETA_BASE, cinemeta_type, encoded_query
        );
        let resp = self
            .http
            .get(&url)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| CinemetaError::Upstream(format!("Cinemeta search failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(CinemetaError::Upstream(format!(
                "Cinemeta catalog returned HTTP {}",
                resp.status()
            )));
        }

        let payload: Value = resp
            .json()
            .await
            .map_err(|e| CinemetaError::Upstream(format!("Invalid Cinemeta JSON: {e}")))?;

        Ok(parse_catalog_search_payload(&payload, cinemeta_type))
    }
}

pub fn normalize_media_type(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "series" | "tv" => "tv".to_string(),
        _ => "movie".to_string(),
    }
}

pub fn to_cinemeta_type(media_type: &str) -> &'static str {
    match media_type.trim().to_lowercase().as_str() {
        "series" | "tv" => "series",
        _ => "movie",
    }
}

pub fn parse_year(val: Option<&Value>) -> Option<String> {
    let text = match val? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    YEAR_RE.find(&text).map(|m| m.as_str().to_string())
}

pub fn parse_rating(val: Option<&Value>) -> Option<f64> {
    match val? {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite() && *v > 0.0),
        Value::String(s) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0),
        _ => None,
    }
}

pub fn parse_runtime_minutes(val: Option<&Value>) -> Option<i64> {
    match val? {
        Value::Number(n) => n.as_i64().filter(|v| *v > 0),
        Value::String(s) => RUNTIME_RE
            .captures(s)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .filter(|v| *v > 0),
        _ => None,
    }
}

fn non_empty_str(val: Option<&Value>) -> Option<String> {
    val.and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn string_vec(val: Option<&Value>) -> Vec<String> {
    val.and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_catalog_search_payload(payload: &Value, default_type: &str) -> Vec<TitleSearchResult> {
    let Some(metas) = payload.get("metas").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(metas.len());
    for item in metas {
        let Some(title) = non_empty_str(item.get("name")) else {
            continue;
        };
        let raw_type = non_empty_str(item.get("type")).unwrap_or_else(|| default_type.to_string());
        let media_type = normalize_media_type(&raw_type);
        let imdb_id = non_empty_str(item.get("imdb_id")).or_else(|| non_empty_str(item.get("id")));
        let tmdb_id = item.get("moviedb_id").and_then(|v| v.as_i64());
        let year = parse_year(item.get("releaseInfo")).or_else(|| parse_year(item.get("year")));
        let id = imdb_id
            .as_ref()
            .map(|id| format!("cinemeta:{}:{}", media_type, id))
            .unwrap_or_else(|| format!("cinemeta:{}:{}", media_type, normalize_title(&title)));

        out.push(TitleSearchResult {
            id,
            imdb_id,
            tmdb_id,
            title,
            original_title: None,
            media_type,
            year,
            release_date: non_empty_str(item.get("released")),
            poster_url: non_empty_str(item.get("poster")),
            backdrop_url: non_empty_str(item.get("background")),
            overview: non_empty_str(item.get("description")),
            rating: parse_rating(item.get("imdbRating")),
            vote_count: None,
            source: "cinemeta".to_string(),
        });
    }
    out
}

pub fn parse_catalog_to_movie_metadata(payload: &Value, default_type: &str) -> Vec<MovieMetadata> {
    let Some(metas) = payload.get("metas").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    metas
        .iter()
        .filter_map(|item| {
            let mut meta = parse_meta_to_movie_metadata(item);
            if meta.title.is_empty() {
                return None;
            }
            if meta.media_type.is_none() {
                meta.media_type = Some(normalize_media_type(default_type));
            }
            Some(meta)
        })
        .collect()
}

pub fn parse_meta_to_movie_metadata(meta: &Value) -> MovieMetadata {
    let title = non_empty_str(meta.get("name")).unwrap_or_default();
    let media_type = non_empty_str(meta.get("type")).map(|t| normalize_media_type(&t));
    let imdb_id = non_empty_str(meta.get("imdb_id")).or_else(|| non_empty_str(meta.get("id")));
    let tmdb_id = meta.get("moviedb_id").and_then(|v| v.as_i64());
    let year = parse_year(meta.get("releaseInfo")).or_else(|| parse_year(meta.get("year")));
    let genres = {
        let g = string_vec(meta.get("genres"));
        if g.is_empty() {
            string_vec(meta.get("genre"))
        } else {
            g
        }
    };
    let directors = string_vec(meta.get("director"));
    let cast = string_vec(meta.get("cast"))
        .into_iter()
        .map(|name| CastMember {
            name,
            character: String::new(),
            profile_path: None,
            profile_url: None,
        })
        .collect();

    MovieMetadata {
        tmdb_id,
        imdb_id,
        media_type,
        title,
        original_title: None,
        overview: non_empty_str(meta.get("description")),
        release_date: non_empty_str(meta.get("released")),
        year,
        rating: parse_rating(meta.get("imdbRating")),
        vote_count: None,
        runtime: parse_runtime_minutes(meta.get("runtime")),
        genres,
        poster_url: non_empty_str(meta.get("poster")),
        backdrop_url: non_empty_str(meta.get("background")),
        logo_url: non_empty_str(meta.get("logo")),
        trailer_key: None,
        directors,
        cast,
        source: "cinemeta".to_string(),
    }
}

fn normalize_title(s: &str) -> String {
    let lower = s.to_lowercase().replace('&', " and ");
    let cleaned = NON_ALNUM_RE.replace_all(&lower, " ");
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_query_parts(query: &str) -> (String, Option<i32>) {
    let mut query_year: Option<i32> = None;
    let stripped = YEAR_RE.replace_all(query, |caps: &regex::Captures| {
        if query_year.is_none() {
            query_year = caps.get(1).and_then(|m| m.as_str().parse::<i32>().ok());
        }
        " "
    });
    let clean = normalize_title(&stripped);
    if clean.is_empty() {
        // Query itself was a year (e.g. "1983" or "2012")
        (normalize_title(query), None)
    } else {
        (clean, query_year)
    }
}

fn dice_similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.len() < 2 || b_chars.len() < 2 {
        return if a == b { 1.0 } else { 0.0 };
    }

    let a_bigrams: HashSet<(char, char)> = a_chars.windows(2).map(|w| (w[0], w[1])).collect();
    let b_bigrams: HashSet<(char, char)> = b_chars.windows(2).map(|w| (w[0], w[1])).collect();
    let overlap = a_bigrams.intersection(&b_bigrams).count();
    (2.0 * overlap as f64) / ((a_bigrams.len() + b_bigrams.len()) as f64)
}

/// Filters and ranks Cinemeta catalog hits using normalized full-title similarity
/// and optional year evidence, dropping unrelated results.
pub fn score_and_filter_results(
    query: &str,
    candidates: Vec<TitleSearchResult>,
) -> Vec<TitleSearchResult> {
    let (clean_q, query_year) = extract_query_parts(query);
    if clean_q.is_empty() {
        return Vec::new();
    }
    let q_tokens: Vec<&str> = clean_q.split_whitespace().collect();

    let mut scored: Vec<(i32, TitleSearchResult)> = candidates
        .into_iter()
        .filter_map(|cand| {
            let cand_norm = normalize_title(&cand.title);
            if cand_norm.is_empty() {
                return None;
            }

            let cand_tokens: HashSet<&str> = cand_norm.split_whitespace().collect();
            let token_hits = q_tokens.iter().filter(|t| cand_tokens.contains(**t)).count();
            let token_coverage = token_hits as f64 / q_tokens.len() as f64;
            let dice = dice_similarity(&clean_q, &cand_norm);

            let base_score: i32 = if cand_norm == clean_q {
                100
            } else if cand_norm.starts_with(&format!("{clean_q} ")) {
                88
            } else if cand_norm.contains(&clean_q) && token_coverage >= 1.0 {
                78
            } else if dice >= 0.58 && token_coverage >= 0.75 {
                (dice * 75.0) as i32
            } else {
                return None;
            };

            let mut total_score = base_score;
            if let (Some(qy), Some(cy_str)) = (query_year, cand.year.as_deref()) {
                if let Ok(cy) = cy_str.parse::<i32>() {
                    let diff = (qy - cy).abs();
                    if diff == 0 {
                        total_score += 18;
                    } else if diff == 1 {
                        total_score += 6;
                    } else if base_score < 95 {
                        total_score -= 35;
                    }
                }
            }

            if total_score < 45 {
                return None;
            }
            if cand.poster_url.is_some() {
                total_score += 2;
            }

            Some((total_score, cand))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, item)| item).collect()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn urlencoding_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_series_type_normalized_to_tv_and_year_range_parsed() {
        let payload = json!({
            "metas": [
                {
                    "id": "tt0903747",
                    "imdb_id": "tt0903747",
                    "type": "series",
                    "name": "Breaking Bad",
                    "releaseInfo": "2008-2013",
                    "poster": "https://images.metahub.space/poster/small/tt0903747/img",
                    "background": "https://images.metahub.space/background/medium/tt0903747/img"
                }
            ]
        });

        let parsed = parse_catalog_search_payload(&payload, "series");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].media_type, "tv");
        assert_eq!(parsed[0].imdb_id.as_deref(), Some("tt0903747"));
        assert_eq!(parsed[0].tmdb_id, None);
        assert_eq!(parsed[0].year.as_deref(), Some("2008"));
        assert_eq!(parsed[0].source, "cinemeta");
        assert_eq!(to_cinemeta_type(&parsed[0].media_type), "series");
    }

    #[test]
    fn test_strict_title_matching_drops_unrelated_and_uses_year_evidence() {
        let candidates = vec![
            TitleSearchResult {
                id: "cinemeta:movie:tt1160419".to_string(),
                imdb_id: Some("tt1160419".to_string()),
                tmdb_id: Some(438631),
                title: "Dune".to_string(),
                original_title: None,
                media_type: "movie".to_string(),
                year: Some("2021".to_string()),
                release_date: None,
                poster_url: Some("https://img/2021.jpg".to_string()),
                backdrop_url: None,
                overview: None,
                rating: None,
                vote_count: None,
                source: "cinemeta".to_string(),
            },
            TitleSearchResult {
                id: "cinemeta:movie:tt0087182".to_string(),
                imdb_id: Some("tt0087182".to_string()),
                tmdb_id: Some(841),
                title: "Dune".to_string(),
                original_title: None,
                media_type: "movie".to_string(),
                year: Some("1984".to_string()),
                release_date: None,
                poster_url: Some("https://img/1984.jpg".to_string()),
                backdrop_url: None,
                overview: None,
                rating: None,
                vote_count: None,
                source: "cinemeta".to_string(),
            },
            TitleSearchResult {
                id: "cinemeta:movie:tt9999999".to_string(),
                imdb_id: Some("tt9999999".to_string()),
                tmdb_id: None,
                title: "Sand Planet Chronicles of the Desert".to_string(),
                original_title: None,
                media_type: "movie".to_string(),
                year: Some("2021".to_string()),
                release_date: None,
                poster_url: None,
                backdrop_url: None,
                overview: None,
                rating: None,
                vote_count: None,
                source: "cinemeta".to_string(),
            },
        ];

        let matched = score_and_filter_results("Dune 2021", candidates);
        assert_eq!(matched.len(), 2);
        assert_eq!(matched[0].year.as_deref(), Some("2021"));
        assert_eq!(matched[1].year.as_deref(), Some("1984"));

        // Unrelated titles sharing only a loose token must not pass
        let loose = vec![TitleSearchResult {
            id: "cinemeta:movie:tt0000001".to_string(),
            imdb_id: Some("tt0000001".to_string()),
            tmdb_id: None,
            title: "The Dark Night of the Soul".to_string(),
            original_title: None,
            media_type: "movie".to_string(),
            year: Some("2008".to_string()),
            release_date: None,
            poster_url: None,
            backdrop_url: None,
            overview: None,
            rating: None,
            vote_count: None,
            source: "cinemeta".to_string(),
        }];
        let none = score_and_filter_results("Dark Knight", loose);
        assert!(none.is_empty());
    }

    #[test]
    fn test_parse_meta_extracts_imdb_tmdb_logo_and_cast_names() {
        let meta = json!({
            "id": "tt0816692",
            "imdb_id": "tt0816692",
            "moviedb_id": 157336,
            "type": "movie",
            "name": "Interstellar",
            "releaseInfo": "2014",
            "imdbRating": "8.7",
            "runtime": "169 min",
            "description": "Explorers travel through a wormhole.",
            "genres": ["Adventure", "Sci-Fi"],
            "director": ["Christopher Nolan"],
            "cast": ["Matthew McConaughey", "Anne Hathaway"],
            "poster": "https://images.metahub.space/poster/small/tt0816692/img",
            "background": "https://images.metahub.space/background/medium/tt0816692/img",
            "logo": "https://images.metahub.space/logo/medium/tt0816692/img"
        });

        let parsed = parse_meta_to_movie_metadata(&meta);
        assert_eq!(parsed.title, "Interstellar");
        assert_eq!(parsed.imdb_id.as_deref(), Some("tt0816692"));
        assert_eq!(parsed.tmdb_id, Some(157336));
        assert_eq!(parsed.year.as_deref(), Some("2014"));
        assert_eq!(parsed.rating, Some(8.7));
        assert_eq!(parsed.runtime, Some(169));
        assert_eq!(parsed.genres, vec!["Adventure", "Sci-Fi"]);
        assert_eq!(parsed.directors, vec!["Christopher Nolan"]);
        assert_eq!(
            parsed.logo_url.as_deref(),
            Some("https://images.metahub.space/logo/medium/tt0816692/img")
        );
        assert_eq!(parsed.cast.len(), 2);
        assert_eq!(parsed.cast[0].name, "Matthew McConaughey");
        assert_eq!(parsed.cast[0].profile_url, None);
        assert_eq!(parsed.source, "cinemeta");
    }

    #[test]
    fn test_parse_meta_handles_missing_fields_gracefully() {
        let sparse = json!({
            "id": "tt9999999",
            "type": "series",
            "name": "Sparse Show"
        });
        let parsed = parse_meta_to_movie_metadata(&sparse);
        assert_eq!(parsed.title, "Sparse Show");
        assert_eq!(parsed.media_type.as_deref(), Some("tv"));
        assert_eq!(parsed.imdb_id.as_deref(), Some("tt9999999"));
        assert_eq!(parsed.tmdb_id, None);
        assert_eq!(parsed.year, None);
        assert_eq!(parsed.rating, None);
        assert_eq!(parsed.runtime, None);
        assert!(parsed.cast.is_empty());
        assert_eq!(parsed.logo_url, None);
    }

    #[test]
    fn test_parse_catalog_to_movie_metadata_normalizes_series_to_tv() {
        let payload = json!({
            "metas": [
                {
                    "id": "tt0903747",
                    "type": "series",
                    "name": "Breaking Bad",
                    "releaseInfo": "2008-2013",
                    "imdbRating": "9.5",
                    "poster": "https://images.metahub.space/poster/small/tt0903747/img",
                    "background": "https://images.metahub.space/background/medium/tt0903747/img"
                }
            ]
        });
        let items = parse_catalog_to_movie_metadata(&payload, "series");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Breaking Bad");
        assert_eq!(items[0].media_type.as_deref(), Some("tv"));
        assert_eq!(items[0].year.as_deref(), Some("2008"));
        assert_eq!(items[0].rating, Some(9.5));
        assert_eq!(items[0].source, "cinemeta");
    }
}
