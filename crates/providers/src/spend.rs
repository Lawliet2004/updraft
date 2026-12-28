//! An estimate of what the API key has cost today, with a hard cap.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use updraft_core::config::write_atomic;

use crate::{ErrorKind, ProviderError, Usage};

/// US dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub input: f64,
    pub cached: f64,
    pub output: f64,
}

impl Price {
    /// Only models whose official price was read. For any other model the user
    /// must enter a price before a cap can work.
    pub fn known(model: &str) -> Option<Self> {
        (model == "gpt-6-luna").then_some(Self { input: 0.10, cached: 0.01, output: 0.50 })
    }

    pub fn cost(&self, u: &Usage) -> f64 {
        let fresh = u.input.saturating_sub(u.cached) as f64;
        (fresh * self.input + u.cached as f64 * self.cached + u.output as f64 * self.output) / 1e6
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Day {
    /// Whole days since 1970, in UTC.
    day: u64,
    usd: f64,
}

pub struct SpendMeter {
    path: PathBuf,
    cap: Option<f64>,
    price: Option<Price>,
    today: Mutex<Day>,
}

impl SpendMeter {
    pub fn open(path: &Path, cap: Option<f64>, price: Option<Price>) -> Self {
        let saved = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { path: path.to_owned(), cap, price, today: Mutex::new(saved) }
    }

    pub fn spent_today(&self) -> f64 {
        let day = self.today.lock().unwrap_or_else(PoisonError::into_inner);
        if day.day == today() { day.usd } else { 0.0 }
    }

    /// Called before every request.
    pub fn check(&self, model: &str) -> Result<(), ProviderError> {
        let Some(cap) = self.cap else { return Ok(()) };
        if self.price.or_else(|| Price::known(model)).is_none() {
            return Err(ProviderError::new(
                ErrorKind::SpendCap,
                format!(
                    "A daily cap is set, but the price of {model} is not known. Enter it in settings."
                ),
            ));
        }
        if self.spent_today() >= cap {
            return Err(ProviderError::new(
                ErrorKind::SpendCap,
                format!("Today's estimate has reached your cap of ${cap:.2}."),
            ));
        }
        Ok(())
    }

    pub fn add(&self, model: &str, usage: &Usage) {
        let Some(price) = self.price.or_else(|| Price::known(model)) else { return };
        let mut day = self.today.lock().unwrap_or_else(PoisonError::into_inner);
        if day.day != today() {
            *day = Day { day: today(), usd: 0.0 };
        }
        day.usd += price.cost(usage);
        let saved = serde_json::to_vec(&*day)
            .map_err(std::io::Error::from)
            .and_then(|json| write_atomic(&self.path, &json));
        if let Err(e) = saved {
            tracing::warn!("could not save today's spend estimate: {e}");
        }
    }
}

fn today() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400)
}
