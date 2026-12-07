//! Telegram document metadata representation and `InputFileLocation` construction.

use grammers_client::tl;

use super::error::StreamError;

/// Metadata extracted from the forwarded message in the user's personal streamer bot chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardedDocumentMeta {
    pub forwarded_message_id: i32,
    pub document_id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    pub dc_id: i32,
    pub total_size: u64,
    pub mime_type: String,
    pub filename: String,
}

/// Validates all required metadata fields before stream registration or `InputFileLocation` creation.
pub fn validate_forwarded_document_meta(meta: &ForwardedDocumentMeta) -> Result<(), StreamError> {
    if meta.forwarded_message_id <= 0 {
        return Err(StreamError::InvalidDocumentMetadata(
            "forwarded_message_id must be positive".to_string(),
        ));
    }
    if meta.document_id == 0 {
        return Err(StreamError::InvalidDocumentMetadata(
            "document_id must be non-zero".to_string(),
        ));
    }
    if meta.access_hash == 0 {
        return Err(StreamError::InvalidDocumentMetadata(
            "access_hash must be non-zero".to_string(),
        ));
    }
    if meta.dc_id <= 0 {
        return Err(StreamError::InvalidDocumentMetadata(
            "dc_id must be positive".to_string(),
        ));
    }
    if meta.total_size == 0 {
        return Err(StreamError::InvalidDocumentMetadata(
            "total_size must be greater than zero".to_string(),
        ));
    }
    if meta.file_reference.is_empty() {
        return Err(StreamError::MissingFileReference);
    }
    Ok(())
}

/// Validates `ForwardedDocumentMeta` and constructs a `tl::enums::InputFileLocation::Document`.
pub fn build_document_file_location(
    meta: &ForwardedDocumentMeta,
) -> Result<tl::enums::InputFileLocation, StreamError> {
    validate_forwarded_document_meta(meta)?;

    Ok(tl::types::InputDocumentFileLocation {
        id: meta.document_id,
        access_hash: meta.access_hash,
        file_reference: meta.file_reference.clone(),
        thumb_size: String::new(),
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_meta() -> ForwardedDocumentMeta {
        ForwardedDocumentMeta {
            forwarded_message_id: 42,
            document_id: 9_876_543_210,
            access_hash: 1_234_567_890,
            file_reference: vec![1, 2, 3, 4],
            dc_id: 4,
            total_size: 10 * 1024 * 1024,
            mime_type: "video/x-matroska".to_string(),
            filename: "sample.mkv".to_string(),
        }
    }

    #[test]
    fn builds_input_document_file_location() {
        let meta = valid_meta();
        let location = build_document_file_location(&meta).expect("valid metadata should build");

        match location {
            tl::enums::InputFileLocation::InputDocumentFileLocation(doc) => {
                assert_eq!(doc.id, meta.document_id);
                assert_eq!(doc.access_hash, meta.access_hash);
                assert_eq!(doc.file_reference, meta.file_reference);
                assert_eq!(doc.thumb_size, "");
            }
            other => panic!("unexpected location variant: {other:?}"),
        }
    }

    #[test]
    fn rejects_missing_file_reference() {
        let mut meta = valid_meta();
        meta.file_reference.clear();
        assert_eq!(
            build_document_file_location(&meta),
            Err(StreamError::MissingFileReference)
        );
    }

    #[test]
    fn rejects_invalid_document_metadata() {
        let mut meta = valid_meta();
        meta.document_id = 0;
        assert!(matches!(
            build_document_file_location(&meta),
            Err(StreamError::InvalidDocumentMetadata(_))
        ));

        let mut meta = valid_meta();
        meta.dc_id = 0;
        assert!(matches!(
            build_document_file_location(&meta),
            Err(StreamError::InvalidDocumentMetadata(_))
        ));

        let mut meta = valid_meta();
        meta.total_size = 0;
        assert!(matches!(
            build_document_file_location(&meta),
            Err(StreamError::InvalidDocumentMetadata(_))
        ));
    }
}
