//! AI copilot (M4; doc 03). AI proposes and interprets; deterministic tools
//! execute; validators check; the researcher approves.

mod cloud;
pub mod kms;
pub mod copilot;
pub mod policy;
pub mod provider;
pub mod verify;

pub use copilot::{Copilot, CopilotLimits};
pub use provider::{AiSettings, LlmProvider, Scripted, valid_provider_name};
