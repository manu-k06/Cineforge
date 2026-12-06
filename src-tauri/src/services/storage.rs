use std::fs;
use std::path::PathBuf;
use std::sync::RwLock;

static ACTIVE_SCOPE: RwLock<(String, Option<String>)> = RwLock::new((String::new(), None));

pub fn sanitize_scope_segment(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "guest".to_string();
    }
    trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn set_active_storage_scope(owner_id: Option<&str>, account_id: Option<&str>) {
    if let Ok(mut guard) = ACTIVE_SCOPE.write() {
        let owner = owner_id.map(sanitize_scope_segment).unwrap_or_default();
        let account = account_id.map(sanitize_scope_segment);
        *guard = (owner, account);
    }
}

pub fn get_active_storage_scope() -> (String, Option<String>) {
    if let Ok(guard) = ACTIVE_SCOPE.read() {
        let owner = if guard.0.is_empty() {
            "guest".to_string()
        } else {
            guard.0.clone()
        };
        (owner, guard.1.clone())
    } else {
        ("guest".to_string(), None)
    }
}

pub fn get_owner_accounts_dir(owner_id: &str) -> PathBuf {
    get_storage_dir()
        .join("telegram_accounts")
        .join(sanitize_scope_segment(owner_id))
}

pub fn get_account_dir(owner_id: &str, account_id: &str) -> PathBuf {
    get_owner_accounts_dir(owner_id).join(sanitize_scope_segment(account_id))
}

pub fn get_registry_file_path(owner_id: &str) -> PathBuf {
    get_owner_accounts_dir(owner_id).join("registry.enc")
}

pub fn get_account_session_file_path(owner_id: &str, account_id: &str) -> PathBuf {
    get_account_dir(owner_id, account_id).join("session.enc")
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Windows DPAPI error: {0}")]
    Dpapi(String),
}

/// Returns the Cineforge app data directory: `%APPDATA%\Cineforge` on Windows,
/// or an appropriate fallback path in user home or local temp for testing.
pub fn get_storage_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("Cineforge")
    } else if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        PathBuf::from(home).join(".cineforge")
    } else {
        std::env::temp_dir().join("cineforge")
    }
}

/// Returns the path to the encrypted Telegram session file for the active scope
/// (or legacy `%APPDATA%\Cineforge\telegram_session.enc` when no scoped account is active).
pub fn get_session_file_path() -> PathBuf {
    let (owner, account_opt) = get_active_storage_scope();
    if let Some(account_id) = account_opt {
        get_account_session_file_path(&owner, &account_id)
    } else {
        get_storage_dir().join("telegram_session.enc")
    }
}

/// Returns the legacy single-session file path `%APPDATA%\Cineforge\telegram_session.enc`.
pub fn get_legacy_session_file_path() -> PathBuf {
    get_storage_dir().join("telegram_session.enc")
}

#[cfg(target_os = "windows")]
mod dpapi {
    use super::StorageError;

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            p_data_in: *mut DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *mut DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *mut DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *mut DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }

    /// Encrypts byte data at rest using the current Windows user's DPAPI master key.
    pub fn encrypt(data: &[u8]) -> Result<Vec<u8>, StorageError> {
        if data.is_empty() {
            return Ok(Vec::new());
        }

        let mut data_in = DataBlob {
            cb_data: data.len() as u32,
            pb_data: data.as_ptr() as *mut u8,
        };
        let mut data_out = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };

        let res = unsafe {
            CryptProtectData(
                &mut data_in,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut data_out,
            )
        };

        if res == 0 {
            let err = std::io::Error::last_os_error();
            return Err(StorageError::Dpapi(format!("CryptProtectData failed: {err}")));
        }

        let slice = unsafe { std::slice::from_raw_parts(data_out.pb_data, data_out.cb_data as usize) };
        let ciphertext = slice.to_vec();
        unsafe { LocalFree(data_out.pb_data as _) };
        Ok(ciphertext)
    }

    /// Decrypts data that was previously encrypted with Windows DPAPI.
    pub fn decrypt(ciphertext: &[u8]) -> Result<Vec<u8>, StorageError> {
        if ciphertext.is_empty() {
            return Ok(Vec::new());
        }

        let mut data_in = DataBlob {
            cb_data: ciphertext.len() as u32,
            pb_data: ciphertext.as_ptr() as *mut u8,
        };
        let mut data_out = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };

        let res = unsafe {
            CryptUnprotectData(
                &mut data_in,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut data_out,
            )
        };

        if res == 0 {
            let err = std::io::Error::last_os_error();
            return Err(StorageError::Dpapi(format!("CryptUnprotectData failed: {err}")));
        }

        let slice = unsafe { std::slice::from_raw_parts(data_out.pb_data, data_out.cb_data as usize) };
        let plaintext = slice.to_vec();
        unsafe { LocalFree(data_out.pb_data as _) };
        Ok(plaintext)
    }
}

