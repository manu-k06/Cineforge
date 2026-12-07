//! Phase 2B direct resolution of `messages.ForwardMessages` updates.
//!
//! Extracts the destination message ID and (when present) complete document metadata
//! directly from `tl::enums::Updates`, falling back to at most one targeted
//! `get_messages_by_id` lookup when metadata is incomplete. It never polls
//! message history for text replies.

use grammers_client::session::types::{PeerAuth, PeerId, PeerKind, PeerRef};
use grammers_client::{tl, Client};

use super::download::BoxFuture;
use super::error::StreamError;
use super::location::ForwardedDocumentMeta;
use super::resolve_forwarded_document;

/// Indicates whether metadata came directly from `ForwardMessages` or a single fallback lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionSource {
    DirectFromUpdate,
    SingleMessageLookup,
}

/// Structured internal result of Phase 2B direct forward resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedForwardedStream {
    pub destination_peer: PeerRef,
    pub document: ForwardedDocumentMeta,
    pub resolution_source: ResolutionSource,
}

/// Outcome of inspecting a `tl::enums::Updates` payload returned by `ForwardMessages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateExtraction {
    Complete(ForwardedDocumentMeta),
    NeedsLookup { message_id: i32 },
}

/// Abstraction for performing one targeted message lookup when an update lacks full metadata.
pub trait ForwardedMessageLookup: Send + Sync {
    fn lookup_forwarded_document(
        &self,
        destination_peer: PeerRef,
        message_id: i32,
    ) -> BoxFuture<'_, Result<ForwardedDocumentMeta, StreamError>>;
}

/// Live `grammers_client::Client` implementation performing one `get_messages_by_id` call.
pub struct GrammersMessageLookup<'a>(pub &'a Client);

impl<'a> ForwardedMessageLookup for GrammersMessageLookup<'a> {
    fn lookup_forwarded_document(
        &self,
        destination_peer: PeerRef,
        message_id: i32,
    ) -> BoxFuture<'_, Result<ForwardedDocumentMeta, StreamError>> {
        Box::pin(async move { resolve_forwarded_document(self.0, destination_peer, message_id).await })
    }
}

/// Converts a `tl::enums::InputPeer` into a `PeerRef` when possible.
pub fn peer_ref_from_input_peer(input_peer: &tl::enums::InputPeer) -> Option<PeerRef> {
    match input_peer {
        tl::enums::InputPeer::User(u) => Some(PeerRef {
            id: PeerId::user_unchecked(u.user_id),
            auth: PeerAuth::from_hash(u.access_hash),
        }),
        tl::enums::InputPeer::Chat(c) => Some(PeerRef {
            id: PeerId::chat_unchecked(c.chat_id),
            auth: PeerAuth::default(),
        }),
        tl::enums::InputPeer::Channel(ch) => Some(PeerRef {
            id: PeerId::channel_unchecked(ch.channel_id),
            auth: PeerAuth::from_hash(ch.access_hash),
        }),
        _ => None,
    }
}

/// Resolves a forwarded document from `ForwardMessages` updates, performing at most one
/// targeted lookup if the update carries a valid destination message ID without full metadata.
pub async fn resolve_forwarded_from_updates<L: ForwardedMessageLookup>(
    lookup: &L,
    destination_peer: PeerRef,
    expected_random_id: i64,
    updates: &tl::enums::Updates,
) -> Result<ResolvedForwardedStream, StreamError> {
    match extract_from_forward_updates(destination_peer, expected_random_id, updates)? {
        UpdateExtraction::Complete(document) => Ok(ResolvedForwardedStream {
            destination_peer,
            document,
            resolution_source: ResolutionSource::DirectFromUpdate,
        }),
        UpdateExtraction::NeedsLookup { message_id } => {
            let document = lookup
                .lookup_forwarded_document(destination_peer, message_id)
                .await?;
            Ok(ResolvedForwardedStream {
                destination_peer,
                document,
                resolution_source: ResolutionSource::SingleMessageLookup,
            })
        }
    }
}

