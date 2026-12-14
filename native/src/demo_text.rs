//! Test wording the web demo leaves out of its build.
//!
//! The pages' fixture engines carry the proofs' and goldens' wording (test
//! labels, invented summaries, placeholder paths and addresses). The web
//! demo (`native/web-demo`, `docs/WEB-DEMO.md`) runs on the same engines
//! and is served to the public, so its build gets the second text instead,
//! and the first is not in the wasm at all. The app, its tests and its
//! pictures get the first text, exactly as before.
#![forbid(unsafe_code)]

/// `not_in_demo!(native, demo)`: `native` in the app, `demo` in the web
/// demo's build.
macro_rules! not_in_demo {
    ($native:expr, $demo:expr $(,)?) => {{
        #[cfg(not(target_arch = "wasm32"))]
        let text = $native;
        #[cfg(target_arch = "wasm32")]
        let text = $demo;
        text
    }};
}

pub(crate) use not_in_demo;
