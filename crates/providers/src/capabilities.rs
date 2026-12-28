use std::{
    collections::BTreeMap,
    sync::{PoisonError, RwLock},
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Images,
    OriginalDetail,
    WebSocket,
    Steering,
    FastTier,
    EncryptedReasoning,
}

/// Files in the data folder where the probe and the app keep what they learned.
pub const PLAN_FEATURES: &str = "features-plan.json";
pub const KEY_FEATURES: &str = "features-key.json";

/// What this account can really do. A feature that is not listed was never
/// tested, which is different from "no".
#[derive(Debug, Default)]
pub struct Capabilities {
    known: RwLock<BTreeMap<Feature, bool>>,
}

impl Capabilities {
    pub fn new(known: BTreeMap<Feature, bool>) -> Self {
        Self { known: RwLock::new(known) }
    }

    pub fn get(&self, feature: Feature) -> Option<bool> {
        self.known.read().unwrap_or_else(PoisonError::into_inner).get(&feature).copied()
    }

    /// True only after a test passed.
    pub fn has(&self, feature: Feature) -> bool {
        self.get(feature) == Some(true)
    }

    pub fn record(&self, feature: Feature, works: bool) {
        self.known.write().unwrap_or_else(PoisonError::into_inner).insert(feature, works);
    }

    pub fn snapshot(&self) -> BTreeMap<Feature, bool> {
        self.known.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}
