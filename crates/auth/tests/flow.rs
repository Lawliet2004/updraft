//! The whole sign-in, refresh and sign-out flow against a mock server that
//! rotates refresh tokens and refuses to see one twice, like the real one.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};

use async_trait::async_trait;
use aws_lc_rs::{
    encoding::AsDer,
    rand::SystemRandom,
    rsa::{KeyPair, KeySize, PublicKeyComponents},
    signature::{KeyPair as _, RSA_PKCS1_SHA256},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde_json::{Value, json};
use updraft_auth::{
    AuthError, AuthManager, Endpoints, LoginOutcome, SignOut,
    store::{FileStore, Protection, TokenSet, TokenStore},
};
use updraft_testkit::{MockServer, Reply, Request};
use url::Url;

const ISS: &str = "https://auth.openai.com";
const ISSUED: &str = "oaiapp_test";
const ALL_SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

struct Server {
    key: KeyPair,
    /// Copied from the browser step to the token step.
    nonce: Mutex<String>,
    challenge: Mutex<String>,
    /// The only refresh token that is valid now.
    current: Mutex<(u32, String)>,
    claims: Mutex<HashMap<&'static str, Value>>,
    scope: Mutex<String>,
    expires_in: Mutex<u64>,
    /// When set, the token endpoint gives this instead.
    token_error: Mutex<Option<(u16, Value)>>,
    tamper: AtomicBool,
    revoke_status: Mutex<u16>,
}

impl Server {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            key: KeyPair::generate(KeySize::Rsa2048).unwrap(),
            nonce: Mutex::default(),
            challenge: Mutex::default(),
            current: Mutex::new((0, "none".into())),
            claims: Mutex::default(),
            scope: Mutex::new(ALL_SCOPES.into()),
            expires_in: Mutex::new(3600),
            token_error: Mutex::default(),
            tamper: AtomicBool::new(false),
            revoke_status: Mutex::new(200),
        })
    }

    fn id_token(&self) -> String {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        let mut claims = json!({
            "iss": ISS, "aud": ISSUED, "sub": "user-1", "email": "a@example.test",
            "exp": now + 3600, "iat": now, "nonce": *self.nonce.lock().unwrap(),
        });
        for (k, v) in self.claims.lock().unwrap().iter() {
            claims[*k] = v.clone();
        }
        let part = |v: &Value| B64.encode(v.to_string());
        let message = format!(
            "{}.{}",
            part(&json!({"alg": "RS256", "kid": "k1", "typ": "JWT"})),
            part(&claims)
        );
        let mut sig = vec![0; self.key.public_modulus_len()];
        self.key
            .sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), message.as_bytes(), &mut sig)
            .unwrap();
        if self.tamper.load(SeqCst) {
            sig[10] ^= 1;
        }
        format!("{message}.{}", B64.encode(sig))
    }

    fn handle(&self, base: &str, r: &Request) -> Reply {
        match r.path.as_str() {
            "/discovery" => Reply::json(
                200,
                &json!({"issuer": ISS, "jwks_uri": format!("{base}/jwks"),
                        "revocation_endpoint": format!("{base}/revoke")}),
            ),
            "/jwks" => {
                let parts: PublicKeyComponents<Vec<u8>> = self.key.public_key().into();
                let _ = self.key.public_key().as_der();
                Reply::json(
                    200,
                    &json!({"keys": [{"kty": "RSA", "kid": "k1", "alg": "RS256", "use": "sig",
                        "n": B64.encode(parts.n), "e": B64.encode(parts.e)}]}),
                )
            }
            "/revoke" => Reply::empty(*self.revoke_status.lock().unwrap()),
            "/token" => self.token(&r.form()),
            _ => Reply::empty(404),
        }
    }

    fn token(&self, form: &HashMap<String, String>) -> Reply {
        if let Some((status, body)) = &*self.token_error.lock().unwrap() {
            return Reply::json(*status, body);
        }
        assert_eq!(form["client_id"], ISSUED, "must never be the registration ID");
        assert_eq!(form["resource"], "https://api.openai.com/v1");
        assert!(!form.contains_key("scope") && !form.contains_key("client_secret"));
        let mut current = self.current.lock().unwrap();
        match form["grant_type"].as_str() {
            "authorization_code" => {
                use sha2::{Digest, Sha256};
                let got = B64.encode(Sha256::digest(form["code_verifier"].as_bytes()));
                assert_eq!(got, *self.challenge.lock().unwrap());
                assert_eq!(form["code"], "the-code");
            }
            "refresh_token" => {
                if form["refresh_token"] != current.1 {
                    return Reply::json(400, &json!({"error": "refresh_token_reused"}));
                }
            }
            other => panic!("unexpected grant {other}"),
        }
        current.0 += 1;
        current.1 = format!("refresh-{}", current.0);
        Reply::json(
            200,
            &json!({"access_token": format!("access-{}", current.0), "refresh_token": current.1,
                "id_token": self.id_token(), "token_type": "Bearer",
                "expires_in": *self.expires_in.lock().unwrap(),
                "scope": *self.scope.lock().unwrap(), "earliest_refresh_at": null}),
        )
    }
}

