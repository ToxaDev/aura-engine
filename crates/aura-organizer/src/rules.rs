//! The bridge to the Organizer's rules (the interface's `rules/20-organizer.js`,
//! run by `aura-rules`): a call with JSON, its answer read back.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::de::DeserializeOwned;
use serde_json::Value;

static TOLD: AtomicBool = AtomicBool::new(false);

/// Runs the rule `name` with `arg` and reads its answer as `T`; None when the
/// engine or the rule failed (told once in the log): the caller then does
/// the safe thing (nothing moved, nothing taken out).
pub fn call<T: DeserializeOwned>(name: &str, arg: Value) -> Option<T> {
    match aura_rules::call(name, &arg).and_then(|v| serde_json::from_value(v).map_err(|e| format!("rule {name}: {e}"))) {
        Ok(v) => Some(v),
        Err(e) => {
            if !TOLD.swap(true, Ordering::Relaxed) {
                eprintln!("[organizer] the rules failed: {e}");
            }
            None
        }
    }
}
