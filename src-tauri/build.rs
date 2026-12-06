use std::collections::HashMap;
use std::path::Path;

fn parse_dotenv_file(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(content) = std::fs::read_to_string(path) else {
        return map;
    };

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let mut val = v.trim();
        if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = &val[1..val.len() - 1];
        }
        if !key.is_empty() && !val.is_empty() {
            map.insert(key.to_string(), val.to_string());
        }
    }
    map
}

fn resolve_build_var(name: &str, dotenv_map: &HashMap<String, String>) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| dotenv_map.get(name).cloned())
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(mobile)");
    println!("cargo:rerun-if-env-changed=CINEFORGE_PROVISIONER_ONLY");
    println!("cargo:rerun-if-env-changed=RENDER");
    println!("cargo:rerun-if-env-changed=TELEGRAM_API_ID");
    println!("cargo:rerun-if-env-changed=TELEGRAM_API_HASH");
    println!("cargo:rerun-if-env-changed=CINEFORGE_TELEGRAM_API_ID");
    println!("cargo:rerun-if-env-changed=CINEFORGE_TELEGRAM_API_HASH");
    println!("cargo:rerun-if-changed=../.env");
    println!("cargo:rerun-if-changed=.env");

    // When building the standalone provisioner helper (e.g. on Render),
    // skip desktop build checks and embedding.
    if std::env::var("CINEFORGE_PROVISIONER_ONLY").is_ok() || std::env::var("RENDER").is_ok() {
        return;
    }

    let mut dotenv_map = parse_dotenv_file(Path::new("../.env"));
    for (k, v) in parse_dotenv_file(Path::new(".env")) {
        dotenv_map.entry(k).or_insert(v);
    }

    let api_id_raw = resolve_build_var("TELEGRAM_API_ID", &dotenv_map)
        .or_else(|| resolve_build_var("CINEFORGE_TELEGRAM_API_ID", &dotenv_map))
        .unwrap_or_else(|| {
            panic!(
                "Build error: TELEGRAM_API_ID is missing. Set TELEGRAM_API_ID in the build environment or root .env file."
            )
        });

    let api_id: i32 = api_id_raw.parse().unwrap_or_else(|_| {
        panic!("Build error: TELEGRAM_API_ID must be a valid positive integer.");
    });
    if api_id <= 0 {
        panic!("Build error: TELEGRAM_API_ID must be a positive integer.");
    }

    let api_hash = resolve_build_var("TELEGRAM_API_HASH", &dotenv_map)
        .or_else(|| resolve_build_var("CINEFORGE_TELEGRAM_API_HASH", &dotenv_map))
        .unwrap_or_else(|| {
            panic!(
                "Build error: TELEGRAM_API_HASH is missing. Set TELEGRAM_API_HASH in the build environment or root .env file."
            )
        });

    // Pass only into the Rust compiler environment (never into Vite/frontend JS)
    println!("cargo:rustc-env=CINEFORGE_BUILD_TELEGRAM_API_ID={api_id}");
    println!("cargo:rustc-env=CINEFORGE_BUILD_TELEGRAM_API_HASH={api_hash}");

    tauri_build::build();
}
