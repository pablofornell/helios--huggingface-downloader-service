//! Integration tests: the real router served on an ephemeral port, talking to a fake Hub.

mod access;
mod api_app;
mod auth;
mod common;
mod datasets;
mod events;
mod files;
mod hub;
mod jobs;
mod moves;
mod preview;
mod settings;
// The fake Hub and CDN of the engine tests, shared.
#[allow(dead_code)]
#[path = "../engine/support.rs"]
mod support;
mod token;
mod web;
