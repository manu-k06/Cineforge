//! Bounded, account-scoped in-memory metadata cache for forwarded Telegram documents.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::location::ForwardedDocumentMeta;

/// Default maximum in-memory size (32 MiB) for the Telegram block cache.
pub const DEFAULT_BLOCK_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Minimum configurable block cache limit (8 MiB).
pub const MIN_BLOCK_CACHE_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Maximum configurable block cache limit (64 MiB).
pub const MAX_BLOCK_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Returns the configured bounded in-memory block cache limit in bytes.
pub fn block_cache_max_bytes() -> usize {
    std::env::var("CINEFORGE_STREAM_BLOCK_CACHE_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map(|v| v.clamp(MIN_BLOCK_CACHE_MAX_BYTES, MAX_BLOCK_CACHE_MAX_BYTES))
        .unwrap_or(DEFAULT_BLOCK_CACHE_MAX_BYTES)
}

#[derive(Debug, Clone)]
pub struct CachedStreamEntry {
    pub account_scope: String,
    pub meta: ForwardedDocumentMeta,
    pub inserted_at: Instant,
    /// Last read time; drives LRU eviction (TTL still uses `inserted_at`).
    pub last_used_at: Instant,
}

/// In-memory LRU/TTL cache keyed by `(account_scope, forwarded_message_id)`.
pub struct DocumentCache {
    max_entries: usize,
    ttl: Duration,
    entries: HashMap<(String, i32), CachedStreamEntry>,
}

impl DocumentCache {
    pub fn new(max_entries: usize, ttl: Duration) -> Self {
        Self {
            max_entries: max_entries.max(1),
            ttl,
            entries: HashMap::new(),
        }
    }

    pub fn insert(&mut self, account_scope: &str, meta: ForwardedDocumentMeta) {
        self.evict_expired();
        let key = (account_scope.to_string(), meta.forwarded_message_id);

        // Re-inserting an existing key refreshes it in place and must not evict
        // an unrelated entry just because the cache is full.
        if !self.entries.contains_key(&key) && self.entries.len() >= self.max_entries {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used_at)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest_key);
            }
        }

        let now = Instant::now();
        self.entries.insert(
            key,
            CachedStreamEntry {
                account_scope: account_scope.to_string(),
                meta,
                inserted_at: now,
                last_used_at: now,
            },
        );
    }

    pub fn get(&mut self, account_scope: &str, message_id: i32) -> Option<ForwardedDocumentMeta> {
        let key = (account_scope.to_string(), message_id);
        let expired = self
            .entries
            .get(&key)
            .map(|entry| entry.inserted_at.elapsed() > self.ttl)
            .unwrap_or(false);

        if expired {
            self.entries.remove(&key);
            return None;
        }

        let now = Instant::now();
        self.entries.get_mut(&key).map(|entry| {
            entry.last_used_at = now;
            entry.meta.clone()
        })
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn remove_account(&mut self, account_scope: &str) {
        self.entries.retain(|(scope, _), _| scope != account_scope);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    fn evict_expired(&mut self) {
        let ttl = self.ttl;
        self.entries
            .retain(|_, entry| entry.inserted_at.elapsed() <= ttl);
    }
}

/// Cache key isolating blocks by account, document, DC, aligned offset, and block size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockCacheKey {
    pub account_scope: String,
    pub document_id: i64,
    pub dc_id: i32,
    pub aligned_offset: u64,
    pub request_limit: i32,
}

#[derive(Debug, Clone)]
struct CachedBlockEntry {
    bytes: Arc<Vec<u8>>,
    last_used_seq: u64,
}

#[derive(Debug)]
struct BlockCacheInner {
    max_bytes: usize,
    current_bytes: usize,
    access_seq: u64,
    entries: HashMap<BlockCacheKey, CachedBlockEntry>,
}

/// Thread-safe, bounded LRU in-memory cache for complete aligned Telegram media blocks.
#[derive(Debug)]
pub struct BlockCache {
    inner: Mutex<BlockCacheInner>,
}

