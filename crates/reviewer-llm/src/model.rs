use serde::{Deserialize, Serialize};

/// Models the app offers. Ids confirmed in the claude-api `shared/models.md` catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Model {
    #[default]
    #[serde(rename = "claude-opus-5-5")]
    Opus55,
    #[serde(rename = "claude-sonnet-5-5")]
    Sonnet55,
    #[serde(rename = "claude-haiku-5-5")]
    Haiku55,
}

impl Model {
    pub const ALL: [Model; 3] = [Model::Opus55, Model::Sonnet55, Model::Haiku55];

    pub fn id(self) -> &'static str {
        match self {
            Model::Opus55 => "claude-opus-5-5",
            Model::Sonnet55 => "claude-sonnet-5-5",
            Model::Haiku55 => "claude-haiku-5-5",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Model::Opus55 => "Claude Opus 5.5",
            Model::Sonnet55 => "Claude Sonnet 5.5",
            Model::Haiku55 => "Claude Haiku 5.5",
        }
    }

    pub fn from_id(id: &str) -> Option<Model> {
        Model::ALL.into_iter().find(|m| m.id() == id)
    }
}
