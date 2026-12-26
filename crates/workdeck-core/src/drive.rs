//! Shared Team Drive domain store: hierarchical folders (`Company`, `Department`, `Personal`),
//! content-addressed file metadata, folder protection, file moves, and download counters.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::WorkdeckError;

/// Default root folder ID for company-wide shared documents and assets.
pub const DEFAULT_COMPANY_SHARED_FOLDER_ID: &str = "folder-company-shared";

/// Default root folder ID for IT & operations runbooks.
pub const DEFAULT_IT_RUNBOOKS_FOLDER_ID: &str = "folder-it-ops-runbooks";

/// Default root folder ID for meeting presentation decks.
pub const DEFAULT_MEETING_DECKS_FOLDER_ID: &str = "folder-meeting-decks";

/// Visibility scope of a [`DriveFolder`] in Shared Team Drive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveScope {
    /// Accessible to all organization members.
    #[default]
    Company,
    /// Scoped to a specific organizational department.
    Department,
    /// Private personal folder owned by a single user.
    Personal,
}

/// Hierarchical folder node in the Shared Team Drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveFolder {
    /// Unique folder identifier.
    pub id: String,
    /// Display folder name.
    pub name: String,
    /// Optional parent folder identifier (`None` for root folders).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Visibility scope (`company`, `department`, or `personal`).
    pub scope: DriveScope,
    /// Optional organizational department identifier when `scope == DriveScope::Department`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub department_id: Option<String>,
    /// User identifier of the folder owner (or `"system"` for default root folders).
    pub owner_id: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// File entry stored inside a [`DriveFolder`] referencing a content-addressed blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveFile {
    /// Unique drive file identifier.
    pub id: String,
    /// Parent [`DriveFolder`] identifier.
    pub folder_id: String,
    /// Content-addressed attachment blob identifier.
    pub blob_id: String,
    /// Sanitized original filename.
    pub filename: String,
    /// MIME content type.
    pub content_type: String,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest of the stored file blob.
    pub sha256_hex: String,
    /// Optional human-readable description or notes.
    #[serde(default)]
    pub description: String,
    /// Uploader user identifier.
    pub uploaded_by: String,
    /// UTC upload timestamp.
    pub uploaded_at: DateTime<Utc>,
    /// Cumulative download count.
    #[serde(default)]
    pub downloads: u64,
}

/// Input payload for adding a file entry into a [`DriveFolder`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddDriveFileInput {
    /// Target [`DriveFolder`] identifier.
    pub folder_id: String,
    /// Content-addressed blob identifier.
    pub blob_id: String,
    /// Original sanitized filename.
    pub filename: String,
    /// MIME content type.
    pub content_type: String,
    /// Payload size in bytes.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest.
    pub sha256_hex: String,
    /// Optional file description.
    #[serde(default)]
    pub description: String,
    /// Uploader user identifier.
    pub uploaded_by: String,
}

/// Returns the 3 default root Shared Team Drive folders (`Company Shared`,
/// `IT & Ops Runbooks`, and `Meeting Decks`).
pub fn default_drive_folders() -> Vec<DriveFolder> {
    let now = Utc::now();
    vec![
        DriveFolder {
            id: DEFAULT_COMPANY_SHARED_FOLDER_ID.into(),
            name: "Company Shared".into(),
            parent_id: None,
            scope: DriveScope::Company,
            department_id: None,
            owner_id: "system".into(),
            created_at: now,
        },
        DriveFolder {
            id: DEFAULT_IT_RUNBOOKS_FOLDER_ID.into(),
            name: "IT & Ops Runbooks".into(),
            parent_id: None,
            scope: DriveScope::Department,
            department_id: Some("dept-it-ops".into()),
            owner_id: "system".into(),
            created_at: now,
        },
        DriveFolder {
            id: DEFAULT_MEETING_DECKS_FOLDER_ID.into(),
            name: "Meeting Decks".into(),
            parent_id: None,
            scope: DriveScope::Company,
            department_id: None,
            owner_id: "system".into(),
            created_at: now,
        },
    ]
}

/// In-memory Shared Team Drive store managing folders, files, and download counters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveStore {
    #[serde(default)]
    folders: Vec<DriveFolder>,
    #[serde(default)]
    files: Vec<DriveFile>,
}

impl Default for DriveStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DriveStore {
    /// Creates a [`DriveStore`] pre-seeded with the 3 default root folders:
    /// `Company Shared`, `IT & Ops Runbooks`, and `Meeting Decks`.
    pub fn new() -> Self {
        Self {
            folders: default_drive_folders(),
            files: Vec::new(),
        }
    }

    /// Reconstructs a [`DriveStore`] from persisted folders and files, ensuring default
    /// root folders exist when restoring from an empty legacy snapshot.
    pub fn from_parts(mut folders: Vec<DriveFolder>, files: Vec<DriveFile>) -> Self {
        if folders.is_empty() && files.is_empty() {
            folders = default_drive_folders();
        }
        Self { folders, files }
    }

