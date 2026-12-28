//! One interface over every place a model can run.

mod capabilities;
mod error;
mod events;
mod http;
mod openai;
mod replay;
mod spend;
mod sse;
mod types;
mod ws;

pub use capabilities::{Capabilities, Feature, KEY_FEATURES, PLAN_FEATURES};
pub use error::{ErrorKind, ProviderError};
pub use events::{Decoder, StreamEvent, Usage};
pub use openai::OpenAi;
pub use replay::Replay;
pub use spend::{Price, SpendMeter};
pub use sse::SseParser;
pub use types::{EventStream, ModelInfo, ModelProvider, TurnRequest};
