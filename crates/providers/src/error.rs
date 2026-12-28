use serde_json::Value;
use updraft_auth::AuthError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// Pause and offer "Manage usage". The reset time is not known.
    UsageLimit,
    /// Explain. Do not retry, and do not start sign-in again.
    NotEligible,
    /// Busy or down. Credentials stay.
    Unavailable,
    /// Remove `param` from the request and remember that. Never resend as is.
    Unsupported {
        param: Option<String>,
    },
    /// Our own mistake: wrong method, endpoint, client or grant.
    Setup,
    /// The token was refused even after a refresh. Not proof of a dead session.
    InvalidUser,
    /// Confirmed: the user has to sign in again.
    SignInRequired,
    /// The user's own daily cap for the API key.
    SpendCap,
    BadRequest,
    /// The model run itself failed.
    Failed,
    /// The model stopped early, for example `steered` or `content_filter`.
    Incomplete {
        reason: String,
    },
    /// The connection ended before the answer did.
    CutOff,
    Network,
    Cancelled,
}

/// `message` is safe to show and to log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ProviderError {
    pub kind: ErrorKind,
    pub message: String,
    pub code: Option<String>,
    pub request_id: Option<String>,
}

impl ProviderError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), code: None, request_id: None }
    }

    pub(crate) fn cut_off() -> Self {
        Self::new(ErrorKind::CutOff, "The connection ended before the answer did.")
    }

    pub(crate) fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Cancelled.")
    }

    /// Safe to send the same request again, because nothing was started.
    pub fn is_retryable(&self) -> bool {
        matches!(self.kind, ErrorKind::Unavailable | ErrorKind::Network)
    }

    /// `status` is `None` for errors that arrive inside a stream.
    pub(crate) fn from_body(status: Option<u16>, body: &Value) -> Self {
        let error = if body["error"].is_object() { &body["error"] } else { body };
        let code = error["code"].as_str().or(error["type"].as_str());
        let param = error["param"].as_str().map(str::to_owned);
        let (kind, message) = classify(status, code.unwrap_or_default(), param);
        let detail = error["message"].as_str().or(body["detail"].as_str());
        Self {
            message: match (&kind, detail) {
                // These need the server's own words to be of any use.
                (
                    ErrorKind::BadRequest | ErrorKind::Failed | ErrorKind::Unsupported { .. },
                    Some(d),
                ) => format!("{message} {}", clip(d)),
                _ => message.to_owned(),
            },
            kind,
            code: code.map(clip),
            request_id: None,
        }
    }
}

fn clip(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(300).collect()
}

fn classify(status: Option<u16>, code: &str, param: Option<String>) -> (ErrorKind, &'static str) {
    use ErrorKind as K;
    match (code, status) {
        ("subscription_sharing_usage_limit_exceeded", _) => {
            (K::UsageLimit, "Your ChatGPT plan has reached its usage limit.")
        }
        ("subscription_sharing_user_not_eligible", _) => (
            K::NotEligible,
            "This ChatGPT account or workspace cannot use its plan with other apps.",
        ),
        ("subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable", _) => {
            (K::Unavailable, "ChatGPT plan usage is not available right now.")
        }
        ("subscription_sharing_unsupported_capability", _) => (
            K::Unsupported { param },
            "The ChatGPT plan route does not support part of this request.",
        ),
        ("subscription_sharing_route_not_supported", _) => {
            (K::Setup, "The app used an address that plan usage does not allow.")
        }
        ("subscription_sharing_invalid_user", _) => {
            (K::InvalidUser, "The server did not accept this sign-in.")
        }
        ("chatpass_v2_scope_not_authorized" | "chatpass_v2_invalid_authorization_context", _) => {
            (K::Setup, "This sign-in was not granted permission for plan usage.")
        }
        ("insufficient_quota", _) => (K::UsageLimit, "This API key has no credit left."),
        (_, Some(401)) => (K::InvalidUser, "The server did not accept these credentials."),
        (_, Some(403)) => (K::NotEligible, "The server refused access for this account."),
        ("rate_limit_exceeded" | "server_error" | "server_is_overloaded" | "slow_down", _)
        | (_, Some(408 | 429 | 500..=599)) => {
            (K::Unavailable, "The model service is busy or not responding.")
        }
        (_, Some(_)) => (K::BadRequest, "The model service refused the request."),
        (_, None) => (K::Failed, "The model could not finish."),
    }
}

impl From<AuthError> for ProviderError {
    fn from(e: AuthError) -> Self {
        let kind = match &e {
            AuthError::NotSignedIn | AuthError::RefreshRejected(_) => ErrorKind::SignInRequired,
            AuthError::Network(_) => ErrorKind::Network,
            AuthError::Server { status: 500.., .. } => ErrorKind::Unavailable,
            _ => ErrorKind::Setup,
        };
        Self::new(kind, e.to_string())
    }
}

impl From<reqwest::Error> for ProviderError {
    fn from(e: reqwest::Error) -> Self {
        Self::new(
            ErrorKind::Network,
            format!("Could not reach the model service: {}", e.without_url()),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn kind(status: u16, code: &str) -> ErrorKind {
        let body = json!({"error": {"code": code, "message": "m", "param": "tools[0]"}});
        ProviderError::from_body(Some(status), &body).kind
    }

    #[test]
    fn documented_codes_map_to_the_right_action() {
        use ErrorKind as K;
        let p = "subscription_sharing_";
        for (status, code, want) in [
            (429, format!("{p}usage_limit_exceeded"), K::UsageLimit),
            (403, format!("{p}user_not_eligible"), K::NotEligible),
            (503, format!("{p}usage_unavailable"), K::Unavailable),
            (503, format!("{p}user_unavailable"), K::Unavailable),
            (
                400,
                format!("{p}unsupported_capability"),
                K::Unsupported { param: Some("tools[0]".into()) },
            ),
            (403, format!("{p}route_not_supported"), K::Setup),
            (401, format!("{p}invalid_user"), K::InvalidUser),
            (403, "chatpass_v2_scope_not_authorized".into(), K::Setup),
            (403, "chatpass_v2_invalid_authorization_context".into(), K::Setup),
        ] {
            assert_eq!(kind(status, &code), want, "{code}");
        }
    }

    #[test]
    fn a_plan_limit_is_never_retried_but_a_busy_server_is() {
        let limit = json!({"error": {"code": "subscription_sharing_usage_limit_exceeded"}});
        assert!(!ProviderError::from_body(Some(429), &limit).is_retryable());
        assert!(ProviderError::from_body(Some(503), &json!({"detail": "x"})).is_retryable());
    }
}
