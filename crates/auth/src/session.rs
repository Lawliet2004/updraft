use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Serialize;
use tokio::sync::Mutex;

use crate::{
    Account, AuthError, Endpoints, PLAN_SCOPE, Secret, oauth,
    registry::Registry,
    store::{self, Protection, TokenSet, TokenStore},
    unix_now,
};

/// Refresh this long before the access token expires.
const REFRESH_EARLY_SECS: u64 = 5 * 60;

/// The only owner of ChatGPT credentials. Share one per process with `Arc`.
pub struct AuthManager {
    pub(crate) http: reqwest::Client,
    pub(crate) endpoints: Endpoints,
    dir: PathBuf,
    store: Box<dyn TokenStore>,
    /// Held during every read-change-write of credentials in this process. The
    /// lock file does the same between processes.
    ///
    /// The value is a set that the server issued but the disk refused. It is
    /// the only copy of a rotated refresh token, so it is kept and retried.
    unsaved: Mutex<Option<(String, TokenSet)>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionStatus {
    pub account: Option<Account>,
    pub signed_in: bool,
    pub plan_usage: bool,
    pub expires_in_secs: Option<u64>,
    pub protection: Protection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignOut {
    Revoked,
    /// Local tokens are gone, but the server did not confirm. Tell the user to
    /// disconnect the app in ChatGPT settings.
    NotConfirmed,
    WasNotSignedIn,
}

impl AuthManager {
    pub async fn open(dir: &Path) -> Result<Arc<Self>, AuthError> {
        let store = store::open(dir).await;
        Self::with(dir, Endpoints::default(), store)
    }

    pub fn with(
        dir: &Path,
        endpoints: Endpoints,
        store: Box<dyn TokenStore>,
    ) -> Result<Arc<Self>, AuthError> {
        std::fs::create_dir_all(dir)?;
        Ok(Arc::new(Self {
            http: oauth::http_client()?,
            endpoints,
            dir: dir.to_owned(),
            store,
            unsaved: Mutex::new(None),
        }))
    }

    pub(crate) fn registry(&self) -> Result<Registry, AuthError> {
        Registry::load_or_create(&self.dir)
    }

    /// Waits for other processes. The lock is released when the file closes,
    /// even after a crash.
    async fn lock_file(&self) -> Result<File, AuthError> {
        let path = self.dir.join("auth.lock");
        tokio::task::spawn_blocking(move || {
            let file = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
            file.lock()?;
            Ok(file)
        })
        .await
        .map_err(|e| AuthError::Storage(e.to_string()))?
    }

    /// Saves a finished sign-in. Returns true if the account is new here.
    pub(crate) async fn adopt(&self, account: Account, set: TokenSet) -> Result<bool, AuthError> {
        let mut unsaved = self.unsaved.lock().await;
        let _lock = self.lock_file().await?;
        let mut registry = self.registry()?;
        let first_time = !registry.accounts.iter().any(|a| a.sub == account.sub);
        self.store.save(&account.client_id, &set).await?;
        registry.select(account);
        registry.save(&self.dir)?;
        *unsaved = None;
        Ok(first_time)
    }

    /// A token that is good for at least a moment, refreshing it if needed.
    pub async fn access_token(&self) -> Result<Secret, AuthError> {
        self.token(None).await
    }

    /// Call after a 401. Refreshes unless someone already replaced `rejected`.
    pub async fn replace_token(&self, rejected: &Secret) -> Result<Secret, AuthError> {
        self.token(Some(rejected)).await
    }

    async fn token(&self, rejected: Option<&Secret>) -> Result<Secret, AuthError> {
        let mut unsaved = self.unsaved.lock().await;
        let account = self.registry()?.active().cloned().ok_or(AuthError::NotSignedIn)?;
        let id = &account.client_id;

        if unsaved.is_none() {
            // Fast path: no file lock while the saved token is still fresh.
            let set = self.store.load(id).await?.ok_or(AuthError::NotSignedIn)?;
            if usable(&set, rejected) {
                return Ok(set.access_token);
            }
        }

        let _lock = self.lock_file().await?;
        if let Some((owner, set)) = unsaved.take()
            && owner == *id
            && let Err(e) = self.store.save(id, &set).await
        {
            *unsaved = Some((owner, set));
            return Err(e);
        }
        // Read again: another process may have refreshed while we waited.
        let set = self.store.load(id).await?.ok_or(AuthError::NotSignedIn)?;
        if usable(&set, rejected) {
            return Ok(set.access_token);
        }
        let Some(refresh_token) = &set.refresh_token else {
            self.store.clear(id).await?;
            return Err(AuthError::NotSignedIn);
        };
        match oauth::refresh(&self.http, &self.endpoints, id, refresh_token).await {
            Ok(reply) => {
                let new = TokenSet::from_response(reply, Some(&set));
                // The old refresh token is dead now, so save before use.
                if let Err(e) = self.store.save(id, &new).await {
                    *unsaved = Some((id.clone(), new));
                    return Err(e);
                }
                Ok(new.access_token)
            }
            Err(e @ AuthError::RefreshRejected(_)) => {
                self.store.clear(id).await?;
                Err(e)
            }
            // Network trouble or a busy server: the credentials are still good.
            Err(e) => {
                if rejected.is_none() && set.expires_at > unix_now() + 30 {
                    tracing::warn!("early token refresh failed, using the current token: {e}");
                    return Ok(set.access_token);
                }
                Err(e)
            }
        }
    }

    pub async fn status(&self) -> Result<SessionStatus, AuthError> {
        let _guard = self.unsaved.lock().await;
        let account = self.registry()?.active().cloned();
        let set = match &account {
            Some(a) => self.store.load(&a.client_id).await?,
            None => None,
        };
        Ok(SessionStatus {
            account,
            signed_in: set.is_some(),
            plan_usage: set.as_ref().is_some_and(|s| s.has_scope(PLAN_SCOPE)),
            expires_in_secs: set.map(|s| s.expires_at.saturating_sub(unix_now())),
            protection: self.store.protection(),
        })
    }

    /// Saves an API key that the user typed, with the same protection as the
    /// ChatGPT session. It can be used and deleted, but never shown again.
    pub async fn save_key(&self, name: &str, key: Secret) -> Result<(), AuthError> {
        let set = TokenSet {
            access_token: key,
            refresh_token: None,
            expires_at: u64::MAX,
            scope: String::new(),
            earliest_refresh_at: None,
        };
        self.store.save(&key_id(name), &set).await
    }

    pub async fn key(&self, name: &str) -> Result<Option<Secret>, AuthError> {
        Ok(self.store.load(&key_id(name)).await?.map(|set| set.access_token))
    }

    pub async fn delete_key(&self, name: &str) -> Result<(), AuthError> {
        self.store.clear(&key_id(name)).await
    }

    /// The caller must stop its own requests first. The account and client ID
    /// are remembered for the next sign-in.
    pub async fn sign_out(&self) -> Result<SignOut, AuthError> {
        let mut unsaved = self.unsaved.lock().await;
        let _lock = self.lock_file().await?;
        let Some(account) = self.registry()?.active().cloned() else {
            return Ok(SignOut::WasNotSignedIn);
        };
        let id = &account.client_id;
        let set = match unsaved.take() {
            Some((owner, set)) if owner == *id => Some(set),
            // A damaged entry must not make it impossible to sign out.
            _ => self.store.load(id).await.unwrap_or_default(),
        };
        let revoked = match set.as_ref().and_then(|s| s.refresh_token.as_ref()) {
            Some(token) => Some(oauth::revoke(&self.http, &self.endpoints, id, token).await),
            None => None,
        };
        self.store.clear(id).await?;
        Ok(match (set.is_some(), revoked) {
            (false, _) => SignOut::WasNotSignedIn,
            (true, Some(true)) => SignOut::Revoked,
            (true, _) => SignOut::NotConfirmed,
        })
    }
}

/// Client IDs never contain a space, so the two can never be mixed up.
fn key_id(name: &str) -> String {
    format!("api key {name}")
}

fn usable(set: &TokenSet, rejected: Option<&Secret>) -> bool {
    if rejected == Some(&set.access_token) {
        return false;
    }
    let now = unix_now();
    if set.expires_at > now + REFRESH_EARLY_SECS {
        return true;
    }
    // Close to expiry, but the server asked us not to refresh yet.
    set.expires_at > now + 30 && set.earliest_refresh_at.is_some_and(|t| t > now)
}