struct World {
    server: Arc<Server>,
    http: MockServer,
    dir: tempfile::TempDir,
}

impl World {
    async fn new() -> Self {
        let server = Server::new();
        let base = Arc::new(Mutex::new(String::new()));
        let (s, b) = (server.clone(), base.clone());
        let http = MockServer::start(move |r| s.handle(&b.lock().unwrap(), r)).await;
        *base.lock().unwrap() = http.url.clone();
        Self { server, http, dir: tempfile::tempdir().unwrap() }
    }

    fn manager(&self) -> Arc<AuthManager> {
        self.manager_with(Box::new(FileStore::new(self.dir.path())))
    }

    fn manager_with(&self, store: Box<dyn TokenStore>) -> Arc<AuthManager> {
        let base = &self.http.url;
        let endpoints = Endpoints {
            authorize: format!("{base}/authorize"),
            token: format!("{base}/token"),
            discovery: format!("{base}/discovery"),
            issuer: ISS.into(),
        };
        AuthManager::with(self.dir.path(), endpoints, store).unwrap()
    }

    /// Plays the browser: reads the authorize URL, then calls back.
    async fn login_as(
        &self,
        manager: &AuthManager,
        reply: impl Fn(&HashMap<String, String>) -> Vec<(&'static str, String)>,
    ) -> (Result<LoginOutcome, AuthError>, HashMap<String, String>) {
        let pending = manager.begin_login(false).await.unwrap();
        let url = Url::parse(pending.url()).unwrap();
        let sent: HashMap<String, String> = url.query_pairs().into_owned().collect();
        *self.server.nonce.lock().unwrap() = sent["nonce"].clone();
        *self.server.challenge.lock().unwrap() = sent["code_challenge"].clone();
        let back = Url::parse_with_params(&sent["redirect_uri"], reply(&sent)).unwrap();
        let browser = async { reqwest::get(back).await.unwrap().text().await.unwrap() };
        let (result, _page) = tokio::join!(manager.finish_login(pending), browser);
        (result, sent)
    }

    async fn login(&self, manager: &AuthManager) -> Result<LoginOutcome, AuthError> {
        self.login_as(manager, good).await.0
    }

    fn token_calls(&self) -> usize {
        self.http.requests("/token").len()
    }
}

fn good(sent: &HashMap<String, String>) -> Vec<(&'static str, String)> {
    vec![
        ("code", "the-code".into()),
        ("state", sent["state"].clone()),
        ("client_id", ISSUED.into()),
        ("scope", ALL_SCOPES.into()),
    ]
}

#[tokio::test]
async fn first_and_later_sign_ins() {
    let w = World::new().await;
    let m = w.manager();
    let (result, sent) = w.login_as(&m, good).await;
    let outcome = result.unwrap();
    assert!(outcome.first_time && outcome.plan_usage);
    assert_eq!(outcome.account.sub, "user-1");
    assert_eq!(sent["client_id"], "dynamic_agent_client");
    assert_eq!(sent["agent_name_hint"], "Updraft");
    assert_eq!(sent["code_challenge_method"], "S256");
    assert_eq!(sent["scope"], ALL_SCOPES);
    assert!(sent["ext_agent_host_id"].starts_with("urn:uuid:"));
    assert!(sent["redirect_uri"].starts_with("http://127.0.0.1:"));

    // A restart finds the session, and signing in again reuses the client ID.
    let m = w.manager();
    assert_eq!(m.access_token().await.unwrap().expose(), "access-1");
    let (result, again) =
        w.login_as(&m, |s| vec![("code", "the-code".into()), ("state", s["state"].clone())]).await;
    assert!(!result.unwrap().first_time);
    assert_eq!(again["client_id"], ISSUED);
    assert!(!again.contains_key("agent_name_hint"));
    assert_eq!(again["ext_agent_host_id"], sent["ext_agent_host_id"]);
    assert_ne!(again["state"], sent["state"]);
    assert_ne!(again["nonce"], sent["nonce"]);
}

#[tokio::test]
async fn bad_identity_tokens_are_refused() {
    let w = World::new().await;
    let m = w.manager();
    for (claim, value) in [
        ("nonce", json!("someone-elses")),
        ("aud", json!("another-client")),
        ("iss", json!("https://evil.test")),
        ("exp", json!(1_000)),
    ] {
        *w.server.claims.lock().unwrap() = HashMap::from([(claim, value)]);
        let result = w.login(&m).await;
        assert!(matches!(result, Err(AuthError::IdToken(_))), "{claim}: {result:?}");
    }
    w.server.claims.lock().unwrap().clear();
    w.server.tamper.store(true, SeqCst);
    assert!(matches!(w.login(&m).await, Err(AuthError::IdToken(_))));
    // Nothing was saved by any of those attempts.
    assert!(matches!(m.access_token().await, Err(AuthError::NotSignedIn)));
}

#[tokio::test]
async fn incomplete_or_foreign_callbacks_are_refused() {
    let w = World::new().await;
    let m = w.manager();
    let without_id = |s: &HashMap<String, String>| {
        vec![("code", "the-code".into()), ("state", s["state"].clone())]
    };
    let (r, _) = w.login_as(&m, without_id).await;
    assert!(matches!(r, Err(AuthError::RegistrationIncomplete)));
    let denied = |s: &HashMap<String, String>| {
        vec![("error", "access_denied".into()), ("state", s["state"].clone())]
    };
    assert!(matches!(w.login_as(&m, denied).await.0, Err(AuthError::Denied)));
    assert_eq!(w.token_calls(), 0);

    w.login(&m).await.unwrap();
    let foreign = |s: &HashMap<String, String>| {
        vec![
            ("code", "the-code".into()),
            ("state", s["state"].clone()),
            ("client_id", "oaiapp_other".into()),
        ]
    };
    assert!(matches!(w.login_as(&m, foreign).await.0, Err(AuthError::ClientMismatch)));
    w.server.claims.lock().unwrap().insert("sub", json!("user-2"));
    assert!(matches!(w.login(&m).await, Err(AuthError::AccountMismatch)));
    assert_eq!(m.access_token().await.unwrap().expose(), "access-1");
}

#[tokio::test]
async fn signed_in_without_plan_usage() {
    let w = World::new().await;
    *w.server.scope.lock().unwrap() = "openid profile email".into();
    let m = w.manager();
    assert!(!w.login(&m).await.unwrap().plan_usage);
    let status = m.status().await.unwrap();
    assert!(status.signed_in && !status.plan_usage);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refresh_race_refreshes_once() {
    let w = World::new().await;
    *w.server.expires_in.lock().unwrap() = 5;
    // Separate managers hold separate lock handles, as two processes would.
    let managers = [w.manager(), w.manager(), w.manager()];
    w.login(&managers[0]).await.unwrap();
    *w.server.expires_in.lock().unwrap() = 3600;
    let before = w.token_calls();
    let tasks: Vec<_> = (0..30)
        .map(|i| {
            let m = managers[i % 3].clone();
            tokio::spawn(async move { m.access_token().await.unwrap().expose().to_owned() })
        })
        .collect();
    for t in tasks {
        assert_eq!(t.await.unwrap(), "access-2");
    }
    assert_eq!(w.token_calls() - before, 1);
}

#[tokio::test]
async fn a_rejected_token_is_replaced_once() {
    let w = World::new().await;
    let m = w.manager();
    w.login(&m).await.unwrap();
    let old = m.access_token().await.unwrap();
    assert_eq!(m.replace_token(&old).await.unwrap().expose(), "access-2");
    // A second caller with the same stale token gets the new one for free.
    assert_eq!(m.replace_token(&old).await.unwrap().expose(), "access-2");
    assert_eq!(w.token_calls(), 2);
}

#[tokio::test]
async fn only_final_errors_clear_the_session() {
    let w = World::new().await;
    *w.server.expires_in.lock().unwrap() = 5;
    let m = w.manager();
    w.login(&m).await.unwrap();
    for (status, body) in [
        (503, json!({"error": "temporarily_unavailable"})),
        (401, json!({"error": "invalid_client"})),
        (500, Value::Null),
    ] {
        *w.server.token_error.lock().unwrap() = Some((status, body));
        assert!(matches!(m.access_token().await, Err(AuthError::Server { .. })));
        assert!(m.status().await.unwrap().signed_in);
    }
    *w.server.token_error.lock().unwrap() =
        Some((400, json!({"error": {"code": "refresh_token_invalidated"}})));
    assert!(matches!(m.access_token().await, Err(AuthError::RefreshRejected(_))));
    let status = m.status().await.unwrap();
    assert!(!status.signed_in);
    // The client ID survives for the next sign-in.
    assert_eq!(status.account.unwrap().client_id, ISSUED);
}

/// A disk that can be made to refuse writes.
struct Flaky {
    inner: FileStore,
    broken: Arc<AtomicBool>,
}

#[async_trait]
impl TokenStore for Flaky {
    async fn load(&self, id: &str) -> Result<Option<TokenSet>, AuthError> {
        self.inner.load(id).await
    }
    async fn save(&self, id: &str, t: &TokenSet) -> Result<(), AuthError> {
        if self.broken.load(SeqCst) {
            return Err(AuthError::Storage("disk full".into()));
        }
        self.inner.save(id, t).await
    }
    async fn clear(&self, id: &str) -> Result<(), AuthError> {
        self.inner.clear(id).await
    }
    fn protection(&self) -> Protection {
        self.inner.protection()
    }
}

#[tokio::test]
async fn a_rotated_token_survives_a_failed_save() {
    let w = World::new().await;
    *w.server.expires_in.lock().unwrap() = 5;
    let broken = Arc::new(AtomicBool::new(false));
    let m = w.manager_with(Box::new(Flaky {
        inner: FileStore::new(w.dir.path()),
        broken: broken.clone(),
    }));
    w.login(&m).await.unwrap();
    *w.server.expires_in.lock().unwrap() = 3600;
    broken.store(true, SeqCst);
    for _ in 0..3 {
        assert!(matches!(m.access_token().await, Err(AuthError::Storage(_))));
    }
    assert_eq!(w.token_calls(), 2, "must not spend another refresh token");
    broken.store(false, SeqCst);
    assert_eq!(m.access_token().await.unwrap().expose(), "access-2");
    assert_eq!(w.manager().access_token().await.unwrap().expose(), "access-2");
}

#[tokio::test]
async fn sign_out_revokes_then_clears() {
    let w = World::new().await;
    let m = w.manager();
    assert_eq!(m.sign_out().await.unwrap(), SignOut::WasNotSignedIn);
    w.login(&m).await.unwrap();
    assert_eq!(m.sign_out().await.unwrap(), SignOut::Revoked);
    let form = w.http.requests("/revoke")[0].form();
    assert_eq!(form["token"], "refresh-1");
    assert_eq!(form["token_type_hint"], "refresh_token");
    assert_eq!(form["client_id"], ISSUED);
    assert!(matches!(m.access_token().await, Err(AuthError::NotSignedIn)));

    w.login(&m).await.unwrap();
    *w.server.revoke_status.lock().unwrap() = 503;
    assert_eq!(m.sign_out().await.unwrap(), SignOut::NotConfirmed);
    assert!(!m.status().await.unwrap().signed_in);
}

#[tokio::test]
async fn a_wrong_state_does_not_end_the_wait() {
    let w = World::new().await;
    let m = w.manager();
    let pending = m.begin_login(false).await.unwrap();
    let url = Url::parse(pending.url()).unwrap();
    let sent: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let bad =
        Url::parse_with_params(&sent["redirect_uri"], [("state", "x"), ("code", "y")]).unwrap();
    let wait = tokio::time::timeout(Duration::from_millis(400), m.finish_login(pending));
    let (result, page) = tokio::join!(wait, async { reqwest::get(bad).await.unwrap().status() });
    assert_eq!(page, 400);
    assert!(result.is_err(), "still waiting for the real reply");
    assert_eq!(w.token_calls(), 0);
}

#[tokio::test]
async fn files_hold_no_secrets_outside_the_token_store() {
    let w = World::new().await;
    let m = w.manager();
    w.login(&m).await.unwrap();
    let accounts: PathBuf = w.dir.path().join("accounts.json");
    let text = std::fs::read_to_string(accounts).unwrap();
    assert!(!text.contains("access-") && !text.contains("refresh-"));
}