#[cfg(not(target_os = "windows"))]
mod dpapi {
    use super::StorageError;

    pub fn encrypt(data: &[u8]) -> Result<Vec<u8>, StorageError> {
        Ok(data.iter().map(|b| b ^ 0xAA).collect())
    }

    pub fn decrypt(ciphertext: &[u8]) -> Result<Vec<u8>, StorageError> {
        Ok(ciphertext.iter().map(|b| b ^ 0xAA).collect())
    }
}

/// Encrypts and writes the session data for a specific owner + account.
pub fn save_account_session(owner_id: &str, account_id: &str, session_bytes: &[u8]) -> Result<(), StorageError> {
    let dir = get_account_dir(owner_id, account_id);
    fs::create_dir_all(&dir)?;
    let ciphertext = dpapi::encrypt(session_bytes)?;
    fs::write(get_account_session_file_path(owner_id, account_id), ciphertext)?;
    Ok(())
}

/// Loads and decrypts the session data for a specific owner + account.
pub fn load_account_session(owner_id: &str, account_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
    let path = get_account_session_file_path(owner_id, account_id);
    if !path.exists() {
        return Ok(None);
    }
    let ciphertext = fs::read(path)?;
    if ciphertext.is_empty() {
        return Ok(None);
    }
    Ok(Some(dpapi::decrypt(&ciphertext)?))
}

/// Encrypts and writes the encrypted account registry for a Cineforge user.
pub fn save_account_registry(owner_id: &str, registry_bytes: &[u8]) -> Result<(), StorageError> {
    let dir = get_owner_accounts_dir(owner_id);
    fs::create_dir_all(&dir)?;
    let ciphertext = dpapi::encrypt(registry_bytes)?;
    fs::write(get_registry_file_path(owner_id), ciphertext)?;
    Ok(())
}

/// Loads and decrypts the encrypted account registry for a Cineforge user.
pub fn load_account_registry(owner_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
    let path = get_registry_file_path(owner_id);
    if !path.exists() {
        return Ok(None);
    }
    let ciphertext = fs::read(path)?;
    if ciphertext.is_empty() {
        return Ok(None);
    }
    Ok(Some(dpapi::decrypt(&ciphertext)?))
}