    /// Returns all persisted folders.
    pub fn folders(&self) -> &[DriveFolder] {
        &self.folders
    }

    /// Returns all persisted files.
    pub fn files(&self) -> &[DriveFile] {
        &self.files
    }

    /// Returns the total number of drive folders.
    pub fn folder_count(&self) -> usize {
        self.folders.len()
    }

    /// Returns the total number of drive files.
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Creates a new [`DriveFolder`], validating parent existence and preventing duplicate
    /// sibling names within the same parent & scope.
    pub fn create_folder(
        &mut self,
        name: String,
        parent_id: Option<String>,
        scope: DriveScope,
        department_id: Option<String>,
        owner_id: String,
    ) -> Result<DriveFolder, WorkdeckError> {
        let trimmed_name = name.trim();
        let trimmed_owner = owner_id.trim();
        if trimmed_name.is_empty() || trimmed_owner.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "drive folder name and owner_id must not be empty".into(),
            ));
        }

        let clean_parent = parent_id
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
        if let Some(ref pid) = clean_parent {
            if !self.folders.iter().any(|f| f.id == *pid) {
                return Err(WorkdeckError::NotFound(format!(
                    "parent drive folder '{pid}' not found"
                )));
            }
        }

        let clean_dept = department_id
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());

        let duplicate = self.folders.iter().any(|f| {
            f.parent_id == clean_parent
                && f.scope == scope
                && f.name.eq_ignore_ascii_case(trimmed_name)
                && (scope != DriveScope::Personal || f.owner_id == trimmed_owner)
        });
        if duplicate {
            return Err(WorkdeckError::Conflict(format!(
                "drive folder '{trimmed_name}' already exists in this location"
            )));
        }

        let folder = DriveFolder {
            id: format!("folder-{}", Uuid::new_v4()),
            name: trimmed_name.to_string(),
            parent_id: clean_parent,
            scope,
            department_id: clean_dept,
            owner_id: trimmed_owner.to_string(),
            created_at: Utc::now(),
        };
        self.folders.push(folder.clone());
        Ok(folder)
    }

    /// Lists drive folders, optionally filtered by `scope` and/or `parent_id`.
    pub fn list_folders(
        &self,
        scope: Option<DriveScope>,
        parent_id: Option<&str>,
    ) -> Vec<DriveFolder> {
        self.folders
            .iter()
            .filter(|folder| {
                if let Some(s) = scope {
                    if folder.scope != s {
                        return false;
                    }
                }
                if let Some(pid) = parent_id {
                    if folder.parent_id.as_deref() != Some(pid) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect()
    }

    /// Retrieves a single [`DriveFolder`] by ID.
    pub fn get_folder(&self, folder_id: &str) -> Result<DriveFolder, WorkdeckError> {
        self.folders
            .iter()
            .find(|f| f.id == folder_id)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("drive folder '{folder_id}' not found")))
    }

    /// Renames an existing [`DriveFolder`], validating `1..=120` printable characters and
    /// preventing duplicate sibling names within the same parent & scope.
    pub fn rename_folder(
        &mut self,
        folder_id: &str,
        new_name: String,
    ) -> Result<DriveFolder, WorkdeckError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty()
            || trimmed.chars().count() > 120
            || new_name.chars().any(char::is_control)
        {
            return Err(WorkdeckError::InvalidInput(
                "drive folder name must be 1..=120 printable characters".into(),
            ));
        }

        let idx = self
            .folders
            .iter()
            .position(|f| f.id == folder_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("drive folder '{folder_id}' not found"))
            })?;

        let parent_id = self.folders[idx].parent_id.clone();
        let scope = self.folders[idx].scope;
        let owner_id = self.folders[idx].owner_id.clone();

        let duplicate = self.folders.iter().enumerate().any(|(i, f)| {
            i != idx
                && f.parent_id == parent_id
                && f.scope == scope
                && f.name.eq_ignore_ascii_case(trimmed)
                && (scope != DriveScope::Personal || f.owner_id == owner_id)
        });
        if duplicate {
            return Err(WorkdeckError::Conflict(format!(
                "drive folder '{trimmed}' already exists in this location"
            )));
        }

        self.folders[idx].name = trimmed.to_owned();
        Ok(self.folders[idx].clone())
    }

    /// Restores a folder's previous name directly (used for atomic rollback if audit recording fails).
    pub(crate) fn restore_folder_name(&mut self, folder_id: &str, previous_name: String) {
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == folder_id) {
            folder.name = previous_name;
        }
    }

    /// Deletes an empty [`DriveFolder`], returning [`WorkdeckError::Conflict`] if it still
    /// contains child folders or files.
    pub fn delete_folder(&mut self, folder_id: &str) -> Result<DriveFolder, WorkdeckError> {
        let pos = self
            .folders
            .iter()
            .position(|f| f.id == folder_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("drive folder '{folder_id}' not found"))
            })?;

        let has_children = self
            .folders
            .iter()
            .any(|f| f.parent_id.as_deref() == Some(folder_id));
        if has_children {
            return Err(WorkdeckError::Conflict(format!(
                "drive folder '{folder_id}' contains child folders and cannot be deleted"
            )));
        }

        let has_files = self.files.iter().any(|f| f.folder_id == folder_id);
        if has_files {
            return Err(WorkdeckError::Conflict(format!(
                "drive folder '{folder_id}' is not empty and cannot be deleted"
            )));
        }

        Ok(self.folders.remove(pos))
    }

    /// Registers a new [`DriveFile`] inside an existing [`DriveFolder`].
    pub fn add_file(&mut self, input: AddDriveFileInput) -> Result<DriveFile, WorkdeckError> {
        let folder_id = input.folder_id.trim();
        let blob_id = input.blob_id.trim();
        let filename = input.filename.trim();
        let uploaded_by = input.uploaded_by.trim();
        if folder_id.is_empty()
            || blob_id.is_empty()
            || filename.is_empty()
            || uploaded_by.is_empty()
        {
            return Err(WorkdeckError::InvalidInput(
                "folder_id, blob_id, filename, and uploaded_by must not be empty".into(),
            ));
        }
        if !self.folders.iter().any(|f| f.id == folder_id) {
            return Err(WorkdeckError::NotFound(format!(
                "drive folder '{folder_id}' not found"
            )));
        }

        let content_type = if input.content_type.trim().is_empty() {
            "application/octet-stream".to_string()
        } else {
            input.content_type.trim().to_string()
        };

        let file = DriveFile {
            id: format!("dfile-{}", Uuid::new_v4()),
            folder_id: folder_id.to_string(),
            blob_id: blob_id.to_string(),
            filename: filename.to_string(),
            content_type,
            size_bytes: input.size_bytes,
            sha256_hex: input.sha256_hex.trim().to_ascii_lowercase(),
            description: input.description.trim().to_string(),
            uploaded_by: uploaded_by.to_string(),
            uploaded_at: Utc::now(),
            downloads: 0,
        };
        self.files.push(file.clone());
        Ok(file)
    }

    /// Lists drive files, optionally filtered by `folder_id` and case-insensitive substring
    /// `query` on filename or description, sorted newest first.
    pub fn list_files(&self, folder_id: Option<&str>, query: Option<&str>) -> Vec<DriveFile> {
        let needle = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_lowercase);

        let mut indexed: Vec<(usize, &DriveFile)> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| {
                if let Some(fid) = folder_id {
                    if file.folder_id != fid {
                        return false;
                    }
                }
                if let Some(ref q) = needle {
                    if !file.filename.to_lowercase().contains(q)
                        && !file.description.to_lowercase().contains(q)
                    {
                        return false;
                    }
                }
                true
            })
            .collect();

        indexed.sort_by(|a, b| {
            b.1.uploaded_at
                .cmp(&a.1.uploaded_at)
                .then_with(|| b.0.cmp(&a.0))
        });

        indexed.into_iter().map(|(_, f)| f.clone()).collect()
    }

    /// Retrieves a single [`DriveFile`] by ID.
    pub fn get_file(&self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        self.files
            .iter()
            .find(|f| f.id == file_id)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("drive file '{file_id}' not found")))
    }

    /// Moves a [`DriveFile`] into `target_folder_id`.
    pub fn move_file(
        &mut self,
        file_id: &str,
        target_folder_id: &str,
    ) -> Result<DriveFile, WorkdeckError> {
        let target = target_folder_id.trim();
        if !self.folders.iter().any(|f| f.id == target) {
            return Err(WorkdeckError::NotFound(format!(
                "target drive folder '{target}' not found"
            )));
        }
        let file = self
            .files
            .iter_mut()
            .find(|f| f.id == file_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("drive file '{file_id}' not found")))?;
        file.folder_id = target.to_string();
        Ok(file.clone())
    }

    /// Update only the description. Reinstalling a whole workspace snapshot
    /// here would incorrectly interrupt unrelated running jobs.
    pub(crate) fn describe(
        &mut self,
        id: &str,
        description: String,
    ) -> Result<DriveFile, WorkdeckError> {
        let entry = self
            .files
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or_else(|| WorkdeckError::NotFound("drive file".into()))?;
        entry.description = description;
        Ok(entry.clone())
    }

    /// Permanently deletes a [`DriveFile`] metadata record.
    pub fn delete_file(&mut self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        let pos = self
            .files
            .iter()
            .position(|f| f.id == file_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("drive file '{file_id}' not found")))?;
        Ok(self.files.remove(pos))
    }

    /// Increments the download counter for `file_id` and returns the updated [`DriveFile`].
    pub fn increment_download(&mut self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        let file = self
            .files
            .iter_mut()
            .find(|f| f.id == file_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("drive file '{file_id}' not found")))?;
        file.downloads = file.downloads.saturating_add(1);
        Ok(file.clone())
    }
}
