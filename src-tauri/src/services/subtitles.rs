use futures_util::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

/// Hard cap for proxied subtitle downloads (5 MiB). Prevents an arbitrary HTTPS
/// URL from streaming an unbounded body into memory.
const MAX_SUBTITLE_BYTES: usize = 5 * 1024 * 1024;

static SRT_TS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{2}:\d{2}:\d{2}),(\d{3})").unwrap());

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubtitleTrack {
    pub id: String,
    #[serde(rename = "type")]
    pub track_type: String,
    pub language: String,
    pub label: String,
    pub provider: String,
    pub is_default: bool,
    pub vtt_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubtitleTrackListResponse {
    pub title: Option<String>,
    pub year: Option<i64>,
    pub imdb_id: Option<String>,
    pub stream_url: Option<String>,
    pub tracks: Vec<SubtitleTrack>,
}

pub fn normalize_lang_code(raw: &str) -> String {
    let clean = raw.trim().to_lowercase();
    match clean.as_str() {
        "eng" | "english" => "en".to_string(),
        "spa" | "spanish" => "es".to_string(),
        "fre" | "fra" | "french" => "fr".to_string(),
        "ger" | "deu" | "german" => "de".to_string(),
        "hin" | "hindi" => "hi".to_string(),
        "tam" | "tamil" => "ta".to_string(),
        "tel" | "telugu" => "te".to_string(),
        "mal" | "malayalam" => "ml".to_string(),
        "kan" | "kannada" => "kn".to_string(),
        "jpn" | "japanese" => "ja".to_string(),
        "kor" | "korean" => "ko".to_string(),
        "chi" | "zho" | "chinese" => "zh".to_string(),
        "ara" | "arabic" => "ar".to_string(),
        "por" | "pob" | "portuguese" => "pt".to_string(),
        "rus" | "russian" => "ru".to_string(),
        "ita" | "italian" => "it".to_string(),
        "dut" | "nld" | "dutch" => "nl".to_string(),
        "tur" | "turkish" => "tr".to_string(),
        "pol" | "polish" => "pl".to_string(),
        "ind" | "indonesian" => "id".to_string(),
        "ukr" | "ukrainian" => "uk".to_string(),
        "vie" | "vietnamese" => "vi".to_string(),
        "tha" | "thai" => "th".to_string(),
        "fas" | "persian" => "fa".to_string(),
        "ben" | "bengali" => "bn".to_string(),
        _ if clean.len() == 2 => clean,
        _ if clean.len() >= 2 => clean[..2].to_string(),
        _ => "en".to_string(),
    }
}

pub fn lang_display_name(code: &str) -> &'static str {
    match code {
        "en" => "English",
        "es" => "Spanish",
        "fr" => "French",
        "de" => "German",
        "hi" => "Hindi",
        "ta" => "Tamil",
        "te" => "Telugu",
        "ml" => "Malayalam",
        "kn" => "Kannada",
        "ja" => "Japanese",
        "ko" => "Korean",
        "zh" => "Chinese",
        "ar" => "Arabic",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "it" => "Italian",
        "nl" => "Dutch",
        "tr" => "Turkish",
        "pl" => "Polish",
        "id" => "Indonesian",
        "uk" => "Ukrainian",
        "vi" => "Vietnamese",
        "th" => "Thai",
        "fa" => "Persian",
        "bn" => "Bengali",
        _ => "Subtitles",
    }
}

/// Converts raw SRT or VTT subtitle text into standard W3C WebVTT.
pub fn convert_to_webvtt(raw: &str) -> String {
    let cleaned = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    if cleaned.trim_start().starts_with("WEBVTT") {
        return cleaned;
    }
    let converted = SRT_TS_RE.replace_all(&cleaned, "$1.$2");
    format!("WEBVTT\n\n{}\n", converted.trim())
}

pub fn generate_demo_vtt(title: Option<&str>) -> String {
    let safe_title = title.filter(|s| !s.trim().is_empty()).unwrap_or("Cineforge");
    format!(
        "WEBVTT - Cineforge Cinema Captions\n\n\
         1\n00:00:01.500 --> 00:00:05.000\n[Cineforge Stream: {safe_title}]\n\n\
         2\n00:00:06.000 --> 00:00:10.000\nSubtitles synchronized.\n"
    )
}

pub struct SubtitleService {
    client: reqwest::Client,
}

