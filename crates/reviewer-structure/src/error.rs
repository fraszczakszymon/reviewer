use crate::input::SourceError;

/// Everything that can make [`build_structure`](crate::build_structure) fail.
///
/// Parse failures are not errors: a file that doesn't parse becomes a whole-file node.
#[derive(Debug, thiserror::Error)]
pub enum StructureError {
    #[error("could not list the repository's files: {0}")]
    ListPaths(#[source] SourceError),

    #[error("could not read `{path}` at the revision: {source}")]
    ReadFile {
        path: String,
        #[source]
        source: SourceError,
    },

    #[error("layer `{layer}` has an invalid glob `{glob}`: {message}")]
    InvalidGlob {
        layer: String,
        glob: String,
        message: String,
    },

    #[error("changed file `{0}` is listed more than once")]
    DuplicateFile(String),

    #[error("change block `{0}` is listed more than once")]
    DuplicateBlock(String),
}
