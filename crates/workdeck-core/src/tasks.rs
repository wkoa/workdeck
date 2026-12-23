//! Kanban task and project management domain types linked into the Workgraph entity graph.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use workgraph_schema::{EntityKind, EntityRef};

use crate::error::WorkdeckError;

/// Kanban workflow column for a tracked workspace task.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Unstarted task queued in backlog.
    #[default]
    Backlog,
    /// Task actively being worked on.
    InProgress,
    /// Task awaiting peer or operator review.
    InReview,
    /// Completed task.
    Done,
}

impl TaskStatus {
    /// Returns the canonical lowercase snake_case status label.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::InProgress => "in_progress",
            Self::InReview => "in_review",
            Self::Done => "done",
        }
    }
}

/// Priority tier for a tracked workspace task.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    /// Low priority task.
    Low,
    /// Normal priority task.
    #[default]
    Medium,
    /// High priority task.
    High,
    /// Urgent time-critical task.
    Urgent,
}

impl TaskPriority {
    /// Returns the canonical lowercase snake_case priority label.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }
}

/// First-class Kanban task addressable as `workgraph://task/<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskItem {
    /// Canonical lowercase task identifier valid as a `workgraph://task/<id>` segment.
    pub id: String,
    /// Concise task headline.
    pub title: String,
    /// Detailed Markdown or plain-text task description.
    pub description: String,
    /// Current Kanban board column.
    pub status: TaskStatus,
    /// Task priority level.
    pub priority: TaskPriority,
    /// Optional assigned user identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_id: Option<String>,
    /// Creator user identifier or email.
    pub creator_id: String,
    /// Optional ISO-8601 due date string (e.g., `"2026-12-31"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    /// Free-form categorization tags.
    #[serde(default)]
    pub labels: Vec<String>,
    /// Bidirectional Workgraph entity links (documents, conference panels, SOPs, etc.).
    #[serde(default)]
    pub linked_entities: Vec<EntityRef>,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// UTC last-updated timestamp.
    pub updated_at: DateTime<Utc>,
}

impl TaskItem {
    /// Returns the canonical `workgraph://task/<id>` [`EntityRef`] for this task.
    pub fn entity_ref(&self) -> Result<EntityRef, WorkdeckError> {
        Ok(EntityRef::new(EntityKind::Task, &self.id)?)
    }
}

/// Request payload for creating a new [`TaskItem`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTaskInput {
    /// Non-empty task title.
    pub title: String,
    /// Optional task description.
    #[serde(default)]
    pub description: String,
    /// Initial Kanban status (defaults to [`TaskStatus::Backlog`]).
    #[serde(default)]
    pub status: TaskStatus,
    /// Initial priority (defaults to [`TaskPriority::Medium`]).
    #[serde(default)]
    pub priority: TaskPriority,
    /// Optional assigned user identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_id: Option<String>,
    /// Creator user identifier or email.
    pub creator_id: String,
    /// Optional due date string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    /// Optional labels.
    #[serde(default)]
    pub labels: Vec<String>,
    /// Optional Workgraph entities linked to this task.
    #[serde(default)]
    pub linked_entities: Vec<EntityRef>,
}

/// Partial patch payload for updating an existing [`TaskItem`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskUpdate {
    /// Optional replacement title.
    #[serde(default)]
    pub title: Option<String>,
    /// Optional replacement description.
    #[serde(default)]
    pub description: Option<String>,
    /// Optional replacement Kanban status.
    #[serde(default)]
    pub status: Option<TaskStatus>,
    /// Optional replacement priority.
    #[serde(default)]
    pub priority: Option<TaskPriority>,
    /// Optional replacement assignee (`Some(Some(id))` assigns; `Some(None)` clears).
    #[serde(default)]
    pub assignee_id: Option<Option<String>>,
    /// Optional replacement due date (`Some(Some(date))` sets; `Some(None)` clears).
    #[serde(default)]
    pub due_date: Option<Option<String>>,
    /// Optional replacement labels list.
    #[serde(default)]
    pub labels: Option<Vec<String>>,
    /// Optional replacement linked Workgraph entities list.
    #[serde(default)]
    pub linked_entities: Option<Vec<EntityRef>>,
}

/// Optional filter criteria for listing Kanban tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFilter {
    /// Filter by Kanban status column.
    #[serde(default)]
    pub status: Option<TaskStatus>,
    /// Filter by task priority.
    #[serde(default)]
    pub priority: Option<TaskPriority>,
    /// Filter by assigned user ID.
    #[serde(default)]
    pub assignee_id: Option<String>,
    /// Filter by label membership.
    #[serde(default)]
    pub label: Option<String>,
}