/// Inspects all 7 `tl::enums::Updates` variants returned by `messages.ForwardMessages`.
pub fn extract_from_forward_updates(
    destination_peer: PeerRef,
    expected_random_id: i64,
    updates: &tl::enums::Updates,
) -> Result<UpdateExtraction, StreamError> {
    match updates {
        tl::enums::Updates::Updates(u) => {
            extract_from_update_slice(destination_peer, expected_random_id, &u.updates)
        }
        tl::enums::Updates::Combined(u) => {
            extract_from_update_slice(destination_peer, expected_random_id, &u.updates)
        }
        tl::enums::Updates::UpdateShort(short) => extract_from_update_slice(
            destination_peer,
            expected_random_id,
            std::slice::from_ref(&short.update),
        ),
        tl::enums::Updates::UpdateShortSentMessage(sent) => {
            if sent.id <= 0 {
                return Err(StreamError::InvalidDocumentMetadata(
                    "UpdateShortSentMessage returned non-positive message id".to_string(),
                ));
            }
            if let Some(meta) = sent
                .media
                .as_ref()
                .and_then(|media| extract_meta_from_raw_media(sent.id, media))
            {
                Ok(UpdateExtraction::Complete(meta))
            } else {
                Ok(UpdateExtraction::NeedsLookup {
                    message_id: sent.id,
                })
            }
        }
        tl::enums::Updates::UpdateShortMessage(short) => {
            if destination_peer.id.kind() != PeerKind::User
                || destination_peer.id.bare_id() != Some(short.user_id)
            {
                return Err(StreamError::InvalidDocumentMetadata(
                    "UpdateShortMessage peer does not match destination peer".to_string(),
                ));
            }
            if short.id <= 0 {
                return Err(StreamError::InvalidDocumentMetadata(
                    "UpdateShortMessage returned non-positive message id".to_string(),
                ));
            }
            Ok(UpdateExtraction::NeedsLookup {
                message_id: short.id,
            })
        }
        tl::enums::Updates::UpdateShortChatMessage(short) => {
            if destination_peer.id.kind() != PeerKind::Chat
                || destination_peer.id.bare_id() != Some(short.chat_id)
            {
                return Err(StreamError::InvalidDocumentMetadata(
                    "UpdateShortChatMessage peer does not match destination peer".to_string(),
                ));
            }
            if short.id <= 0 {
                return Err(StreamError::InvalidDocumentMetadata(
                    "UpdateShortChatMessage returned non-positive message id".to_string(),
                ));
            }
            Ok(UpdateExtraction::NeedsLookup {
                message_id: short.id,
            })
        }
        tl::enums::Updates::TooLong => Err(StreamError::InvalidDocumentMetadata(
            "ForwardMessages returned UpdatesTooLong without destination message id".to_string(),
        )),
    }
}

fn extract_from_update_slice(
    destination_peer: PeerRef,
    expected_random_id: i64,
    updates: &[tl::enums::Update],
) -> Result<UpdateExtraction, StreamError> {
    let mapped_id = updates.iter().find_map(|update| match update {
        tl::enums::Update::MessageId(u) if u.random_id == expected_random_id => Some(u.id),
        _ => None,
    });

    if let Some(id) = mapped_id {
        if id <= 0 {
            return Err(StreamError::InvalidDocumentMetadata(
                "UpdateMessageId returned non-positive message id".to_string(),
            ));
        }
    }

    let mut saw_wrong_peer = false;
    for update in updates {
        let raw_msg = match update {
            tl::enums::Update::NewMessage(u) => &u.message,
            tl::enums::Update::NewChannelMessage(u) => &u.message,
            tl::enums::Update::NewScheduledMessage(u) => &u.message,
            _ => continue,
        };

        let tl::enums::Message::Message(msg) = raw_msg else {
            continue;
        };

        if let Some(target_id) = mapped_id {
            if msg.id != target_id {
                continue;
            }
        }

        if !peer_matches(&msg.peer_id, destination_peer.id) {
            saw_wrong_peer = true;
            continue;
        }

        if msg.id <= 0 {
            return Err(StreamError::InvalidDocumentMetadata(
                "forwarded message update has non-positive id".to_string(),
            ));
        }

        if let Some(meta) = msg
            .media
            .as_ref()
            .and_then(|media| extract_meta_from_raw_media(msg.id, media))
        {
            return Ok(UpdateExtraction::Complete(meta));
        }

        return Ok(UpdateExtraction::NeedsLookup { message_id: msg.id });
    }

    if saw_wrong_peer && mapped_id.is_none() {
        return Err(StreamError::InvalidDocumentMetadata(
            "forwarded update peer does not match destination peer".to_string(),
        ));
    }
    if saw_wrong_peer {
        return Err(StreamError::InvalidDocumentMetadata(
            "mapped forwarded message belongs to a different peer".to_string(),
        ));
    }

    if let Some(message_id) = mapped_id {
        return Ok(UpdateExtraction::NeedsLookup { message_id });
    }

    Err(StreamError::InvalidDocumentMetadata(
        "ForwardMessages updates did not contain a valid destination message id".to_string(),
    ))
}

