//! What is remembered between sign-ins: the host ID, and which client ID was
//! issued to which account. Nothing in this file is secret.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::AuthError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub client_id: String,
    pub sub: String,
    pub email: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Registry {
    /// Random, made once per installation. Not derived from the user or the PC.
    pub host_id: String,
    pub accounts: Vec<Account>,
    /// `sub` of the selected account. Kept after sign-out.
    pub active: Option<String>,
}

impl Registry {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join("accounts.json")
    }

    /// Creates and saves the host ID the first time, before any sign-in.
    pub fn load_or_create(dir: &Path) -> Result<Self, AuthError> {
        let path = Self::path(dir);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| AuthError::Storage(format!("accounts.json is damaged: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let new = Self {
                    host_id: format!("urn:uuid:{}", uuid::Uuid::new_v4()),
                    accounts: Vec::new(),
                    active: None,
                };
                new.save(dir)?;
                Ok(new)
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), AuthError> {
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| AuthError::Storage(e.to_string()))?;
        Ok(updraft_core::config::write_atomic(&Self::path(dir), &json)?)
    }

    pub fn active(&self) -> Option<&Account> {
        let sub = self.active.as_deref()?;
        self.accounts.iter().find(|a| a.sub == sub)
    }

    /// Adds or updates the account and selects it.
    pub fn select(&mut self, account: Account) {
        self.active = Some(account.sub.clone());
        match self.accounts.iter_mut().find(|a| a.sub == account.sub) {
            Some(existing) => *existing = account,
            None => self.accounts.push(account),
        }
    }
}
