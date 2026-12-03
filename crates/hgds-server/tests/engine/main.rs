//! Tests of the download engine against a fake Hub and a separate fake CDN.

mod control;
mod datasets;
mod live;
mod slow_db;
mod storage;
// Shared with the other tests.
#[allow(dead_code)]
mod support;
mod transfer;
