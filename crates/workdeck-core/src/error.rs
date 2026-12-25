//! Error types for the Workdeck domain engine.

use thiserror::Error;

/// Unified error type returned by `workdeck-core` domain operations.
///
/// Sub-crate error variants are boxed to keep `Result<T, WorkdeckError>` compact on the stack.
#[derive(Debug, Error)]
pub enum WorkdeckError {
    /// Requested entity, panel, SOP, or document was not found.
    #[error("not found: {0}")]
    NotFound(String),
    /// Caller supplied malformed or invalid parameters.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// Optimistic concurrency or state conflict.
    #[error("conflict: {0}")]
    Conflict(String),
    /// Conference room panel is already booked for an overlapping time window.
    #[error("room booking conflict: {0}")]
    RoomBookingConflict(String),
    /// Operation was forbidden by policy or capability tier.
    #[error("forbidden: {0}")]
    Forbidden(String),
    /// Caller lacks required scopes or identity binding.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// Error from `cordon-core`.
    #[error(transparent)]
    Cordon(Box<cordon_core::CordonError>),
    /// Error from `cordon-tauri-bridge`.
    #[error(transparent)]
    Bridge(Box<cordon_tauri_bridge::BridgeError>),
    /// Error from `workgraph-schema`.
    #[error(transparent)]
    Schema(Box<workgraph_schema::SchemaError>),
    /// Error from `workgraph-schema::authority_log`.
    #[error(transparent)]
    AuthorityLog(Box<workgraph_schema::authority_log::AuthorityLogError>),
    /// Error from `waybook-spec`.
    #[error(transparent)]
    WaybookSpec(Box<waybook_spec::SpecError>),
    /// Error from `waybook-runtime`.
    #[error(transparent)]
    WaybookRuntime(Box<waybook_runtime::RuntimeError>),
    /// Error from `waybook-store`.
    #[error(transparent)]
    WaybookStore(Box<waybook_store::StoreError>),
    /// Error from `waybook-cordon`.
    #[error(transparent)]
    WaybookCordon(Box<waybook_cordon::CordonExecutorError>),
    /// Error from `weir-manifest`.
    #[error(transparent)]
    WeirManifest(Box<weir_manifest::ManifestError>),
    /// Error from `weir-policy`.
    #[error(transparent)]
    WeirPolicy(Box<weir_policy::PolicyError>),
    /// Error from `telepane-session`.
    #[error(transparent)]
    TelepaneSession(Box<telepane_session::SessionError>),
    /// Error from `telepane-proto` framing codec.
    #[error(transparent)]
    TelepaneCodec(Box<telepane_proto::CodecError>),
    /// Error from `telepane-proto` validation.
    #[error(transparent)]
    TelepaneValidation(Box<telepane_proto::ValidationError>),
    /// Error from `ferry-proto`.
    #[error(transparent)]
    Ferry(Box<ferry_proto::FerryError>),
    /// Error from `tallier-core`.
    #[error(transparent)]
    Tallier(Box<tallier_core::TallierError>),
    /// Error from `tallier-bom`.
    #[error(transparent)]
    TallierBom(Box<tallier_bom::BomError>),
    /// Internal synchronization or runtime error.
    #[error("internal error: {0}")]
    Internal(String),
}

macro_rules! impl_boxed_from {
    ($src:ty, $variant:ident) => {
        impl From<$src> for WorkdeckError {
            fn from(err: $src) -> Self {
                Self::$variant(Box::new(err))
            }
        }
    };
}

impl_boxed_from!(cordon_core::CordonError, Cordon);
impl_boxed_from!(cordon_tauri_bridge::BridgeError, Bridge);
impl_boxed_from!(workgraph_schema::SchemaError, Schema);
impl_boxed_from!(
    workgraph_schema::authority_log::AuthorityLogError,
    AuthorityLog
);
impl_boxed_from!(waybook_spec::SpecError, WaybookSpec);
impl_boxed_from!(waybook_runtime::RuntimeError, WaybookRuntime);
impl_boxed_from!(waybook_store::StoreError, WaybookStore);
impl_boxed_from!(waybook_cordon::CordonExecutorError, WaybookCordon);
impl_boxed_from!(weir_manifest::ManifestError, WeirManifest);
impl_boxed_from!(weir_policy::PolicyError, WeirPolicy);
impl_boxed_from!(telepane_session::SessionError, TelepaneSession);
impl_boxed_from!(telepane_proto::CodecError, TelepaneCodec);
impl_boxed_from!(telepane_proto::ValidationError, TelepaneValidation);
impl_boxed_from!(ferry_proto::FerryError, Ferry);
impl_boxed_from!(tallier_core::TallierError, Tallier);
impl_boxed_from!(tallier_bom::BomError, TallierBom);
