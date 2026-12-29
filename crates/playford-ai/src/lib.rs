//! AI provider adapters and feature pipelines (milestone 2). See [the design](https://github.com/TekGadgt/playford/blob/main/docs/DESIGN.md), §7.
//!
//! - [`provider`]: the provider-neutral request and response, and the [`Provider`] trait.
//! - [`anthropic`], [`openai`]: adapters. [`mock`]: scripted, recording and replaying
//!   providers, so nothing in the tests talks to a real API.
//! - [`config`]: which provider to build; [`keys`]: where keys come from;
//!   [`settings`]: environment variables and the settings file.
//! - [`pipeline`]: budgeted, logged calls with validate-and-repair; [`log`]: the log.
//! - [`run`]: one feature's run, as the command line, the MCP server and the app
//!   make it: budgeted, watched, cancellable, and its change kept to its bars.
//! - [`feature`]: the feature registry, its shared context and `ask`; [`harmony`]:
//!   harmonic analysis; [`harmonize`], [`suggest`] and [`compose`]: generation.

pub mod anthropic;
pub mod compose;
pub mod config;
pub mod feature;
pub mod harmonize;
pub mod harmony;
pub mod keys;
pub mod log;
pub mod mock;
pub mod openai;
mod part_scope;
pub mod pipeline;
pub mod provider;
pub mod run;
pub mod settings;
pub mod suggest;
mod written;

pub use config::{Kind, ProviderConfig};
pub use feature::{Context, Feature, FeatureInfo, Outcome};
pub use log::Log;
pub use pipeline::{Cancel, Event, Session};
pub use provider::{
    AiError, Delta, Effort, Message, OnDelta, Part, Provider, Request, Response, Role, Stop,
    ToolSpec, Usage,
};
pub use run::{DEFAULT_BUDGET, Ran, RunOptions, Watcher, run};

/// The README's examples, compiled and run as doctests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
