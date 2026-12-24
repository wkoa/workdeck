//! A preview of a selected note, entirely on the owner-local desk.
//! No inference result routes directly to a command.
use super::*;
use workgraph_schema::{
    intent::{IntentDraft, IntentKind},
    provenance::{Pointer, ScopedReference, Visible},
    EntityKind, EntityRef,
};

pub(super) fn origin(
    owner: &str,
    kind: EntityKind,
    id: Uuid,
    revision: u64,
) -> Result<ScopedReference> {
    let r = ScopedReference {
        entity: EntityRef::new(kind, id.to_string())?,
        scope: owner.into(),
        revision,
        deleted: false,
    };
    if !r.valid() {
        return Err(invalid("invalid reference origin"));
    }
    Ok(r)
}

impl Desk {
    fn current_note_origin(&self, owner: &str, note: &Capture) -> Result<ScopedReference> {
        let revision = self
            .events
            .iter()
            .rev()
            .find(|e| {
                e.target == note.id
                    && matches!(
                        e.action.as_str(),
                        "personal.inbox.capture"
                            | "personal.inbox.label"
                            | "personal.inbox.resolve"
                    )
            })
            .ok_or_else(absent)?
            .revision;
        origin(owner, EntityKind::Note, note.id, revision)
    }
    pub(super) fn note_origin(&self, owner: &str, id: Uuid) -> Result<ScopedReference> {
        let n = self
            .inbox
            .notes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(absent)?;
        self.current_note_origin(owner, n)
    }
    pub fn plan_preview(&self, owner: &str, id: Uuid) -> Result<IntentDraft> {
        let n = self
            .inbox
            .notes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(absent)?;
        let source = self.current_note_origin(owner, n)?;
        let source = Pointer::Scoped(source.clone())
            .resolve(owner, None, |entity| {
                let verified = self
                    .inbox
                    .notes
                    .iter()
                    .find(|note| note.id.to_string() == entity.id)?;
                if entity.kind != EntityKind::Note {
                    return None;
                }
                Some(Visible {
                    origin: self.current_note_origin(owner, verified).ok()?,
                    value: verified,
                })
            })
            .ok_or_else(absent)?
            .origin;
        let parent = if let Some(id) = n.project_id {
            if !self.projects.iter().any(|p| p.id == id) {
                return Err(absent());
            }
            let event = self
                .events
                .iter()
                .find(|e| {
                    e.target == id
                        && matches!(
                            e.action.as_str(),
                            "personal.inbox.opc" | "personal.project.create"
                        )
                })
                .ok_or_else(absent)?;
            Some(origin(owner, EntityKind::Project, id, event.revision)?)
        } else {
            None
        };
        let text = n.text.to_lowercase();
        let mut candidates = BTreeSet::new();
        for (kind, keywords) in [
            (IntentKind::Remind, &["提醒", "别忘", "remind"][..]),
            (
                IntentKind::Check,
                &["核对", "检查", "验证", "复查", "check", "verify"][..],
            ),
            (
                IntentKind::Delegate,
                &["草稿", "起草", "写一份", "委派", "draft", "delegate"][..],
            ),
        ] {
            if keywords.iter().any(|w| text.contains(w)) {
                candidates.insert(kind);
            }
        }
        let existing = match n.label.unwrap_or(n.predicted) {
            Intent::Note => IntentKind::Note,
            Intent::Remind => IntentKind::Remind,
            Intent::Check => IntentKind::Check,
            Intent::Draft => IntentKind::Delegate,
        };
        // Prediction/label conflicts are candidates, never implied permission.
        candidates.insert(existing);
        IntentDraft::preview(source, parent, self.revision, candidates)
            .ok_or_else(|| invalid("invalid intent preview"))
    }
}
