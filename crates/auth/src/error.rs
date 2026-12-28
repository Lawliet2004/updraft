use std::io;

/// Why the server refused a refresh token. All of these are final: the tokens
/// are gone and the user has to sign in again with the saved client ID.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the sign-in is no longer valid ({code})")]
pub struct RefreshRejected {
    pub code: String,
}

impl RefreshRejected {
    const CODES: [&'static str; 6] = [
        "invalid_grant",
        "invalid_refresh_token",
        "token_expired",
        "refresh_token_expired",
        "refresh_token_invalidated",
        "refresh_token_reused",
    ];

    pub(crate) fn from_code(code: &str) -> Option<Self> {
        Self::CODES.contains(&code).then(|| Self { code: code.to_owned() })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("nobody is signed in")]
    NotSignedIn,
    #[error("sign-in was cancelled")]
    Denied,
    #[error("sign-in took longer than five minutes")]
    TimedOut,
    #[error("sign-in failed: {0}")]
    Authorization(String),
    #[error("the sign-in reply had no client ID, so registration is not complete")]
    RegistrationIncomplete,
    #[error("the sign-in reply was for a different client")]
    ClientMismatch,
    #[error("you signed in with a different account than the one selected")]
    AccountMismatch,
    #[error("the identity token was rejected: {0}")]
    IdToken(String),
    #[error(transparent)]
    RefreshRejected(#[from] RefreshRejected),
    #[error("the server returned {status} ({code})")]
    Server { status: u16, code: String },
    #[error("could not reach the sign-in server: {0}")]
    Network(String),
    #[error("could not read or save credentials: {0}")]
    Storage(String),
    #[error("could not open the local sign-in listener: {0}")]
    Listener(io::Error),
}

impl From<reqwest::Error> for AuthError {
    fn from(e: reqwest::Error) -> Self {
        // `without_url`, because an error must never carry a query string.
        Self::Network(e.without_url().to_string())
    }
}

impl From<io::Error> for AuthError {
    fn from(e: io::Error) -> Self {
        Self::Storage(e.to_string())
    }
}
