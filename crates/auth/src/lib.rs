//! "Sign in with ChatGPT" for an open-source, locally hosted app.
//!
//! Follows <https://developers.openai.com/siwc/token-sharing-open-source>.
//! Tokens never leave this crate except as a [`Secret`] handed to the HTTP
//! client, and they are never logged.

mod callback;
mod endpoints;
mod error;
mod id_token;
mod login;
mod oauth;
mod registry;
mod secret;
mod session;
pub mod store;

pub use endpoints::Endpoints;
pub use error::{AuthError, RefreshRejected};
pub use login::{LoginOutcome, PendingLogin};
pub use registry::Account;
pub use secret::Secret;
pub use session::{AuthManager, SessionStatus, SignOut};

/// Without this scope the user is signed in, but plan usage is off.
pub const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
pub(crate) const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
pub(crate) const RESOURCE: &str = "https://api.openai.com/v1";
/// Used for the first registration only. Never saved, never sent to the token
/// endpoint.
pub(crate) const REGISTRATION_ID: &str = "dynamic_agent_client";
pub(crate) const APP_NAME: &str = "Updraft";

pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