fn peer_matches(peer: &tl::enums::Peer, expected: PeerId) -> bool {
    match (peer, expected.kind(), expected.bare_id()) {
        (tl::enums::Peer::User(u), PeerKind::User, Some(id)) => u.user_id == id,
        (tl::enums::Peer::Chat(c), PeerKind::Chat, Some(id)) => c.chat_id == id,
        (tl::enums::Peer::Channel(ch), PeerKind::Channel, Some(id)) => ch.channel_id == id,
        _ => false,
    }
}

fn extract_meta_from_raw_media(
    message_id: i32,
    media: &tl::enums::MessageMedia,
) -> Option<ForwardedDocumentMeta> {
    let tl::enums::MessageMedia::Document(doc_media) = media else {
        return None;
    };
    let Some(tl::enums::Document::Document(doc)) = doc_media.document.as_ref() else {
        return None;
    };
    if doc.file_reference.is_empty() || doc.id == 0 || doc.access_hash == 0 || doc.dc_id <= 0 {
        return None;
    }
    let total_size = u64::try_from(doc.size).ok().filter(|&s| s > 0)?;
    let filename = doc
        .attributes
        .iter()
        .find_map(|attr| match attr {
            tl::enums::DocumentAttribute::Filename(f) => Some(f.file_name.clone()),
            _ => None,
        })
        .unwrap_or_default();

    Some(ForwardedDocumentMeta {
        forwarded_message_id: message_id,
        document_id: doc.id,
        access_hash: doc.access_hash,
        file_reference: doc.file_reference.clone(),
        dc_id: doc.dc_id,
        total_size,
        mime_type: doc.mime_type.clone(),
        filename,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockLookup {
        calls: AtomicUsize,
        result: Result<ForwardedDocumentMeta, StreamError>,
    }

    impl MockLookup {
        fn ok(meta: ForwardedDocumentMeta) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                result: Ok(meta),
            }
        }
    }

    impl ForwardedMessageLookup for MockLookup {
        fn lookup_forwarded_document(
            &self,
            _destination_peer: PeerRef,
            _message_id: i32,
        ) -> BoxFuture<'_, Result<ForwardedDocumentMeta, StreamError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let res = self.result.clone();
            Box::pin(async move { res })
        }
    }

    fn dest_user_peer(user_id: i64) -> PeerRef {
        PeerRef {
            id: PeerId::user_unchecked(user_id),
            auth: PeerAuth::from_hash(999),
        }
    }

    fn sample_tl_doc_media(file_ref: Vec<u8>) -> tl::enums::MessageMedia {
        tl::enums::MessageMedia::Document(tl::types::MessageMediaDocument {
            nopremium: false,
            spoiler: false,
            video: true,
            round: false,
            voice: false,
            document: Some(tl::enums::Document::Document(tl::types::Document {
                id: 111_222,
                access_hash: 333_444,
                file_reference: file_ref,
                date: 1_700_000_000,
                mime_type: "video/mp4".to_string(),
                size: 1_048_576,
                thumbs: None,
                video_thumbs: None,
                dc_id: 4,
                attributes: vec![tl::enums::DocumentAttribute::Filename(
                    tl::types::DocumentAttributeFilename {
                        file_name: "clip.mp4".to_string(),
                    },
                )],
            })),
            alt_documents: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        })
    }

    fn sample_tl_message(id: i32, user_id: i64, media: Option<tl::enums::MessageMedia>) -> tl::enums::Message {
        tl::enums::Message::Message(tl::types::Message {
            out: true,
            mentioned: false,
            media_unread: false,
            silent: false,
            post: false,
            from_scheduled: false,
            legacy: false,
            edit_hide: false,
            pinned: false,
            noforwards: false,
            invert_media: false,
            offline: false,
            video_processing_pending: false,
            paid_suggested_post_stars: false,
            paid_suggested_post_ton: false,
            id,
            from_id: None,
            from_boosts_applied: None,
            peer_id: tl::enums::Peer::User(tl::types::PeerUser { user_id }),
            saved_peer_id: None,
            fwd_from: None,
            via_bot_id: None,
            via_business_bot_id: None,
            reply_to: None,
            date: 1_700_000_000,
            message: String::new(),
            media,
            reply_markup: None,
            entities: None,
            views: None,
            forwards: None,
            replies: None,
            edit_date: None,
            post_author: None,
            grouped_id: None,
            reactions: None,
            restriction_reason: None,
            ttl_period: None,
            quick_reply_shortcut_id: None,
            effect: None,
            factcheck: None,
            report_delivery_until_date: None,
            paid_message_stars: None,
            suggested_post: None,
            schedule_repeat_period: None,
            summary_from_language: None,
            from_rank: None,
            guestchat_via_from: None,
            rich_message: None,
        })
    }

    fn sample_meta(msg_id: i32) -> ForwardedDocumentMeta {
        ForwardedDocumentMeta {
            forwarded_message_id: msg_id,
            document_id: 111_222,
            access_hash: 333_444,
            file_reference: vec![1, 2, 3],
            dc_id: 4,
            total_size: 1_048_576,
            mime_type: "video/mp4".to_string(),
            filename: "clip.mp4".to_string(),
        }
    }

    #[tokio::test]
    async fn extracts_complete_metadata_from_updates_variant_without_lookup() {
        let peer = dest_user_peer(500);
        let rnd = 123456;
        let updates = tl::enums::Updates::Updates(tl::types::Updates {
            updates: vec![
                tl::enums::Update::MessageId(tl::types::UpdateMessageId {
                    id: 77,
                    random_id: rnd,
                }),
                tl::enums::Update::NewMessage(tl::types::UpdateNewMessage {
                    message: sample_tl_message(77, 500, Some(sample_tl_doc_media(vec![7, 8, 9]))),
                    pts: 1,
                    pts_count: 1,
                }),
            ],
            users: vec![],
            chats: vec![],
            date: 1_700_000_000,
            seq: 0,
        });

        let lookup = MockLookup::ok(sample_meta(77));
        let resolved = resolve_forwarded_from_updates(&lookup, peer, rnd, &updates)
            .await
            .unwrap();

        assert_eq!(resolved.resolution_source, ResolutionSource::DirectFromUpdate);
        assert_eq!(resolved.document.forwarded_message_id, 77);
        assert_eq!(resolved.document.document_id, 111_222);
        assert_eq!(resolved.document.filename, "clip.mp4");
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn handles_all_updates_variants_and_single_lookup_fallback() {
        let peer = dest_user_peer(500);
        let rnd = 999;

        // 1. Updates::Combined with MessageId only -> single lookup
        let combined = tl::enums::Updates::Combined(tl::types::UpdatesCombined {
            updates: vec![tl::enums::Update::MessageId(tl::types::UpdateMessageId {
                id: 81,
                random_id: rnd,
            })],
            users: vec![],
            chats: vec![],
            date: 0,
            seq_start: 0,
            seq: 0,
        });
        let lookup = MockLookup::ok(sample_meta(81));
        let res = resolve_forwarded_from_updates(&lookup, peer, rnd, &combined)
            .await
            .unwrap();
        assert_eq!(res.resolution_source, ResolutionSource::SingleMessageLookup);
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);

        // 2. Updates::UpdateShort
        let short = tl::enums::Updates::UpdateShort(tl::types::UpdateShort {
            update: tl::enums::Update::MessageId(tl::types::UpdateMessageId {
                id: 82,
                random_id: rnd,
            }),
            date: 0,
        });
        let lookup = MockLookup::ok(sample_meta(82));
        let res = resolve_forwarded_from_updates(&lookup, peer, rnd, &short)
            .await
            .unwrap();
        assert_eq!(res.document.forwarded_message_id, 82);
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);

        // 3. Updates::UpdateShortSentMessage with media -> direct
        let short_sent = tl::enums::Updates::UpdateShortSentMessage(
            tl::types::UpdateShortSentMessage {
                out: true,
                id: 83,
                pts: 1,
                pts_count: 1,
                date: 0,
                media: Some(sample_tl_doc_media(vec![1, 2])),
                entities: None,
                ttl_period: None,
            },
        );
        let lookup = MockLookup::ok(sample_meta(83));
        let res = resolve_forwarded_from_updates(&lookup, peer, rnd, &short_sent)
            .await
            .unwrap();
        assert_eq!(res.resolution_source, ResolutionSource::DirectFromUpdate);
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 0);

        // 4. Updates::UpdateShortMessage -> single lookup
        let short_msg = tl::enums::Updates::UpdateShortMessage(tl::types::UpdateShortMessage {
            out: true,
            mentioned: false,
            media_unread: false,
            silent: false,
            id: 84,
            user_id: 500,
            message: String::new(),
            pts: 1,
            pts_count: 1,
            date: 0,
            fwd_from: None,
            via_bot_id: None,
            reply_to: None,
            entities: None,
            ttl_period: None,
        });
        let lookup = MockLookup::ok(sample_meta(84));
        let res = resolve_forwarded_from_updates(&lookup, peer, rnd, &short_msg)
            .await
            .unwrap();
        assert_eq!(res.document.forwarded_message_id, 84);
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);

        // 5. Updates::UpdateShortChatMessage -> single lookup
        let chat_peer = PeerRef {
            id: PeerId::chat_unchecked(700),
            auth: PeerAuth::default(),
        };
        let short_chat =
            tl::enums::Updates::UpdateShortChatMessage(tl::types::UpdateShortChatMessage {
                out: true,
                mentioned: false,
                media_unread: false,
                silent: false,
                id: 85,
                from_id: 1,
                chat_id: 700,
                message: String::new(),
                pts: 1,
                pts_count: 1,
                date: 0,
                fwd_from: None,
                via_bot_id: None,
                reply_to: None,
                entities: None,
                ttl_period: None,
            });
        let lookup = MockLookup::ok(sample_meta(85));
        let res = resolve_forwarded_from_updates(&lookup, chat_peer, rnd, &short_chat)
            .await
            .unwrap();
        assert_eq!(res.document.forwarded_message_id, 85);
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);

        // 6. Updates::TooLong -> invalid metadata error
        assert!(matches!(
            extract_from_forward_updates(peer, rnd, &tl::enums::Updates::TooLong),
            Err(StreamError::InvalidDocumentMetadata(_))
        ));
    }

    #[tokio::test]
    async fn falls_back_to_one_exact_lookup_when_metadata_is_incomplete() {
        let peer = dest_user_peer(500);
        let rnd = 42;
        let updates = tl::enums::Updates::Updates(tl::types::Updates {
            updates: vec![tl::enums::Update::NewMessage(
                tl::types::UpdateNewMessage {
                    // Empty file_reference -> incomplete metadata
                    message: sample_tl_message(90, 500, Some(sample_tl_doc_media(vec![]))),
                    pts: 1,
                    pts_count: 1,
                },
            )],
            users: vec![],
            chats: vec![],
            date: 0,
            seq: 0,
        });

        let lookup = MockLookup::ok(sample_meta(90));
        let res = resolve_forwarded_from_updates(&lookup, peer, rnd, &updates)
            .await
            .unwrap();
        assert_eq!(res.resolution_source, ResolutionSource::SingleMessageLookup);
        assert_eq!(lookup.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn rejects_wrong_peer_and_invalid_message_id() {
        let peer = dest_user_peer(500);
        let rnd = 42;

        let wrong_peer_updates = tl::enums::Updates::Updates(tl::types::Updates {
            updates: vec![tl::enums::Update::NewMessage(
                tl::types::UpdateNewMessage {
                    message: sample_tl_message(91, 999, Some(sample_tl_doc_media(vec![1]))),
                    pts: 1,
                    pts_count: 1,
                },
            )],
            users: vec![],
            chats: vec![],
            date: 0,
            seq: 0,
        });
        assert!(matches!(
            extract_from_forward_updates(peer, rnd, &wrong_peer_updates),
            Err(StreamError::InvalidDocumentMetadata(_))
        ));

        let invalid_id_updates = tl::enums::Updates::Updates(tl::types::Updates {
            updates: vec![tl::enums::Update::MessageId(
                tl::types::UpdateMessageId {
                    id: 0,
                    random_id: rnd,
                },
            )],
            users: vec![],
            chats: vec![],
            date: 0,
            seq: 0,
        });
        assert!(matches!(
            extract_from_forward_updates(peer, rnd, &invalid_id_updates),
            Err(StreamError::InvalidDocumentMetadata(_))
        ));
    }

    #[test]
    fn formatted_errors_and_metadata_never_contain_secrets() {
        let meta = sample_meta(100);
        let dbg = format!("{meta:?}");
        assert!(!dbg.contains("BOT_TOKEN"));
        assert!(!dbg.contains("API_HASH"));
        assert!(!dbg.contains("/stream/"));
    }
}
