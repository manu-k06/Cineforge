//! Bounded, account-scoped in-memory metadata cache for forwarded Telegram documents.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::location::ForwardedDocumentMeta;

#[derive(Debug, Clone)]
pub struct CachedStreamEntry {
    pub account_scope: String,
    pub meta: ForwardedDocumentMeta,
    pub inserted_at: Instant,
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
        if self.entries.len() >= self.max_entries {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.inserted_at)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest_key);
            }
        }

        let key = (account_scope.to_string(), meta.forwarded_message_id);
        self.entries.insert(
            key,
            CachedStreamEntry {
                account_scope: account_scope.to_string(),
                meta,
                inserted_at: Instant::now(),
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

        self.entries.get(&key).map(|entry| entry.meta.clone())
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
}
