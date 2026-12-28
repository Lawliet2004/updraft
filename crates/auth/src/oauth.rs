//! The token, discovery and revocation requests.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{AuthError, Endpoints, RESOURCE, RefreshRejected, Secret};

pub(crate) fn http_client() -> Result<reqwest::Client, AuthError> {
    Ok(reqwest::Client::builder()
        .user_agent("updraft")
        // A redirect could carry a token to another host.
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()?)
}

/// 256 random bits, as text that is safe in a URL.
pub(crate) fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub(crate) fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[derive(Debug, Deserialize)]
pub(crate) struct Discovery {
    pub issuer: String,
    pub jwks_uri: String,
    pub revocation_endpoint: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenResponse {
    pub access_token: Secret,
    pub refresh_token: Option<Secret>,
    pub id_token: Option<Secret>,
    pub expires_in: u64,
    pub scope: Option<String>,
    /// Returned by the server but not explained in its documentation.
    pub earliest_refresh_at: Option<Value>,
}

pub(crate) async fn discover(
    http: &reqwest::Client,
    endpoints: &Endpoints,
) -> Result<Discovery, AuthError> {
    let d: Discovery =
        http.get(&endpoints.discovery).send().await?.error_for_status()?.json().await?;
    if d.issuer != endpoints.issuer {
        return Err(AuthError::Authorization("unexpected issuer".into()));
    }
    Ok(d)
}

pub(crate) async fn exchange_code(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    client_id: &str,
    code: &Secret,
    verifier: &Secret,
    redirect_uri: &str,
) -> Result<TokenResponse, AuthError> {
    post_token(
        http,
        endpoints,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code.expose()),
            ("code_verifier", verifier.expose()),
            ("redirect_uri", redirect_uri),
            ("resource", RESOURCE),
        ],
    )
    .await
}

pub(crate) async fn refresh(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    client_id: &str,
    refresh_token: &Secret,
) -> Result<TokenResponse, AuthError> {
    let result = post_token(
        http,
        endpoints,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token.expose()),
            ("resource", RESOURCE),
        ],
    )
    .await;
    match result {
        Err(AuthError::Server { status, code }) => Err(match RefreshRejected::from_code(&code) {
            Some(rejected) => rejected.into(),
            None => AuthError::Server { status, code },
        }),
        other => other,
    }
}

async fn post_token(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    form: &[(&str, &str)],
) -> Result<TokenResponse, AuthError> {
    let response = http.post(&endpoints.token).form(form).send().await?;
    let status = response.status();
    if status.is_success() {
        return Ok(response.json().await?);
    }
    let body: Value = response.json().await.unwrap_or(Value::Null);
    Err(AuthError::Server { status: status.as_u16(), code: error_code(&body) })
}

/// Accepts `{"error":"x"}` and `{"error":{"code":"x"}}`. Only a short, plain
/// code is kept, so a reply can never smuggle a token into an error message.
fn error_code(body: &Value) -> String {
    let error = &body["error"];
    error
        .as_str()
        .or_else(|| error["code"].as_str())
        .filter(|c| c.len() <= 64 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .unwrap_or("unknown")
        .to_owned()
}

/// True once the server confirms. Retries network failures and 5xx replies.
pub(crate) async fn revoke(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    client_id: &str,
    refresh_token: &Secret,
) -> bool {
    let mut endpoint = None;
    for attempt in 0..3u32 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(250 << attempt)).await;
        }
        if endpoint.is_none() {
            endpoint = discover(http, endpoints).await.ok().map(|d| d.revocation_endpoint);
        }
        let Some(url) = &endpoint else { continue };
        let sent = http
            .post(url)
            .form(&[
                ("token", refresh_token.expose()),
                ("token_type_hint", "refresh_token"),
                ("client_id", client_id),
            ])
            .send()
            .await;
        match sent {
            Ok(r) if r.status().is_success() => return true,
            Ok(r) if !r.status().is_server_error() => return false,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc_7636_appendix_b() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn error_codes_are_short_and_plain() {
        let code = |s: &str| error_code(&serde_json::from_str(s).unwrap());
        assert_eq!(code(r#"{"error":"invalid_grant"}"#), "invalid_grant");
        assert_eq!(code(r#"{"error":{"code":"token_expired"}}"#), "token_expired");
        assert_eq!(code(r#"{"error":"eyJhbGciOi.secret.sig"}"#), "unknown");
        assert_eq!(code("null"), "unknown");
    }
}
