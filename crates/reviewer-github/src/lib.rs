//! reviewer-github — the GitHub operation catalog, the transport interface and the typed client.
//! See AGENTS.md. The catalog is the single source of truth for what the app can do on GitHub.
//!
//! - [`GitHub`]: one typed method per catalog operation (R1–R13, W1–W10).
//! - [`Client`]: the real implementation over a [`Transport`]; [`GhTransport`] spawns `gh api`.
//! - [`fake::FakeGitHub`]: an in-memory implementation for behaviour tests.
//! - [`stack::build_stack_trees`]: PR stacks for the PR list.
//! - [`attachments`]: images and videos in comments: their keys in markdown, and the signed links
//!   R13 reads from the rendered bodies.

mod api;
pub mod attachments;
pub mod catalog;
mod client;
mod error;
pub mod fake;
mod gh;
mod pat;
pub mod queries;
pub mod stack;
mod transport;
mod types;
mod wire;

pub use api::{GitHub, WriteObserver, WriteOutcome, WriteRequest};
pub use attachments::{ATTACHMENT_HOST, AttachmentKind, AttachmentLink, attachment_keys};
pub use catalog::{Access, OPERATIONS, Operation, OperationId};
pub use client::Client;
pub use error::{Error, GraphQlError, Result};
pub use gh::GhTransport;
pub use pat::{DEFAULT_API_URL, PatTransport};
pub use stack::{StackMember, StackNode, StackTree, build_stack_trees, stack_path};
pub use transport::{
    HttpResponse, Method, Transport, classify_graphql_errors, interpret_graphql_body,
    interpret_response,
};
pub use types::*;
