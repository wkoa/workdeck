//! Host-only bindings for the default model connection. Never include the
//! bindings directory in portable workspace exports.
use crate::snapshot::atomic_write_file;
use crate::{AtomicJsonStore, StorageError};
use serde::{Deserialize, Serialize};
use std::fs;
use uuid::Uuid;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct LocalBinding {
    endpoint: String,
    value: String,
}

impl AtomicJsonStore {
    fn binding_path(&self, id: Uuid) -> std::path::PathBuf {
        self.root()
            .join("model-bindings")
            .join(format!("{id}.json"))
    }
    /// Write the new binding first. The host commits the reference later, and
    /// may retire a superseded file only after a successful workspace commit.
    pub fn create_model_binding(&self, endpoint: &str, value: &str) -> Result<Uuid, StorageError> {
        if endpoint.trim().is_empty()
            || value.trim().is_empty()
            || value.len() > 16 * 1024
            || value.chars().any(char::is_control)
        {
            return Err(StorageError::InvalidCredential(
                "invalid model credential".into(),
            ));
        }
        let id = Uuid::new_v4();
        let secret = LocalBinding {
            endpoint: endpoint.into(),
            value: value.into(),
        };
        let bytes = Zeroizing::new(serde_json::to_vec(&secret)?);
        atomic_write_file(&self.binding_path(id), &bytes)?;
        Ok(id)
    }
    /// Local boot only. An imported archive must never supply a binding for lookup.
    pub fn model_binding(&self, id: Uuid, endpoint: &str) -> Result<Option<String>, StorageError> {
        let bytes = match fs::read(self.binding_path(id)) {
            Ok(bytes) => Zeroizing::new(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut secret: LocalBinding = serde_json::from_slice(&bytes)?;
        if secret.endpoint != endpoint || secret.value.is_empty() {
            return Ok(None);
        }
        Ok(Some(std::mem::take(&mut secret.value)))
    }
    /// Retire a credential file created by this store. No caller-provided path is used.
    pub fn retire_model_binding(&self, id: Uuid) -> Result<(), StorageError> {
        match fs::remove_file(self.binding_path(id)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other.map_err(StorageError::Io),
        }
    }
}
