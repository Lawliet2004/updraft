//! Where tokens live at rest.
//!
//! - Windows: a file encrypted with DPAPI for the current user.
//! - Linux: the Secret Service, or a `0600` file with a warning.
//! - Elsewhere: a `0600` file with a warning.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use updraft_core::config::write_atomic;
use zeroize::Zeroizing;

use crate::{AuthError, Secret, oauth::TokenResponse, unix_now};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: Secret,
    pub refresh_token: Option<Secret>,
    /// Unix seconds.
    pub expires_at: u64,
    pub scope: String,
    pub earliest_refresh_at: Option<u64>,
}

impl TokenSet {
    /// `previous` fills in what a refresh reply may leave out.
    pub(crate) fn from_response(r: TokenResponse, previous: Option<&TokenSet>) -> Self {
        Self {
            access_token: r.access_token,
            refresh_token: r
                .refresh_token
                .or_else(|| previous.and_then(|p| p.refresh_token.clone())),
            expires_at: unix_now().saturating_add(r.expires_in),
            scope: r.scope.or_else(|| previous.map(|p| p.scope.clone())).unwrap_or_default(),
            // Undocumented, so only an obvious Unix time is trusted.
            earliest_refresh_at: r.earliest_refresh_at.and_then(|v| v.as_u64()),
        }
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        self.scope.split_whitespace().any(|s| s == scope)
    }
}

/// How well the tokens are protected. Shown to the user when it is weak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// Encrypted by the operating system for this user.
    System,
    /// Only file permissions protect the tokens.
    PlainFile,
}

#[async_trait]
pub trait TokenStore: Send + Sync {
    async fn load(&self, client_id: &str) -> Result<Option<TokenSet>, AuthError>;
    /// Must be atomic: after a crash, either the old or the new set is there.
    async fn save(&self, client_id: &str, tokens: &TokenSet) -> Result<(), AuthError>;
    async fn clear(&self, client_id: &str) -> Result<(), AuthError>;
    fn protection(&self) -> Protection;
}

/// Picks the best store this computer offers.
pub async fn open(dir: &Path) -> Box<dyn TokenStore> {
    #[cfg(target_os = "linux")]
    {
        // Tokens already saved in the file must stay readable.
        if !FileStore::has_tokens(dir) {
            match linux::SecretServiceStore::connect().await {
                Ok(store) => return Box::new(store),
                Err(e) => tracing::warn!("no Secret Service, using a private file instead: {e}"),
            }
        }
    }
    Box::new(FileStore::new(dir))
}

fn encode(tokens: &TokenSet) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    serde_json::to_vec(tokens).map(Zeroizing::new).map_err(|e| AuthError::Storage(e.to_string()))
}

fn decode(bytes: &[u8]) -> Result<TokenSet, AuthError> {
    // The parser's message could quote the content, so it is not passed on.
    serde_json::from_slice(bytes)
        .map_err(|_| AuthError::Storage("the saved sign-in is damaged".into()))
}

/// One file per client ID. On Windows the content is encrypted with DPAPI.
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.join("tokens") }
    }

    #[cfg(target_os = "linux")]
    fn has_tokens(dir: &Path) -> bool {
        std::fs::read_dir(dir.join("tokens")).is_ok_and(|mut d| d.next().is_some())
    }

    fn path(&self, client_id: &str) -> PathBuf {
        use sha2::{Digest, Sha256};
        // Hashed, because the server chooses the ID and it becomes a file name.
        let name: String = Sha256::digest(client_id.as_bytes())
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect();
        self.dir.join(name)
    }
}

