use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;

use crate::{AuthError, Secret};

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Identity {
    /// The account identity. The email can change, so it is display only.
    pub sub: String,
    pub email: Option<String>,
    pub name: Option<String>,
    nonce: Option<String>,
}

/// Checks signature, issuer, audience, expiry and nonce.
pub(crate) fn verify(
    token: &Secret,
    keys: &JwkSet,
    issuer: &str,
    client_id: &str,
    nonce: &str,
) -> Result<Identity, AuthError> {
    let bad = |e: jsonwebtoken::errors::Error| AuthError::IdToken(e.to_string());
    let header = decode_header(token.expose()).map_err(bad)?;
    let key = header
        .kid
        .as_deref()
        .and_then(|kid| keys.find(kid))
        .ok_or_else(|| AuthError::IdToken("unknown signing key".into()))?;
    // The algorithm is fixed here, never taken from the token.
    let mut rules = Validation::new(Algorithm::RS256);
    rules.set_issuer(&[issuer]);
    rules.set_audience(&[client_id]);
    rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let key = DecodingKey::from_jwk(key).map_err(bad)?;
    let identity = decode::<Identity>(token.expose(), &key, &rules).map_err(bad)?.claims;
    if identity.nonce.as_deref() != Some(nonce) {
        return Err(AuthError::IdToken("nonce does not match".into()));
    }
    Ok(identity)
}