impl SubtitleService {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
            .build()
            .unwrap_or_default();
        Self { client }
    }

    pub async fn get_all_tracks(
        &self,
        title: Option<&str>,
        imdb_id: Option<&str>,
    ) -> Vec<SubtitleTrack> {
        let mut tracks = Vec::new();
        let mut seen_langs = HashSet::new();

        if let Some(raw_imdb) = imdb_id.filter(|s| !s.trim().is_empty()) {
            let clean_imdb = if raw_imdb.starts_with("tt") {
                raw_imdb.to_string()
            } else {
                format!("tt{raw_imdb}")
            };

            let url = format!(
                "https://opensubtitles-v3.strem.io/subtitles/movie/{}.json",
                clean_imdb
            );

            if let Ok(resp) = self.client.get(&url).send().await {
                if resp.status().is_success() {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(items) = json.get("subtitles").and_then(|s| s.as_array()) {
                            for item in items {
                                let raw_lang =
                                    item.get("lang").and_then(|v| v.as_str()).unwrap_or("eng");
                                let lang_code = normalize_lang_code(raw_lang);
                                if seen_langs.contains(&lang_code) {
                                    continue;
                                }
                                let Some(dl_url) = item.get("url").and_then(|v| v.as_str()) else {
                                    continue;
                                };
                                seen_langs.insert(lang_code.clone());
                                let sub_id = item
                                    .get("id")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string)
                                    .unwrap_or_else(|| tracks.len().to_string());

                                let clean_title = title.unwrap_or("Movie");
                                let mut built = reqwest::Url::parse_with_params(
                                    "http://localhost/api/subtitles/vtt",
                                    &[
                                        ("source", "stremio"),
                                        ("download_url", dl_url),
                                        ("sub_id", sub_id.as_str()),
                                        ("title", clean_title),
                                        ("lang", lang_code.as_str()),
                                    ],
                                )
                                .ok();
                                let vtt_url = built
                                    .take()
                                    .and_then(|u| {
                                        u.query().map(|q| format!("{}?{}", u.path(), q))
                                    })
                                    .unwrap_or_else(|| {
                                        format!("/api/subtitles/vtt?source=stremio&sub_id={sub_id}&lang={lang_code}")
                                    });

                                tracks.push(SubtitleTrack {
                                    id: format!("strem_{lang_code}_{sub_id}"),
                                    track_type: "external".to_string(),
                                    language: lang_code.clone(),
                                    label: lang_display_name(&lang_code).to_string(),
                                    provider: "opensubtitles".to_string(),
                                    is_default: lang_code == "en",
                                    vtt_url,
                                });
                            }
                        }
                    }
                }
            }
        }

        tracks
    }

    pub async fn download_and_convert_vtt(
        &self,
        source: &str,
        download_url: Option<&str>,
        title: Option<&str>,
    ) -> Result<String, String> {
        if source.eq_ignore_ascii_case("demo") {
            return Ok(generate_demo_vtt(title));
        }

        let Some(raw_url) = download_url.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err("Missing subtitle download_url parameter.".to_string());
        };

        let parsed = reqwest::Url::parse(raw_url)
            .map_err(|_| "Invalid subtitle download URL.".to_string())?;
        if parsed.scheme() != "https" {
            return Err("Only HTTPS subtitle sources are permitted.".to_string());
        }

        let resp = self
            .client
            .get(parsed)
            .send()
            .await
            .map_err(|e| format!("Failed to fetch subtitle file: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("Subtitle provider returned HTTP {}", resp.status()));
        }
        if resp
            .content_length()
            .map(|len| len > MAX_SUBTITLE_BYTES as u64)
            .unwrap_or(false)
        {
            return Err("Subtitle file is too large (max 5 MB).".to_string());
        }

        let mut body = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Failed to read subtitle response body: {e}"))?;
            if body.len() + chunk.len() > MAX_SUBTITLE_BYTES {
                return Err("Subtitle file is too large (max 5 MB).".to_string());
            }
            body.extend_from_slice(&chunk);
        }

        let text = String::from_utf8_lossy(&body);
        Ok(convert_to_webvtt(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_lang_code_and_display() {
        assert_eq!(normalize_lang_code("eng"), "en");
        assert_eq!(normalize_lang_code("hin"), "hi");
        assert_eq!(normalize_lang_code("tam"), "ta");
        assert_eq!(lang_display_name("en"), "English");
        assert_eq!(lang_display_name("hi"), "Hindi");
    }

    #[test]
    fn test_convert_srt_to_webvtt() {
        let srt = "\u{feff}1\r\n00:00:01,250 --> 00:00:04,500\r\nHello Cineforge!\r\n";
        let vtt = convert_to_webvtt(srt);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains("00:00:01.250 --> 00:00:04.500"));
        assert!(vtt.contains("Hello Cineforge!"));
    }
}
