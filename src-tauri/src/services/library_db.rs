use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WatchHistoryItem {
    pub title: String,
    #[serde(default)]
    pub clean_title: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub poster_url: Option<String>,
    #[serde(default)]
    pub backdrop_url: Option<String>,
    #[serde(default)]
    pub stream_url: String,
    #[serde(default)]
    pub candidate_title: Option<String>,
    #[serde(default)]
    pub candidate_id: Option<String>,
    #[serde(default)]
    pub source_bot: Option<String>,
    #[serde(default)]
    pub start_payload: Option<String>,
    #[serde(default)]
    pub file_size: Option<String>,
    #[serde(default)]
    pub quality: Option<String>,
    #[serde(default)]
    pub progress_seconds: f64,
    #[serde(default)]
    pub duration_seconds: f64,
    #[serde(default)]
    pub progress_percent: i64,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WatchlistItem {
    pub title: String,
    #[serde(default)]
    pub clean_title: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub rating: Option<String>,
    #[serde(default)]
    pub poster_url: Option<String>,
    #[serde(default)]
    pub backdrop_url: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationResult {
    pub history_migrated: usize,
    pub watchlist_migrated: usize,
}

#[derive(Debug, Clone)]
pub struct LibraryDbService {
    db_path: PathBuf,
    conn: Arc<Mutex<Connection>>,
}

pub fn normalize_profile_key(profile: Option<&str>) -> String {
    let trimmed = profile.unwrap_or("").trim();
    if trimmed.is_empty() {
        "local".to_string()
    } else {
        trimmed.to_string()
    }
}

fn title_key(title: &str) -> String {
    title.trim().to_lowercase()
}

fn current_iso_timestamp() -> String {
    // Format seconds since UNIX epoch as a sortable ISO-like UTC string without extra dependencies
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs:012}")
}

impl LibraryDbService {
    pub fn new() -> Result<Self, String> {
        let dir = crate::services::storage::get_storage_dir();
        let db_path = dir.join("cineforge_library.db");
        Self::new_with_path(db_path)
    }

    pub fn new_with_path(db_path: PathBuf) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create app data directory: {e}"))?;
        }
        let conn = Connection::open(&db_path)
            .map_err(|e| format!("Failed to open SQLite database {}: {e}", db_path.display()))?;

        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS watch_history (
                profile_key TEXT NOT NULL,
                title_key TEXT NOT NULL,
                title TEXT NOT NULL,
                clean_title TEXT,
                year TEXT,
                poster_url TEXT,
                backdrop_url TEXT,
                stream_url TEXT NOT NULL DEFAULT '',
                candidate_title TEXT,
                candidate_id TEXT,
                source_bot TEXT,
                start_payload TEXT,
                file_size TEXT,
                quality TEXT,
                progress_seconds REAL NOT NULL DEFAULT 0,
                duration_seconds REAL NOT NULL DEFAULT 0,
                progress_percent INTEGER NOT NULL DEFAULT 0,
                completed INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (profile_key, title_key)
            );

            CREATE INDEX IF NOT EXISTS idx_watch_history_profile_updated
                ON watch_history(profile_key, updated_at DESC);

            CREATE TABLE IF NOT EXISTS watchlist (
                profile_key TEXT NOT NULL,
                title_key TEXT NOT NULL,
                title TEXT NOT NULL,
                clean_title TEXT,
                year TEXT,
                rating TEXT,
                poster_url TEXT,
                backdrop_url TEXT,
                overview TEXT,
                genres_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                PRIMARY KEY (profile_key, title_key)
            );

            CREATE INDEX IF NOT EXISTS idx_watchlist_profile_created
                ON watchlist(profile_key, created_at DESC);
            ",
        )
        .map_err(|e| format!("Failed to initialize SQLite schema: {e}"))?;

        Ok(Self {
            db_path,
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn db_path(&self) -> &PathBuf {
        &self.db_path
    }

    pub fn get_watch_history(&self, profile: Option<&str>) -> Result<Vec<WatchHistoryItem>, String> {
        let profile_key = normalize_profile_key(profile);
        let conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT title, clean_title, year, poster_url, backdrop_url, stream_url,
                        candidate_title, candidate_id, source_bot, start_payload,
                        file_size, quality, progress_seconds, duration_seconds,
                        progress_percent, completed, updated_at
                 FROM watch_history
                 WHERE profile_key = ?1
                 ORDER BY updated_at DESC",
            )
            .map_err(|e| format!("Failed to prepare history query: {e}"))?;

        let rows = stmt
            .query_map(params![profile_key], |row| {
                Ok(WatchHistoryItem {
                    title: row.get(0)?,
                    clean_title: row.get(1)?,
                    year: row.get(2)?,
                    poster_url: row.get(3)?,
                    backdrop_url: row.get(4)?,
                    stream_url: row.get(5)?,
                    candidate_title: row.get(6)?,
                    candidate_id: row.get(7)?,
                    source_bot: row.get(8)?,
                    start_payload: row.get(9)?,
                    file_size: row.get(10)?,
                    quality: row.get(11)?,
                    progress_seconds: row.get(12)?,
                    duration_seconds: row.get(13)?,
                    progress_percent: row.get(14)?,
                    completed: row.get::<_, i64>(15)? != 0,
                    updated_at: row.get(16)?,
                })
            })
            .map_err(|e| format!("Failed to query watch history: {e}"))?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|e| format!("Failed to read history row: {e}"))?);
        }
        Ok(items)
    }

    pub fn upsert_watch_history(
        &self,
        profile: Option<&str>,
        mut item: WatchHistoryItem,
    ) -> Result<WatchHistoryItem, String> {
        let profile_key = normalize_profile_key(profile);
        let key = title_key(&item.title);
        if key.is_empty() {
            return Err("Title cannot be empty".to_string());
        }
        if item.updated_at.trim().is_empty() {
            item.updated_at = current_iso_timestamp();
        }
        if item.progress_percent == 0 && item.duration_seconds > 0.0 {
            item.progress_percent = ((item.progress_seconds / item.duration_seconds) * 100.0)
                .round()
                .clamp(0.0, 100.0) as i64;
        }

        let conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO watch_history (
                profile_key, title_key, title, clean_title, year, poster_url, backdrop_url,
                stream_url, candidate_title, candidate_id, source_bot, start_payload,
                file_size, quality, progress_seconds, duration_seconds, progress_percent,
                completed, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
             ON CONFLICT(profile_key, title_key) DO UPDATE SET
                title = excluded.title,
                clean_title = COALESCE(excluded.clean_title, watch_history.clean_title),
                year = COALESCE(excluded.year, watch_history.year),
                poster_url = COALESCE(excluded.poster_url, watch_history.poster_url),
                backdrop_url = COALESCE(excluded.backdrop_url, watch_history.backdrop_url),
                stream_url = CASE WHEN excluded.stream_url != '' THEN excluded.stream_url ELSE watch_history.stream_url END,
                candidate_title = COALESCE(excluded.candidate_title, watch_history.candidate_title),
                candidate_id = COALESCE(excluded.candidate_id, watch_history.candidate_id),
                source_bot = COALESCE(excluded.source_bot, watch_history.source_bot),
                start_payload = COALESCE(excluded.start_payload, watch_history.start_payload),
                file_size = COALESCE(excluded.file_size, watch_history.file_size),
                quality = COALESCE(excluded.quality, watch_history.quality),
                progress_seconds = excluded.progress_seconds,
                duration_seconds = excluded.duration_seconds,
                progress_percent = excluded.progress_percent,
                completed = excluded.completed,
                updated_at = excluded.updated_at",
            params![
                profile_key,
                key,
                item.title,
                item.clean_title,
                item.year,
                item.poster_url,
                item.backdrop_url,
                item.stream_url,
                item.candidate_title,
                item.candidate_id,
                item.source_bot,
                item.start_payload,
                item.file_size,
                item.quality,
                item.progress_seconds,
                item.duration_seconds,
                item.progress_percent,
                if item.completed { 1 } else { 0 },
                item.updated_at,
            ],
        )
        .map_err(|e| format!("Failed to upsert watch history: {e}"))?;

        Ok(item)
    }

    pub fn delete_watch_history(&self, profile: Option<&str>, title: &str) -> Result<bool, String> {
        let profile_key = normalize_profile_key(profile);
        let key = title_key(title);
        let conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        let deleted = conn
            .execute(
                "DELETE FROM watch_history WHERE profile_key = ?1 AND title_key = ?2",
                params![profile_key, key],
            )
            .map_err(|e| format!("Failed to delete watch history: {e}"))?;
        Ok(deleted > 0)
    }

    pub fn clear_watch_history(&self, profile: Option<&str>) -> Result<usize, String> {
        let profile_key = normalize_profile_key(profile);
        let conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        let deleted = conn
            .execute(
                "DELETE FROM watch_history WHERE profile_key = ?1",
                params![profile_key],
            )
            .map_err(|e| format!("Failed to clear watch history: {e}"))?;
        Ok(deleted)
    }

    pub fn get_watchlist(&self, profile: Option<&str>) -> Result<Vec<WatchlistItem>, String> {
        let profile_key = normalize_profile_key(profile);
        let conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT title, clean_title, year, rating, poster_url, backdrop_url, overview, genres_json, created_at
                 FROM watchlist
                 WHERE profile_key = ?1
                 ORDER BY created_at DESC",
            )
            .map_err(|e| format!("Failed to prepare watchlist query: {e}"))?;

        let rows = stmt
            .query_map(params![profile_key], |row| {
                let genres_json: String = row.get(7)?;
                let genres: Vec<String> = serde_json::from_str(&genres_json).unwrap_or_default();
                Ok(WatchlistItem {
                    title: row.get(0)?,
                    clean_title: row.get(1)?,
                    year: row.get(2)?,
                    rating: row.get(3)?,
                    poster_url: row.get(4)?,
                    backdrop_url: row.get(5)?,
                    overview: row.get(6)?,
                    genres,
                    created_at: row.get(8)?,
                })
            })
            .map_err(|e| format!("Failed to query watchlist: {e}"))?;

        let mut items = Vec::new();
        for row in rows {
            items.push(row.map_err(|e| format!("Failed to read watchlist row: {e}"))?);
        }
        Ok(items)
    }

    pub fn upsert_watchlist(
        &self,
        profile: Option<&str>,
        mut item: WatchlistItem,
    ) -> Result<WatchlistItem, String> {
        let profile_key = normalize_profile_key(profile);
        let key = title_key(&item.title);
        if key.is_empty() {
            return Err("Title cannot be empty".to_string());
        }
        if item.created_at.trim().is_empty() {
            item.created_at = current_iso_timestamp();
        }
        let genres_json =
            serde_json::to_string(&item.genres).unwrap_or_else(|_| "[]".to_string());

        let conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        conn.execute(
            "INSERT INTO watchlist (
                profile_key, title_key, title, clean_title, year, rating, poster_url,
                backdrop_url, overview, genres_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(profile_key, title_key) DO UPDATE SET
                title = excluded.title,
                clean_title = COALESCE(excluded.clean_title, watchlist.clean_title),
                year = COALESCE(excluded.year, watchlist.year),
                rating = COALESCE(excluded.rating, watchlist.rating),
                poster_url = COALESCE(excluded.poster_url, watchlist.poster_url),
                backdrop_url = COALESCE(excluded.backdrop_url, watchlist.backdrop_url),
                overview = COALESCE(excluded.overview, watchlist.overview),
                genres_json = excluded.genres_json",
            params![
                profile_key,
                key,
                item.title,
                item.clean_title,
                item.year,
                item.rating,
                item.poster_url,
                item.backdrop_url,
                item.overview,
                genres_json,
                item.created_at,
            ],
        )
        .map_err(|e| format!("Failed to upsert watchlist item: {e}"))?;

        Ok(item)
    }

    pub fn delete_watchlist(&self, profile: Option<&str>, title: &str) -> Result<bool, String> {
        let profile_key = normalize_profile_key(profile);
        let key = title_key(title);
        let conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        let deleted = conn
            .execute(
                "DELETE FROM watchlist WHERE profile_key = ?1 AND title_key = ?2",
                params![profile_key, key],
            )
            .map_err(|e| format!("Failed to delete watchlist item: {e}"))?;
        Ok(deleted > 0)
    }

    /// One-time idempotent migration from legacy localStorage items into SQLite.
    /// Existing SQLite entries are preserved (INSERT OR IGNORE).
    pub fn migrate_legacy_items(
        &self,
        profile: Option<&str>,
        history: Vec<WatchHistoryItem>,
        watchlist: Vec<WatchlistItem>,
    ) -> Result<MigrationResult, String> {
        let profile_key = normalize_profile_key(profile);
        let mut conn = self.conn.lock().map_err(|_| "SQLite lock poisoned".to_string())?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed to start migration transaction: {e}"))?;

        let mut history_migrated = 0usize;
        for mut item in history {
            let key = title_key(&item.title);
            if key.is_empty() {
                continue;
            }
            if item.updated_at.trim().is_empty() {
                item.updated_at = current_iso_timestamp();
            }
            let inserted = tx
                .execute(
                    "INSERT OR IGNORE INTO watch_history (
                        profile_key, title_key, title, clean_title, year, poster_url, backdrop_url,
                        stream_url, candidate_title, candidate_id, source_bot, start_payload,
                        file_size, quality, progress_seconds, duration_seconds, progress_percent,
                        completed, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
                    params![
                        profile_key,
                        key,
                        item.title,
                        item.clean_title,
                        item.year,
                        item.poster_url,
                        item.backdrop_url,
                        item.stream_url,
                        item.candidate_title,
                        item.candidate_id,
                        item.source_bot,
                        item.start_payload,
                        item.file_size,
                        item.quality,
                        item.progress_seconds,
                        item.duration_seconds,
                        item.progress_percent,
                        if item.completed { 1 } else { 0 },
                        item.updated_at,
                    ],
                )
                .map_err(|e| format!("Failed to migrate history item: {e}"))?;
            history_migrated += inserted;
        }

        let mut watchlist_migrated = 0usize;
        for mut item in watchlist {
            let key = title_key(&item.title);
            if key.is_empty() {
                continue;
            }
            if item.created_at.trim().is_empty() {
                item.created_at = current_iso_timestamp();
            }
            let genres_json =
                serde_json::to_string(&item.genres).unwrap_or_else(|_| "[]".to_string());
            let inserted = tx
                .execute(
                    "INSERT OR IGNORE INTO watchlist (
                        profile_key, title_key, title, clean_title, year, rating, poster_url,
                        backdrop_url, overview, genres_json, created_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        profile_key,
                        key,
                        item.title,
                        item.clean_title,
                        item.year,
                        item.rating,
                        item.poster_url,
                        item.backdrop_url,
                        item.overview,
                        genres_json,
                        item.created_at,
                    ],
                )
                .map_err(|e| format!("Failed to migrate watchlist item: {e}"))?;
            watchlist_migrated += inserted;
        }

        tx.commit()
            .map_err(|e| format!("Failed to commit migration transaction: {e}"))?;

        Ok(MigrationResult {
            history_migrated,
            watchlist_migrated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("cineforge_test_{name}_{nanos}.db"))
    }

    #[test]
    fn test_sqlite_history_and_watchlist_crud() {
        let path = temp_db_path("crud");
        let db = LibraryDbService::new_with_path(path.clone()).expect("open db");

        let saved = db
            .upsert_watch_history(
                Some("local"),
                WatchHistoryItem {
                    title: "Inception".to_string(),
                    clean_title: Some("Inception".to_string()),
                    year: Some("2010".to_string()),
                    poster_url: None,
                    backdrop_url: None,
                    stream_url: "http://127.0.0.1:9999/api/stream/rust/1?hash=test".to_string(),
                    candidate_title: Some("Inception 1080p".to_string()),
                    candidate_id: Some("cand_1".to_string()),
                    source_bot: Some("Spoty_xbot".to_string()),
                    start_payload: None,
                    file_size: Some("2.1 GB".to_string()),
                    quality: Some("1080p".to_string()),
                    progress_seconds: 120.0,
                    duration_seconds: 600.0,
                    progress_percent: 20,
                    completed: false,
                    updated_at: "2026-11-25T10:00:00Z".to_string(),
                },
            )
            .expect("upsert history");
        assert_eq!(saved.title, "Inception");

        let list = db.get_watch_history(Some("local")).expect("get history");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].progress_seconds, 120.0);

        assert!(db.delete_watch_history(Some("local"), "inception").expect("delete"));
        assert!(db.get_watch_history(Some("local")).expect("empty").is_empty());

        db.upsert_watchlist(
            Some("local"),
            WatchlistItem {
                title: "Interstellar".to_string(),
                clean_title: Some("Interstellar".to_string()),
                year: Some("2014".to_string()),
                rating: Some("8.7".to_string()),
                poster_url: None,
                backdrop_url: None,
                overview: Some("Space".to_string()),
                genres: vec!["Sci-Fi".to_string()],
                created_at: "2026-11-25T10:00:00Z".to_string(),
            },
        )
        .expect("upsert watchlist");

        let wl = db.get_watchlist(Some("local")).expect("get watchlist");
        assert_eq!(wl.len(), 1);
        assert_eq!(wl[0].genres, vec!["Sci-Fi"]);

        assert!(db.delete_watchlist(Some("local"), "Interstellar").expect("delete wl"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn test_sqlite_legacy_migration_is_idempotent() {
        let path = temp_db_path("migrate");
        let db = LibraryDbService::new_with_path(path.clone()).expect("open db");

        // Pre-existing SQLite record with newer progress
        db.upsert_watch_history(
            Some("local"),
            WatchHistoryItem {
                title: "Dune".to_string(),
                clean_title: None,
                year: Some("2021".to_string()),
                poster_url: None,
                backdrop_url: None,
                stream_url: String::new(),
                candidate_title: None,
                candidate_id: None,
                source_bot: None,
                start_payload: None,
                file_size: None,
                quality: None,
                progress_seconds: 500.0,
                duration_seconds: 1000.0,
                progress_percent: 50,
                completed: false,
                updated_at: "2026-11-25T12:00:00Z".to_string(),
            },
        )
        .unwrap();

        let res = db
            .migrate_legacy_items(
                Some("local"),
                vec![
                    WatchHistoryItem {
                        title: "Dune".to_string(),
                        clean_title: None,
                        year: Some("2021".to_string()),
                        poster_url: None,
                        backdrop_url: None,
                        stream_url: String::new(),
                        candidate_title: None,
                        candidate_id: None,
                        source_bot: None,
                        start_payload: None,
                        file_size: None,
                        quality: None,
                        progress_seconds: 50.0,
                        duration_seconds: 1000.0,
                        progress_percent: 5,
                        completed: false,
                        updated_at: "2026-11-20T12:00:00Z".to_string(),
                    },
                    WatchHistoryItem {
                        title: "Arrival".to_string(),
                        clean_title: None,
                        year: Some("2016".to_string()),
                        poster_url: None,
                        backdrop_url: None,
                        stream_url: String::new(),
                        candidate_title: None,
                        candidate_id: None,
                        source_bot: None,
                        start_payload: None,
                        file_size: None,
                        quality: None,
                        progress_seconds: 180.0,
                        duration_seconds: 1000.0,
                        progress_percent: 18,
                        completed: false,
                        updated_at: "2026-11-21T12:00:00Z".to_string(),
                    },
                ],
                vec![WatchlistItem {
                    title: "Blade Runner 2049".to_string(),
                    clean_title: None,
                    year: Some("2017".to_string()),
                    rating: None,
                    poster_url: None,
                    backdrop_url: None,
                    overview: None,
                    genres: vec![],
                    created_at: "2026-11-21T12:00:00Z".to_string(),
                }],
            )
            .expect("migrate");

        assert_eq!(res.history_migrated, 1); // Only Arrival added; Dune preserved at 500s
        assert_eq!(res.watchlist_migrated, 1);

        let history = db.get_watch_history(Some("local")).unwrap();
        let dune = history.iter().find(|i| i.title == "Dune").unwrap();
        assert_eq!(dune.progress_seconds, 500.0);

        let _ = std::fs::remove_file(path);
    }
}
