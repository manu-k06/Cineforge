//! Error classification and retry/HTTP mapping for the native Telegram streamer prototype.

use grammers_client::InvocationError;
use thiserror::Error;

/// Errors produced while validating metadata, planning byte ranges, or downloading chunks.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StreamError {
    #[error("document is missing a file reference")]
    MissingFileReference,

    #[error("invalid document metadata: {0}")]
    InvalidDocumentMetadata(String),

    #[error("invalid HTTP range: {0}")]
    InvalidRange(String),

    #[error("requested range is out of bounds for file size {total_size}")]
    RangeNotSatisfiable { total_size: u64 },

    #[error("Telegram flood-wait requested ({seconds}s)")]
    FloodWait { seconds: u64 },

    #[error("Telegram file requires DC migration to DC {target_dc}")]
    DcMigration { target_dc: i32 },

    #[error("Telegram authorization key is not registered in DC {dc_id}")]
    AuthKeyUnregistered { dc_id: i32 },

    #[error("Telegram returned a CDN redirect to DC {dc_id}, which is not supported")]
    CdnRedirect { dc_id: i32 },

    #[error("stream download cancelled")]
    Cancelled,

    #[error("transient network error: {0}")]
    TransientNetwork(String),

    #[error("Telegram chunk request timed out")]
    Timeout,

    #[error("Telegram RPC error {code}: {name}")]
    FatalRpc { code: i32, name: String },
}

impl StreamError {
    /// Returns `true` if this error can be retried (possibly after backoff or DC switch).
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::FloodWait { .. }
                | Self::DcMigration { .. }
                | Self::AuthKeyUnregistered { .. }
                | Self::TransientNetwork(_)
                | Self::Timeout
        )
    }

    /// Suggests an HTTP status code when this error is later surfaced through Axum.
    pub fn to_http_status_hint(&self) -> u16 {
        match self {
            Self::InvalidRange(_) => 400,
            Self::RangeNotSatisfiable { .. } => 416,
            Self::MissingFileReference | Self::InvalidDocumentMetadata(_) => 404,
            Self::FloodWait { .. } => 429,
            Self::Timeout => 504,
            Self::Cancelled => 499,
            Self::CdnRedirect { .. }
            | Self::DcMigration { .. }
            | Self::AuthKeyUnregistered { .. }
            | Self::TransientNetwork(_)
            | Self::FatalRpc { .. } => 502,
        }
    }
}

/// Classifies a `grammers_mtsender::RpcError` into a `StreamError`.
///
/// `dc_id` is the datacenter on which the RPC was invoked.
pub fn classify_rpc_error(code: i32, name: &str, value: Option<u32>, dc_id: i32) -> StreamError {
    if name == "FLOOD_WAIT" || name == "SLOWMODE_WAIT" {
        return StreamError::FloodWait {
            seconds: u64::from(value.unwrap_or(1).max(1)),
        };
    }

    if (code == 303 || name == "FILE_MIGRATE") && value.is_some() {
        return StreamError::DcMigration {
            target_dc: value.unwrap_or(dc_id as u32) as i32,
        };
    }

    if name == "AUTH_KEY_UNREGISTERED" {
        return StreamError::AuthKeyUnregistered { dc_id };
    }

    if name.starts_with("FILE_REFERENCE_") || name == "FILEREF_UPGRADE_NEEDED" {
        return StreamError::MissingFileReference;
    }

    if code >= 500 || name == "TIMEOUT" {
        return StreamError::TransientNetwork(format!("rpc {code}: {name}"));
    }

    StreamError::FatalRpc {
        code,
        name: name.to_string(),
    }
}

/// Classifies a `grammers_client::InvocationError` into a `StreamError`.
pub fn classify_invocation_error(err: &InvocationError, dc_id: i32) -> StreamError {
    match err {
        InvocationError::Rpc(rpc) => classify_rpc_error(rpc.code, &rpc.name, rpc.value, dc_id),
        InvocationError::Io(io_err) => StreamError::TransientNetwork(io_err.kind().to_string()),
        InvocationError::Transport(transport_err) => {
            StreamError::TransientNetwork(format!("transport: {transport_err}"))
        }
        InvocationError::Deserialize(de_err) => {
            StreamError::TransientNetwork(format!("deserialize: {de_err}"))
        }
        InvocationError::Dropped(_) => StreamError::Cancelled,
        InvocationError::InvalidDc => {
            StreamError::InvalidDocumentMetadata(format!("invalid DC {dc_id}"))
        }
        InvocationError::Session(e) => StreamError::TransientNetwork(format!("session: {e}")),
        InvocationError::Authentication(e) => {
            StreamError::TransientNetwork(format!("auth: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_flood_wait_and_retryability() {
        let err = classify_rpc_error(420, "FLOOD_WAIT", Some(17), 2);
        assert_eq!(err, StreamError::FloodWait { seconds: 17 });
        assert!(err.is_retryable());
        assert_eq!(err.to_http_status_hint(), 429);
    }

    #[test]
    fn classifies_dc_migration_and_file_reference() {
        let migrate = classify_rpc_error(303, "FILE_MIGRATE", Some(4), 2);
        assert_eq!(migrate, StreamError::DcMigration { target_dc: 4 });
        assert!(migrate.is_retryable());

        let expired = classify_rpc_error(400, "FILE_REFERENCE_EXPIRED", None, 4);
        assert_eq!(expired, StreamError::MissingFileReference);
        assert!(!expired.is_retryable());
    }

    #[test]
    fn classifies_transient_vs_fatal_rpc() {
        let transient = classify_rpc_error(500, "INTERDC_CALL_ERROR", Some(2), 2);
        assert!(matches!(transient, StreamError::TransientNetwork(_)));
        assert!(transient.is_retryable());

        let fatal = classify_rpc_error(400, "LOCATION_INVALID", None, 2);
        assert_eq!(
            fatal,
            StreamError::FatalRpc {
                code: 400,
                name: "LOCATION_INVALID".to_string()
            }
        );
        assert!(!fatal.is_retryable());
    }

    #[test]
    fn classifies_cdn_redirect() {
        let cdn = StreamError::CdnRedirect { dc_id: 203 };
        assert!(!cdn.is_retryable());
        assert_eq!(cdn.to_http_status_hint(), 502);
    }
}
