//! Integration tests: the real router served on an ephemeral port, talking to a fake Hub.

mod api_app;
mod auth;
mod common;
mod events;
mod hub;
mod jobs;
mod settings;
// The fake Hub and CDN of the engine tests, shared.
#[allow(dead_code)]
#[path = "../engine/support.rs"]
mod support;
mod web;
