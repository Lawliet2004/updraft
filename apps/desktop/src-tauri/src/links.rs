//! Every web page that the app can open by itself.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// From <https://developers.openai.com/siwc/ui-ux-guidelines>.
    ManageUsage,
    ApiKeys,
    Source,
}

impl Link {
    pub const fn url(self) -> &'static str {
        match self {
            Self::ManageUsage => "https://chatgpt.com/settings/usage",
            Self::ApiKeys => "https://platform.openai.com/api-keys",
            Self::Source => "https://github.com/Lawliet2004/updraft",
        }
    }
}
