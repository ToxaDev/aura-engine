//! A bridge to the library's rules (`rules/30-library.js`, run by
//! aura-rules): a rule's answer, or None when the engine failed (told in the
//! log once per rule; the caller falls back to a safe default).

use std::collections::HashSet;
use std::sync::Mutex;

use serde_json::Value;

static TOLD: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub(crate) fn call(name: &str, arg: &Value) -> Option<Value> {
    match aura_rules::call(name, arg) {
        Ok(v) => Some(v),
        Err(e) => {
            let mut told = TOLD.lock().unwrap_or_else(|p| p.into_inner());
            if told.get_or_insert_with(HashSet::new).insert(name.to_string()) {
                crate::aelog!("[LIBRARY] rule {name}: {e}");
            }
            None
        }
    }
}
