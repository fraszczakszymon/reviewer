//! The GitHub operation catalog as the UI sees it. The catalog itself is defined once, in
//! `reviewer_github::catalog::OPERATIONS`; this only shapes it for Settings.

use reviewer_github::catalog::{Access, OPERATIONS, OperationId};
use serde::Serialize;

use crate::Core;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogOperation {
    /// `R1`…`R11`, `W1`…`W8`.
    pub id: OperationId,
    pub access: Access,
    /// What the operation does.
    pub name: String,
    /// When the app performs it.
    pub when: String,
    /// The GitHub API it calls.
    pub api: String,
    /// The fine-grained personal access token permission it needs.
    pub pat_permission: String,
}

impl Core {
    /// Every GitHub operation the app can perform, in catalog order.
    pub fn operation_catalog(&self) -> Vec<CatalogOperation> {
        OPERATIONS
            .iter()
            .map(|op| CatalogOperation {
                id: op.id,
                access: op.access,
                name: op.name.to_string(),
                when: op.when.to_string(),
                api: op.api.to_string(),
                pat_permission: op.pat_permission.to_string(),
            })
            .collect()
    }
}
