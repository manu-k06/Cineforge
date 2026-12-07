//! Clean-room HMAC-SHA256 stream token generation and constant-time validation.

use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};

/// Generates and validates ephemeral local stream tokens bound to account scope and document metadata.
/// Rotating the key on disconnect or account switch immediately invalidates all prior tokens.
#[derive(Clone)]
pub struct StreamTokenSigner {
    key: hmac::Key,
}

impl StreamTokenSigner {
    pub fn new_random() -> Self {
        let rng = SystemRandom::new();
        let mut secret = [0u8; 32];
        let _ = rng.fill(&mut secret);
        Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, &secret),
        }
    }

    pub fn sign(
        &self,
        account_scope: &str,
        message_id: i32,
        document_id: i64,
        total_size: u64,
    ) -> String {
        let msg = format!("{account_scope}:{message_id}:{document_id}:{total_size}");
        let tag = hmac::sign(&self.key, msg.as_bytes());
        tag.as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn verify(
        &self,
        account_scope: &str,
        message_id: i32,
        document_id: i64,
        total_size: u64,
        token: &str,
    ) -> bool {
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let mut decoded = Vec::with_capacity(32);
        let bytes = token.as_bytes();
        for pair in bytes.chunks_exact(2) {
            let Ok(s) = std::str::from_utf8(pair) else {
                return false;
            };
            let Ok(val) = u8::from_str_radix(s, 16) else {
                return false;
            };
            decoded.push(val);
        }
        let msg = format!("{account_scope}:{message_id}:{document_id}:{total_size}");
        hmac::verify(&self.key, msg.as_bytes(), &decoded).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_tokens_and_rejects_tampering_or_wrong_account() {
        let signer = StreamTokenSigner::new_random();
        let token = signer.sign("owner:acct_1", 42, 999, 1024);

        assert!(signer.verify("owner:acct_1", 42, 999, 1024, &token));
        assert!(!signer.verify("owner:acct_2", 42, 999, 1024, &token));
        assert!(!signer.verify("owner:acct_1", 43, 999, 1024, &token));
        assert!(!signer.verify("owner:acct_1", 42, 999, 1024, "deadbeef"));
        assert!(!signer.verify("owner:acct_1", 42, 999, 1024, ""));

        let rotated = StreamTokenSigner::new_random();
        assert!(!rotated.verify("owner:acct_1", 42, 999, 1024, &token));
    }
}