/// Deletes only a single Telegram account directory for the given Cineforge user.
pub fn delete_account_dir(owner_id: &str, account_id: &str) -> Result<(), StorageError> {
    let dir = get_account_dir(owner_id, account_id);
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// Deletes all Telegram accounts and registry for the given Cineforge user.
pub fn delete_all_owner_accounts(owner_id: &str) -> Result<(), StorageError> {
    let dir = get_owner_accounts_dir(owner_id);
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// Safely migrates legacy `%APPDATA%\Cineforge\telegram_session.enc` (and `telegram_bot.enc` / `streamer_session.enc`)
/// into `telegram_accounts\<owner_id>\legacy_migrated\`, renaming the legacy file to `.migrated` only after copy succeeds.
pub fn migrate_legacy_single_session(owner_id: &str, account_id: &str) -> Result<bool, StorageError> {
    let legacy_session = get_legacy_session_file_path();
    if !legacy_session.exists() {
        return Ok(false);
    }

    let ciphertext = fs::read(&legacy_session)?;
    if ciphertext.is_empty() {
        return Ok(false);
    }
    // Verify it can be decrypted before migrating
    let plaintext = dpapi::decrypt(&ciphertext)?;
    save_account_session(owner_id, account_id, &plaintext)?;

    let account_dir = get_account_dir(owner_id, account_id);
    let legacy_bot = get_storage_dir().join("telegram_bot.enc");
    if legacy_bot.exists() {
        if let Ok(bot_bytes) = fs::read(&legacy_bot) {
            if !bot_bytes.is_empty() {
                let _ = fs::write(account_dir.join("bot.enc"), bot_bytes);
            }
        }
    }

    let legacy_streamer = get_storage_dir().join("streamer_session.enc");
    if legacy_streamer.exists() {
        if let Ok(st_bytes) = fs::read(&legacy_streamer) {
            if !st_bytes.is_empty() {
                let _ = fs::write(account_dir.join("streamer_session.enc"), st_bytes);
            }
        }
    }

    let migrated_marker = get_storage_dir().join("telegram_session.enc.migrated");
    let _ = fs::rename(&legacy_session, migrated_marker);
    Ok(true)
}

/// Encrypts and writes the session data to the active session path.
pub fn save_encrypted_session(session_bytes: &[u8]) -> Result<(), StorageError> {
    let session_file = get_session_file_path();
    if let Some(parent) = session_file.parent() {
        fs::create_dir_all(parent)?;
    }

    let ciphertext = dpapi::encrypt(session_bytes)?;
    fs::write(session_file, ciphertext)?;
    Ok(())
}

/// Reads and decrypts the session data from `%APPDATA%\Cineforge\telegram_session.enc`.
/// Returns `Ok(None)` if no session file exists.
pub fn load_encrypted_session() -> Result<Option<Vec<u8>>, StorageError> {
    let session_file = get_session_file_path();
    if !session_file.exists() {
        return Ok(None);
    }

    let ciphertext = fs::read(session_file)?;
    if ciphertext.is_empty() {
        return Ok(None);
    }

    let plaintext = dpapi::decrypt(&ciphertext)?;
    Ok(Some(plaintext))
}

/// Deletes the session file from `%APPDATA%\Cineforge\telegram_session.enc` upon logout/disconnect.
pub fn delete_session() -> Result<(), StorageError> {
    let session_file = get_session_file_path();
    if session_file.exists() {
        fs::remove_file(session_file)?;
    }
    Ok(())
}

/// Returns the path to the encrypted personal bot mapping file for the active scope.
pub fn get_bot_mapping_file_path() -> PathBuf {
    let (owner, account_opt) = get_active_storage_scope();
    if let Some(account_id) = account_opt {
        get_account_dir(&owner, &account_id).join("bot.enc")
    } else {
        get_storage_dir().join("telegram_bot.enc")
    }
}

/// Checks whether an encrypted session file currently exists on disk.
pub fn has_session() -> bool {
    get_session_file_path().exists()
}

/// Encrypts and writes the durable bot mapping to `%APPDATA%\Cineforge\telegram_bot.enc`.
pub fn save_encrypted_bot_mapping(mapping_bytes: &[u8]) -> Result<(), StorageError> {
    let ciphertext = dpapi::encrypt(mapping_bytes)?;
    let bot_file = get_bot_mapping_file_path();
    if let Some(parent) = bot_file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(bot_file, ciphertext)?;
    Ok(())
}

/// Reads and decrypts the durable bot mapping from `%APPDATA%\Cineforge\telegram_bot.enc`.
pub fn load_encrypted_bot_mapping() -> Result<Option<Vec<u8>>, StorageError> {
    let bot_file = get_bot_mapping_file_path();
    if !bot_file.exists() {
        return Ok(None);
    }

    let ciphertext = fs::read(bot_file)?;
    if ciphertext.is_empty() {
        return Ok(None);
    }

    let plaintext = dpapi::decrypt(&ciphertext)?;
    Ok(Some(plaintext))
}

/// Deletes the local bot mapping cache from `%APPDATA%\Cineforge\telegram_bot.enc`.
pub fn delete_encrypted_bot_mapping() -> Result<(), StorageError> {
    let bot_file = get_bot_mapping_file_path();
    if bot_file.exists() {
        fs::remove_file(bot_file)?;
    }
    Ok(())
}

/// Checks whether an encrypted bot mapping currently exists on disk.
pub fn has_bot_mapping() -> bool {
    get_bot_mapping_file_path().exists()
}

/// Returns the path to the encrypted Go streamer sidecar session file for the active scope.
pub fn get_streamer_session_file_path() -> PathBuf {
    let (owner, account_opt) = get_active_storage_scope();
    if let Some(account_id) = account_opt {
        get_account_dir(&owner, &account_id).join("streamer_session.enc")
    } else {
        get_storage_dir().join("streamer_session.enc")
    }
}

/// Encrypts and writes the Go streamer SQLite session alongside its bot-token fingerprint
/// to `%APPDATA%\Cineforge\streamer_session.enc`.
pub fn save_encrypted_streamer_session(token_fp: u64, session_bytes: &[u8]) -> Result<(), StorageError> {
    if session_bytes.is_empty() {
        return Ok(());
    }

    let mut payload = Vec::with_capacity(8 + session_bytes.len());
    payload.extend_from_slice(&token_fp.to_le_bytes());
    payload.extend_from_slice(session_bytes);

    let ciphertext = dpapi::encrypt(&payload)?;
    let path = get_streamer_session_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, ciphertext)?;
    Ok(())
}

/// Reads and decrypts the Go streamer SQLite session if its stored bot-token fingerprint matches
/// `expected_token_fp`. If the fingerprint differs (account/bot switch), deletes the stale file
/// and returns `Ok(None)`.
pub fn load_encrypted_streamer_session(expected_token_fp: u64) -> Result<Option<Vec<u8>>, StorageError> {
    let path = get_streamer_session_file_path();
    if !path.exists() {
        return Ok(None);
    }

    let ciphertext = fs::read(&path)?;
    if ciphertext.is_empty() {
        return Ok(None);
    }

    let plaintext = match dpapi::decrypt(&ciphertext) {
        Ok(p) => p,
        Err(err) => {
            let _ = fs::remove_file(&path);
            return Err(err);
        }
    };

    if plaintext.len() <= 8 {
        let _ = fs::remove_file(&path);
        return Ok(None);
    }

    let mut fp_bytes = [0u8; 8];
    fp_bytes.copy_from_slice(&plaintext[..8]);
    let stored_fp = u64::from_le_bytes(fp_bytes);

    if stored_fp != expected_token_fp {
        let _ = fs::remove_file(&path);
        return Ok(None);
    }

    Ok(Some(plaintext[8..].to_vec()))
}

/// Deletes `%APPDATA%\Cineforge\streamer_session.enc` upon logout or account switch.
pub fn delete_encrypted_streamer_session() -> Result<(), StorageError> {
    let path = get_streamer_session_file_path();
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Checks whether an encrypted streamer session currently exists on disk.
pub fn has_streamer_session() -> bool {
    get_streamer_session_file_path().exists()
}

pub static TEST_STORAGE_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dpapi_encryption_roundtrip() {
        let original_data = b"cineforge_secure_telegram_session_payload_123456789";
        let encrypted = dpapi::encrypt(original_data).expect("encryption failed");
        
        // Assert ciphertext is non-empty and does not match plaintext
        assert!(!encrypted.is_empty());
        assert_ne!(encrypted.as_slice(), original_data);

        let decrypted = dpapi::decrypt(&encrypted).expect("decryption failed");
        assert_eq!(decrypted.as_slice(), original_data);
    }

    #[test]
    fn test_dpapi_bot_mapping_roundtrip() {
        let _guard = TEST_STORAGE_MUTEX.lock().unwrap();
        let _ = delete_encrypted_bot_mapping();

        let mapping = b"{\"user_id\":12345,\"bot_id\":67890,\"bot_username\":\"cf_12345_bot\"}";
        save_encrypted_bot_mapping(mapping).expect("save bot mapping failed");
        assert!(has_bot_mapping());

        let loaded = load_encrypted_bot_mapping().expect("load bot mapping failed").expect("missing mapping");
        assert_eq!(loaded.as_slice(), mapping);

        delete_encrypted_bot_mapping().expect("delete bot mapping failed");
        assert!(!has_bot_mapping());
    }

    #[test]
    fn test_dpapi_streamer_session_roundtrip_and_account_switch() {
        let _guard = TEST_STORAGE_MUTEX.lock().unwrap();
        let _ = delete_encrypted_streamer_session();

        let session_bytes = b"SQLite format 3\0mock_session_payload";
        let fp_account_a = 1111_u64;
        let fp_account_b = 2222_u64;

        save_encrypted_streamer_session(fp_account_a, session_bytes)
            .expect("save streamer session failed");
        assert!(has_streamer_session());

        let loaded = load_encrypted_streamer_session(fp_account_a)
            .expect("load streamer session failed")
            .expect("expected matching streamer session");
        assert_eq!(loaded.as_slice(), session_bytes);

        // Switching accounts/tokens must reject and wipe the old encrypted session
        let mismatched = load_encrypted_streamer_session(fp_account_b)
            .expect("load mismatched streamer session failed");
        assert!(mismatched.is_none());
        assert!(!has_streamer_session());
    }
}
