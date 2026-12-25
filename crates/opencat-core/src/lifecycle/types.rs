
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ir::asset_id::{AssetId, ResourceKind};
use crate::parse::ParsedComposition;
use crate::probe::catalog::PreparedResourceCatalog;

#[derive(Debug, Clone)]
pub struct CompositionDraft {
    pub(super) parsed: ParsedComposition,
    pub(super) requirements: HostRequirements,
}

#[derive(Debug, Clone)]
pub struct HostRequirements {
    pub(super) requests: Vec<ResourceRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceRequest {
    pub asset_id: AssetId,
    pub kind: ResourceKind,
}

#[derive(Debug, Clone)]
pub struct HostInputs {
    pub(super) base_font_faces: Vec<Vec<u8>>,
    pub(super) font_fallback_dirs: Vec<std::path::PathBuf>,
    pub(super) sans_serif_family: String,
    pub(super) monospace_family: String,
    pub(super) catalog: PreparedResourceCatalog,
    pub(super) document_fonts: HashMap<AssetId, Vec<u8>>,
    pub(super) script_texts: HashMap<AssetId, String>,
    pub(super) supplied: HashSet<AssetId>,
    pub(super) confirmed_absent: HashMap<AssetId, String>,
}

#[derive(Debug, Clone)]
pub struct PreparedComposition {
    pub(super) parsed: ParsedComposition,
    pub(super) catalog: PreparedResourceCatalog,
    pub(super) font_db: Arc<fontdb::Database>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareError {
    MissingInput {
        asset_id: AssetId,
        kind: ResourceKind,
    },
    AbsentInput {
        asset_id: AssetId,
        kind: ResourceKind,
        reason: String,
    },
    DuplicateInput { asset_id: AssetId },
    UndeclaredInput { asset_id: AssetId },
    InvalidMetadata {
        asset_id: AssetId,
        kind: ResourceKind,
        reason: String,
    },
    Internal { message: String },
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingInput { asset_id, kind } => {
                write!(
                    f,
                    "prepare missing host input for {kind:?} asset `{}`",
                    asset_id.key
                )
            }
            Self::AbsentInput {
                asset_id,
                kind,
                reason,
            } => {
                write!(
                    f,
                    "prepare absent host input for {kind:?} asset `{}`: {reason}",
                    asset_id.key
                )
            }
            Self::DuplicateInput { asset_id } => {
                write!(
                    f,
                    "prepare duplicate host input for asset `{}`",
                    asset_id.key
                )
            }
            Self::UndeclaredInput { asset_id } => {
                write!(
                    f,
                    "prepare undeclared host input for asset `{}`",
                    asset_id.key
                )
            }
            Self::InvalidMetadata {
                asset_id,
                kind,
                reason,
            } => {
                write!(
                    f,
                    "prepare invalid {kind:?} metadata for asset `{}`: {reason}",
                    asset_id.key
                )
            }
            Self::Internal { message } => write!(f, "prepare internal error: {message}"),
        }
    }
}

impl std::error::Error for PrepareError {}
