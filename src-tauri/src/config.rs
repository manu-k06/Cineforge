use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::path::PathBuf;

/// Loads supported `.env` configuration files without overwriting existing environment variables.
/// Checks:
/// 1. Current working directory `.env`
/// 2. Installed application directory (`<exe_dir>/.env`)
/// 3. `%APPDATA%\Cineforge\.env` (user configuration directory)
/// 4. `frontend/.env` and `../frontend/.env` (development)
pub fn load_env_files() {
    let _ = dotenvy::dotenv();

    let mut candidate_paths = vec![
        PathBuf::from(".env"),
        crate::services::storage::get_storage_dir().join(".env"),
        PathBuf::from("frontend/.env"),
        PathBuf::from("../frontend/.env"),
    ];

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            candidate_paths.push(exe_dir.join(".env"));
        }
    }

    for path in &candidate_paths {
        if path.exists() {
            let _ = dotenvy::from_path(path);
        }
    }
}

/// Strongly-typed configuration for the local Rust desktop backend.
/// Uses safe defaults: strictly loopback (127.0.0.1) and an ephemeral port (0)
/// to eliminate port collision with Python (8000), Streamer (8088), or Vite (5173).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub host: Ipv4Addr,
    pub port: u16,
    pub app_name: String,
    pub environment: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        load_env_files();

        let port = std::env::var("CINEFORGE_API_PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(0); // 0 = OS assigns an available ephemeral port

        Self {
            host: Ipv4Addr::new(127, 0, 0, 1),
            port,
            app_name: "Cineforge Local Desktop API".to_string(),
            environment: "desktop".to_string(),
        }
    }
}

/// Resolves Telegram MTProto API credentials for the backend and sidecar.
/// Runtime environment variables (including loaded `.env` files in dev) always
/// take precedence; packaged builds fall back to compile-time embedded Rust values.
pub fn resolve_telegram_credentials() -> Result<(i32, String), String> {
    let runtime_id = std::env::var("TELEGRAM_API_ID")
        .or_else(|_| std::env::var("CINEFORGE_TELEGRAM_API_ID"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    #[cfg(not(test))]
    let api_id_raw = runtime_id.or_else(|| {
        option_env!("CINEFORGE_BUILD_TELEGRAM_API_ID")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    });
    #[cfg(test)]
    let api_id_raw = runtime_id;

    let api_id_raw = api_id_raw.ok_or_else(|| {
        "Telegram API credentials are not configured. Please define TELEGRAM_API_ID and TELEGRAM_API_HASH in your Cineforge environment or .env file."
            .to_string()
    })?;

    let api_id = api_id_raw.parse::<i32>().map_err(|_| {
        "Invalid TELEGRAM_API_ID format: expected a valid integer.".to_string()
    })?;
    if api_id <= 0 {
        return Err("Invalid TELEGRAM_API_ID format: expected a positive integer.".to_string());
    }

    let runtime_hash = std::env::var("TELEGRAM_API_HASH")
        .or_else(|_| std::env::var("CINEFORGE_TELEGRAM_API_HASH"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    #[cfg(not(test))]
    let api_hash = runtime_hash.or_else(|| {
        option_env!("CINEFORGE_BUILD_TELEGRAM_API_HASH")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    });
    #[cfg(test)]
    let api_hash = runtime_hash;

    let api_hash = api_hash.ok_or_else(|| {
        "Telegram API Hash is missing. Please define TELEGRAM_API_HASH in your Cineforge environment or .env file."
            .to_string()
    })?;

    Ok((api_id, api_hash))
}
