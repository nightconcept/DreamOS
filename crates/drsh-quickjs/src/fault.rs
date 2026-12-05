//! A fault for the e2e test of the engine's panic guard: no app can make
//! the engine panic, so the test asks for one.
//!
//! Only debug builds have it. In a release build [`hit`] is empty, and
//! `DREAM_FAULT` is never read.
//!
//! `DREAM_FAULT=app-panic:<text>` panics on the app's thread when it loads
//! a `main.ts` that holds `<text>`. (The `dream` crate reads the same
//! variable for its own points, and ignores this one.)

#[cfg(debug_assertions)]
pub fn hit(source: &str) {
    use std::sync::OnceLock;
    static TEXT: OnceLock<Option<String>> = OnceLock::new();
    let text = TEXT.get_or_init(|| {
        let value = std::env::var("DREAM_FAULT").ok()?;
        let text = value.strip_prefix("app-panic:")?;
        (!text.is_empty()).then(|| text.to_owned())
    });
    if let Some(text) = text
        && source.contains(text.as_str())
    {
        panic!("DREAM_FAULT app-panic");
    }
}

#[cfg(not(debug_assertions))]
pub fn hit(_source: &str) {}
