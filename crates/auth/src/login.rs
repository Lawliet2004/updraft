use std::time::Duration;

use jsonwebtoken::jwk::JwkSet;
use url::Url;

use crate::{
    APP_NAME, Account, AuthError, AuthManager, PLAN_SCOPE, REGISTRATION_ID, RESOURCE, SCOPES,
    Secret,
    callback::CallbackListener,
    id_token,
    oauth::{self, pkce_challenge, random_token},
    store::TokenSet,
};

const TIME_LIMIT: Duration = Duration::from_secs(5 * 60);

/// A sign-in that is waiting for the browser. The listener is already running.
pub struct PendingLogin {
    listener: CallbackListener,
    url: Url,
    state: String,
    nonce: String,
    verifier: Secret,
    /// The account being signed in to again, if any.
    expected: Option<Account>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginOutcome {
    pub account: Account,
    /// False when the user is signed in but did not grant plan usage.
    pub plan_usage: bool,
    /// True the first time this account is used, to show the plan notice once.
    pub first_time: bool,
}

impl PendingLogin {
    /// Open this in the system browser. It holds no token and no verifier.
    pub fn url(&self) -> &str {
        self.url.as_str()
    }
}

impl AuthManager {
    /// Starts a sign-in. `new_account` registers again instead of reusing the
    /// saved client ID of the selected account.
    pub async fn begin_login(&self, new_account: bool) -> Result<PendingLogin, AuthError> {
        let registry = self.registry()?;
        let expected = registry.active().filter(|_| !new_account).cloned();
        let listener = CallbackListener::bind().await?;
        let (state, nonce) = (random_token(), random_token());
        let verifier = Secret::new(random_token());

        let mut url = Url::parse(&self.endpoints.authorize)
            .map_err(|e| AuthError::Authorization(e.to_string()))?;
        {
            let mut q = url.query_pairs_mut();
            match &expected {
                Some(account) => q.append_pair("client_id", &account.client_id),
                None => q
                    .append_pair("client_id", REGISTRATION_ID)
                    .append_pair("agent_name_hint", APP_NAME),
            };
            q.append_pair("ext_agent_host_id", &registry.host_id)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &listener.redirect_uri)
                .append_pair("scope", SCOPES)
                .append_pair("resource", RESOURCE)
                .append_pair("state", &state)
                .append_pair("nonce", &nonce)
                .append_pair("code_challenge_method", "S256")
                .append_pair("code_challenge", &pkce_challenge(verifier.expose()));
        }
        Ok(PendingLogin { listener, url, state, nonce, verifier, expected })
    }

    /// Waits for the browser, then checks and saves the result. Nothing is
    /// saved unless every check passed. Drop the future to cancel.
    pub async fn finish_login(&self, pending: PendingLogin) -> Result<LoginOutcome, AuthError> {
        let PendingLogin { listener, state, nonce, verifier, expected, .. } = pending;
        let redirect_uri = listener.redirect_uri.clone();
        let reply = listener.wait(&state, &self.endpoints.issuer, TIME_LIMIT).await?;
        let client_id = match (&expected, reply.client_id) {
            (None, Some(issued)) if issued != REGISTRATION_ID => issued,
            (None, _) => return Err(AuthError::RegistrationIncomplete),
            (Some(a), Some(other)) if a.client_id != other => {
                return Err(AuthError::ClientMismatch);
            }
            (Some(a), _) => a.client_id.clone(),
        };

        let tokens = oauth::exchange_code(
            &self.http,
            &self.endpoints,
            &client_id,
            &reply.code,
            &verifier,
            &redirect_uri,
        )
        .await?;
        let id_token =
            tokens.id_token.as_ref().ok_or_else(|| AuthError::IdToken("missing".into()))?;
        let discovery = oauth::discover(&self.http, &self.endpoints).await?;
        let keys: JwkSet =
            self.http.get(&discovery.jwks_uri).send().await?.error_for_status()?.json().await?;
        let identity =
            id_token::verify(id_token, &keys, &self.endpoints.issuer, &client_id, &nonce)?;
        if expected.as_ref().is_some_and(|a| a.sub != identity.sub) {
            return Err(AuthError::AccountMismatch);
        }

        let account =
            Account { client_id, sub: identity.sub, email: identity.email, name: identity.name };
        let set = TokenSet::from_response(tokens, None);
        let plan_usage = set.has_scope(PLAN_SCOPE);
        let first_time = self.adopt(account.clone(), set).await?;
        Ok(LoginOutcome { account, plan_usage, first_time })
    }
}