#[async_trait]
impl TokenStore for FileStore {
    async fn load(&self, client_id: &str) -> Result<Option<TokenSet>, AuthError> {
        match std::fs::read(self.path(client_id)) {
            Ok(bytes) => decode(&unprotect(Zeroizing::new(bytes))?).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    async fn save(&self, client_id: &str, tokens: &TokenSet) -> Result<(), AuthError> {
        Ok(write_atomic(&self.path(client_id), &protect(encode(tokens)?)?)?)
    }

    async fn clear(&self, client_id: &str) -> Result<(), AuthError> {
        match std::fs::remove_file(self.path(client_id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    fn protection(&self) -> Protection {
        if cfg!(windows) { Protection::System } else { Protection::PlainFile }
    }
}

#[cfg(not(windows))]
fn protect(plain: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    Ok(plain)
}

#[cfg(not(windows))]
fn unprotect(stored: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    Ok(stored)
}

#[cfg(windows)]
use dpapi::{protect, unprotect};

#[cfg(windows)]
mod dpapi {
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::w,
    };
    use zeroize::{Zeroize, Zeroizing};

    use crate::AuthError;

    pub fn protect(plain: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>, AuthError> {
        run(&plain, |input, output| {
            // SAFETY: `input` points at live memory for the whole call and
            // `output` is a valid place for the result.
            unsafe {
                CryptProtectData(
                    input,
                    w!("Updraft sign-in"),
                    None,
                    None,
                    None,
                    CRYPTPROTECT_UI_FORBIDDEN,
                    output,
                )
            }
        })
    }

    pub fn unprotect(stored: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>, AuthError> {
        run(&stored, |input, output| {
            // SAFETY: as in `protect`.
            unsafe {
                CryptUnprotectData(input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, output)
            }
        })
    }

    fn run(
        bytes: &[u8],
        call: impl FnOnce(
            *const CRYPT_INTEGER_BLOB,
            *mut CRYPT_INTEGER_BLOB,
        ) -> windows::core::Result<()>,
    ) -> Result<Zeroizing<Vec<u8>>, AuthError> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(bytes.len())
                .map_err(|_| AuthError::Storage("credentials are too large".into()))?,
            pbData: bytes.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        call(&input, &mut output)
            .map_err(|e| AuthError::Storage(format!("Windows data protection failed: {e}")))?;
        // SAFETY: on success Windows returns `cbData` bytes at `pbData`, which
        // we own and must release with `LocalFree`.
        unsafe {
            let slice = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
            let copy = Zeroizing::new(slice.to_vec());
            slice.zeroize();
            LocalFree(Some(HLOCAL(output.pbData.cast())));
            Ok(copy)
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;

    use async_trait::async_trait;
    use secret_service::{EncryptionType, SecretService};
    use zeroize::Zeroizing;

    use super::{Protection, TokenSet, TokenStore, decode, encode};
    use crate::AuthError;

    pub struct SecretServiceStore {
        service: SecretService<'static>,
    }

    impl From<secret_service::Error> for AuthError {
        fn from(e: secret_service::Error) -> Self {
            AuthError::Storage(format!("Secret Service: {e}"))
        }
    }

    fn attributes(client_id: &str) -> HashMap<&str, &str> {
        HashMap::from([("application", "updraft"), ("kind", "tokens"), ("client", client_id)])
    }

    impl SecretServiceStore {
        pub async fn connect() -> Result<Self, AuthError> {
            let service = SecretService::connect(EncryptionType::Dh).await?;
            service.get_default_collection().await?;
            Ok(Self { service })
        }
    }

    #[async_trait]
    impl TokenStore for SecretServiceStore {
        async fn load(&self, client_id: &str) -> Result<Option<TokenSet>, AuthError> {
            let found = self.service.search_items(attributes(client_id)).await?;
            let Some(item) = found.unlocked.first().or(found.locked.first()) else {
                return Ok(None);
            };
            item.unlock().await?;
            decode(&Zeroizing::new(item.get_secret().await?)).map(Some)
        }

        async fn save(&self, client_id: &str, tokens: &TokenSet) -> Result<(), AuthError> {
            let collection = self.service.get_default_collection().await?;
            collection.unlock().await?;
            collection
                .create_item(
                    "Updraft sign-in",
                    attributes(client_id),
                    &encode(tokens)?,
                    true,
                    "application/json",
                )
                .await?;
            Ok(())
        }

        async fn clear(&self, client_id: &str) -> Result<(), AuthError> {
            let found = self.service.search_items(attributes(client_id)).await?;
            for item in found.unlocked.iter().chain(&found.locked) {
                item.unlock().await?;
                item.delete().await?;
            }
            Ok(())
        }

        fn protection(&self) -> Protection {
            Protection::System
        }
    }
}
