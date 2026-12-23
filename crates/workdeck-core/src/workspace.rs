//! Agent-Native office workspace collaboration state backed by `workgraph-schema`.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use workgraph_schema::{
    Block, BlockKind, CalloutTone, Document, DocumentPatch, EntityKind, EntityRef, InteractiveCard,
    WorkspaceGraph,
};

use crate::error::WorkdeckError;

/// Default office operations channel seeded in demo mode.
pub const DEFAULT_OPS_CHANNEL: &str = "#ops-conference-rooms";

/// Default seeded conference room runbook document identifier.
pub const DEMO_RUNBOOK_DOC_ID: &str = "doc-room-301-ops";

/// Default simulated conference panel identifier.
pub const DEMO_PANEL_ID: &str = "panel-room-301";

/// Structured workspace channel message optionally carrying a validated [`InteractiveCard`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelMessage {
    /// Unique message identifier.
    pub id: String,
    /// Channel name (e.g., `"#ops-conference-rooms"`).
    pub channel: String,
    /// Human or agent author identifier (e.g., `"alice@example.com"`).
    pub author: String,
    /// Plain-text message body.
    pub body: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Optional validated Agent-Native interactive card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<InteractiveCard>,
}

/// Bidirectional backlink snapshot for a canonical `workgraph://<kind>/<id>` URI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacklinksView {
    /// Canonical URI queried.
    pub uri: String,
    /// Entities (documents and interactive cards) linking TO `uri`.
    pub incoming: Vec<String>,
    /// Entities directly referenced BY `uri`.
    pub outgoing: Vec<String>,
}

/// In-memory collaboration store managing channel feeds, dual-representation documents,
/// interactive cards, and bidirectional [`WorkspaceGraph`] backlinks.
#[derive(Debug, Default)]
pub struct WorkspaceStore {
    graph: WorkspaceGraph,
    document_ids: BTreeSet<String>,
    messages: Vec<ChannelMessage>,
}

impl WorkspaceStore {
    /// Creates an empty [`WorkspaceStore`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Populates clean RFC 5737 / RFC 2606 demo workspace content:
    /// - Channel `#ops-conference-rooms`
    /// - Incident runbook `workgraph://document/doc-room-301-ops` embedding
    ///   `workgraph://endpoint/panel-room-301`
    pub fn seed_demo(&mut self) -> Result<(), WorkdeckError> {
        let panel_ref = EntityRef::new(EntityKind::Endpoint, DEMO_PANEL_ID)?;
        let runbook = Document::new(
            DEMO_RUNBOOK_DOC_ID,
            "Conference Room 301 Panel Operations Runbook",
            vec![
                Block::new(
                    "b1",
                    BlockKind::Heading {
                        level: 2,
                        text: "Daily Verification Checklist".into(),
                    },
                )?,
                Block::new(
                    "b2",
                    BlockKind::ChecklistItem {
                        checked: false,
                        text: "Inspect panel thermal, battery, and Device Owner telemetry".into(),
                    },
                )?,
                Block::new(
                    "b3",
                    BlockKind::ChecklistItem {
                        checked: false,
                        text: "Verify 6-digit wireless casting receiver pairing flow".into(),
                    },
                )?,
                Block::new(
                    "b4",
                    BlockKind::ChecklistItem {
                        checked: false,
                        text: "Verify signed Weir Ed25519 APK manifest prior to OTA install".into(),
                    },
                )?,
                Block::new(
                    "b5",
                    BlockKind::Callout {
                        tone: CalloutTone::Warning,
                        text: "L2 actions (app restart, OTA install, reboot) require explicit human approval.\nL3 factory reset is permanently hard-denied.".into(),
                    },
                )?,
                Block::new(
                    "b6",
                    BlockKind::CodeFence {
                        language: "text".into(),
                        code: "Split-tunnel probe: verify.example.com:443\nAllowed prefixes: 198.51.100.0/24, 203.0.113.0/24\nOTA package: org.workdeck.panelagent".into(),
                    },
                )?,
                Block::new(
                    "b7",
                    BlockKind::EntityEmbed {
                        target: panel_ref.clone(),
                        caption: "Conference Room 301 Android Panel".into(),
                    },
                )?,
            ],
        )?;

        self.insert_document(runbook)?;

        self.post_message(
            DEFAULT_OPS_CHANNEL.into(),
            "alice@example.com".into(),
            "Morning check-in: Conference Room 301 panel (workgraph://endpoint/panel-room-301) is online in demo mode. Runbook linked at workgraph://document/doc-room-301-ops.".into(),
            None,
        )?;
        self.post_message(
            DEFAULT_OPS_CHANNEL.into(),
            "workdeck-ops-agent".into(),
            "Standing by on #ops-conference-rooms. Ready to run L0 health/casting diagnostics, Waybook SOPs, and Weir OTA verification.".into(),
            None,
        )?;
        Ok(())
    }

    /// Inserts or replaces a validated [`Document`] in the [`WorkspaceGraph`].
    pub fn insert_document(&mut self, doc: Document) -> Result<EntityRef, WorkdeckError> {
        let id = doc.doc_ref.id.clone();
        let doc_ref = self.graph.insert_document(doc)?;
        self.document_ids.insert(id);
        Ok(doc_ref)
    }

