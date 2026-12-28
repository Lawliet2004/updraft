//! Speech on this computer: understanding it, and reading replies out. No sound
//! and no text leave it here, and no sound is ever written to disk.

pub mod correct;
pub mod engine;
pub mod listen;
pub mod mic;
pub mod models;
#[cfg(target_os = "linux")]
mod pipewire;
pub mod speak;
pub mod voice;

/// Samples per second that every model here expects.
pub const RATE: u32 = 16_000;
/// Samples in one frame: 32 ms, the size that the speech detector expects.
pub const FRAME: usize = 512;

#[derive(Debug, Clone, thiserror::Error)]
pub enum VoiceError {
    #[error("Speech model: {0}")]
    Model(String),
    #[error("Microphone: {0}")]
    Microphone(String),
    #[error("Loudspeaker: {0}")]
    Speaker(String),
    #[error("Download: {0}")]
    Download(String),
}
