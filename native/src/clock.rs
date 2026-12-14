//! The monotonic clock the pages time themselves with: `std`'s in the app.
//! The web demo (`native/web-demo`) compiles the same pages for a browser,
//! where `std::time::Instant::now` panics; there it is the browser's
//! clock, through the demo's `web-time` crate.
#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;
#[cfg(target_arch = "wasm32")]
pub use web_time::Instant;