impl BlockCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(BlockCacheInner {
                max_bytes,
                current_bytes: 0,
                access_seq: 0,
                entries: HashMap::new(),
            }),
        }
    }

    pub fn get(&self, key: &BlockCacheKey) -> Option<Arc<Vec<u8>>> {
        let mut guard = self.inner.lock().ok()?;
        guard.access_seq = guard.access_seq.wrapping_add(1);
        let seq = guard.access_seq;
        let entry = guard.entries.get_mut(key)?;
        entry.last_used_seq = seq;
        Some(Arc::clone(&entry.bytes))
    }

    pub fn insert(&self, key: BlockCacheKey, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };
        let block_len = bytes.len();
        if guard.max_bytes == 0 || block_len > guard.max_bytes {
            return;
        }

        if let Some(old) = guard.entries.remove(&key) {
            guard.current_bytes = guard.current_bytes.saturating_sub(old.bytes.len());
        }

        while guard.current_bytes.saturating_add(block_len) > guard.max_bytes {
            let Some(lru_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_seq)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = guard.entries.remove(&lru_key) {
                guard.current_bytes = guard.current_bytes.saturating_sub(removed.bytes.len());
            }
        }

        guard.access_seq = guard.access_seq.wrapping_add(1);
        let seq = guard.access_seq;
        guard.current_bytes = guard.current_bytes.saturating_add(block_len);
        guard.entries.insert(
            key,
            CachedBlockEntry {
                bytes: Arc::new(bytes),
                last_used_seq: seq,
            },
        );
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.entries.clear();
            guard.current_bytes = 0;
        }
    }

    pub fn remove_account(&self, account_scope: &str) {
        if let Ok(mut guard) = self.inner.lock() {
            guard
                .entries
                .retain(|key, _| key.account_scope != account_scope);
            guard.current_bytes = guard.entries.values().map(|e| e.bytes.len()).sum();
        }
    }

    pub fn remove_document(&self, account_scope: &str, document_id: i64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard
                .entries
                .retain(|key, _| !(key.account_scope == account_scope && key.document_id == document_id));
            guard.current_bytes = guard.entries.values().map(|e| e.bytes.len()).sum();
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.inner.lock().map(|g| g.current_bytes).unwrap_or(0)
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map(|g| g.entries.len()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(msg_id: i32) -> ForwardedDocumentMeta {
        ForwardedDocumentMeta {
            forwarded_message_id: msg_id,
            document_id: 1000 + msg_id as i64,
            access_hash: 2000,
            file_reference: vec![1, 2, 3],
            dc_id: 2,
            total_size: 4096,
            mime_type: "video/mp4".to_string(),
            filename: "test.mp4".to_string(),
        }
    }

    #[test]
    fn isolates_accounts_and_invalidates_on_clear() {
        let mut cache = DocumentCache::new(4, Duration::from_secs(60));
        cache.insert("owner:acct_a", meta(10));
        cache.insert("owner:acct_b", meta(20));

        assert!(cache.get("owner:acct_a", 10).is_some());
        assert!(cache.get("owner:acct_b", 10).is_none());

        cache.remove_account("owner:acct_a");
        assert!(cache.get("owner:acct_a", 10).is_none());
        assert!(cache.get("owner:acct_b", 20).is_some());

        cache.clear();
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn refreshing_existing_entry_does_not_evict_others() {
        let mut cache = DocumentCache::new(2, Duration::from_secs(60));
        cache.insert("owner:acct_a", meta(1));
        cache.insert("owner:acct_a", meta(2));

        // Re-inserting key 1 must replace it, not evict key 2.
        cache.insert("owner:acct_a", meta(1));

        assert_eq!(cache.len(), 2);
        assert!(cache.get("owner:acct_a", 1).is_some());
        assert!(cache.get("owner:acct_a", 2).is_some());
    }

    #[test]
    fn evicts_least_recently_used_entry() {
        let mut cache = DocumentCache::new(2, Duration::from_secs(60));
        cache.insert("owner:acct_a", meta(1));
        std::thread::sleep(Duration::from_millis(2));
        cache.insert("owner:acct_a", meta(2));
        std::thread::sleep(Duration::from_millis(2));

        // Touch entry 1 so entry 2 becomes the least recently used.
        assert!(cache.get("owner:acct_a", 1).is_some());
        std::thread::sleep(Duration::from_millis(2));
        cache.insert("owner:acct_a", meta(3));

        assert_eq!(cache.len(), 2);
        assert!(cache.get("owner:acct_a", 1).is_some());
        assert!(cache.get("owner:acct_a", 2).is_none());
        assert!(cache.get("owner:acct_a", 3).is_some());
    }

    #[test]
    fn block_cache_isolates_accounts_docs_dcs_and_evicts_lru() {
        let cache = BlockCache::new(100);
        let k1 = BlockCacheKey {
            account_scope: "acct_a".to_string(),
            document_id: 1,
            dc_id: 2,
            aligned_offset: 0,
            request_limit: 64,
        };
        let k2 = BlockCacheKey {
            document_id: 2,
            ..k1.clone()
        };
        let k3 = BlockCacheKey {
            account_scope: "acct_b".to_string(),
            ..k1.clone()
        };
        let k4 = BlockCacheKey {
            dc_id: 5,
            ..k1.clone()
        };

        cache.insert(k1.clone(), vec![1u8; 40]);
        cache.insert(k2.clone(), vec![2u8; 40]);
        // Touch k1 so k2 becomes LRU
        assert_eq!(cache.get(&k1).unwrap().as_slice(), &[1u8; 40]);
        // Inserting 40 bytes must evict k2 (40 + 40 + 40 > 100)
        cache.insert(k3.clone(), vec![3u8; 40]);
        assert_eq!(cache.total_bytes(), 80);
        assert!(cache.get(&k1).is_some());
        assert!(cache.get(&k2).is_none());
        assert!(cache.get(&k3).is_some());
        assert!(cache.get(&k4).is_none());

        cache.remove_account("acct_a");
        assert!(cache.get(&k1).is_none());
        assert!(cache.get(&k3).is_some());

        cache.clear();
        assert_eq!(cache.total_bytes(), 0);
        assert_eq!(cache.len(), 0);
    }
}
