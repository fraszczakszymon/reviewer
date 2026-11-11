//! reviewer-github — the GitHub operation catalog, the transport interface and the typed client.
//! See AGENTS.md. The catalog is the single source of truth for what the app can do on GitHub.

mod api;
pub mod catalog;
mod error;
mod gh;
pub mod stack;
mod transport;
mod types;

pub use api::{GitHub, WriteObserver, WriteOutcome, WriteRequest};
pub use catalog::{Access, OPERATIONS, Operation, OperationId};
pub use error::{Error, GraphQlError, Result};
pub use gh::GhTransport;
pub use stack::{StackMember, StackNode, StackTree, build_stack_trees, stack_path};
pub use transport::{
    HttpResponse, Method, Transport, classify_graphql_errors, interpret_graphql_body,
    interpret_response,
};
pub use types::*;