    /// Parses Markdown into a validated [`Document`] and indexes it in [`WorkspaceGraph`].
    pub fn import_markdown(&mut self, id: &str, markdown: &str) -> Result<Document, WorkdeckError> {
        let doc = Document::from_markdown(id, markdown)?;
        self.insert_document(doc.clone())?;
        Ok(doc)
    }

    /// Returns all indexed [`Document`]s sorted by canonical document identifier.
    pub fn list_documents(&self) -> Vec<Document> {
        self.document_ids
            .iter()
            .filter_map(|id| {
                EntityRef::new(EntityKind::Document, id)
                    .ok()
                    .and_then(|r| self.graph.get_document(&r).cloned())
            })
            .collect()
    }

    /// Retrieves a [`Document`] by its bare document identifier (e.g., `"doc-room-301-ops"`).
    pub fn get_document(&self, id: &str) -> Result<Document, WorkdeckError> {
        let doc_ref = EntityRef::new(EntityKind::Document, id)?;
        self.graph
            .get_document(&doc_ref)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("document '{id}' not found")))
    }

    /// Atomically applies a [`DocumentPatch`] with optimistic revision concurrency and
    /// refreshes [`WorkspaceGraph`] backlinks.
    pub fn patch_document(
        &mut self,
        id: &str,
        patch: &DocumentPatch,
    ) -> Result<Document, WorkdeckError> {
        let doc_ref = EntityRef::new(EntityKind::Document, id)?;
        let _next_rev = self.graph.apply_document_patch(&doc_ref, patch)?;
        self.graph
            .get_document(&doc_ref)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("document '{id}' not found")))
    }

    /// Queries incoming and outgoing backlinks for any canonical `workgraph://<kind>/<id>` URI.
    pub fn backlinks(&self, uri: &str) -> Result<BacklinksView, WorkdeckError> {
        let target = EntityRef::parse_uri(uri)?;
        let incoming = self
            .graph
            .incoming_refs(&target)
            .into_iter()
            .map(|r| r.to_uri())
            .collect();
        let outgoing = self
            .graph
            .outgoing_refs(&target)
            .into_iter()
            .map(|r| r.to_uri())
            .collect();
        Ok(BacklinksView {
            uri: target.to_uri(),
            incoming,
            outgoing,
        })
    }

    /// Posts a message (and optional validated [`InteractiveCard`]) into a workspace channel.
    ///
    /// When `card` is `Some`, it is validated and indexed into [`WorkspaceGraph`] so
    /// backlink queries reflect card references (`approval`, `sop_run`, `sop`, `document`).
    pub fn post_message(
        &mut self,
        channel: String,
        author: String,
        body: String,
        card: Option<InteractiveCard>,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let channel_trimmed = channel.trim();
        let author_trimmed = author.trim();
        let body_trimmed = body.trim();
        if channel_trimmed.is_empty() || author_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "message channel and author must not be empty".into(),
            ));
        }
        if body_trimmed.is_empty() && card.is_none() {
            return Err(WorkdeckError::InvalidInput(
                "message body must not be empty when no card is attached".into(),
            ));
        }
        if let Some(ref c) = card {
            self.graph.insert_card(c.clone())?;
        }

        let msg = ChannelMessage {
            id: format!("msg-{}", Uuid::new_v4()),
            channel: channel_trimmed.to_string(),
            author: author_trimmed.to_string(),
            body: body_trimmed.to_string(),
            created_at: Utc::now(),
            card,
        };
        self.messages.push(msg.clone());
        Ok(msg)
    }

    /// Lists messages across all channels or filtered to a specific channel name.
    pub fn list_messages(&self, channel: Option<&str>) -> Vec<ChannelMessage> {
        match channel {
            Some(ch) => self
                .messages
                .iter()
                .filter(|m| m.channel == ch)
                .cloned()
                .collect(),
            None => self.messages.clone(),
        }
    }

    /// Returns the number of stored messages.
    pub fn message_count(&self) -> usize {
        self.messages.len()
    }

    /// Returns the number of indexed documents.
    pub fn document_count(&self) -> usize {
        self.graph.document_count()
    }

    /// Returns the number of indexed interactive cards.
    pub fn card_count(&self) -> usize {
        self.graph.card_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use workgraph_schema::PatchOp;

    #[test]
    fn demo_seed_indexes_runbook_backlinks_and_patches_atomically(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut store = WorkspaceStore::new();
        store.seed_demo()?;

        let links = store.backlinks("workgraph://endpoint/panel-room-301")?;
        assert!(links
            .incoming
            .contains(&"workgraph://document/doc-room-301-ops".to_string()));

        let patched = store.patch_document(
            DEMO_RUNBOOK_DOC_ID,
            &DocumentPatch {
                expected_revision: 1,
                author: "alice@example.com".into(),
                summary: "Complete health verification step".into(),
                ops: vec![PatchOp::ToggleChecklist {
                    block_id: "b2".into(),
                    checked: true,
                }],
            },
        )?;
        assert_eq!(patched.revision, 2);
        assert!(patched.render_markdown().contains("- [x] Inspect panel"));
        Ok(())
    }
}
