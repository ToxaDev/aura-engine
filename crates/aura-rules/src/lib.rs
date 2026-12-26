//! The app's rules in JavaScript (Anton 25.12): what Rust does fast and
//! safely (sound, files, the network, the library's scan) stays in Rust; what
//! it decides by (which copy of a song to download, whether a finished file
//! is the song, which copy in the library is the main one, how a file is
//! named) is JavaScript, run here by an embedded engine (QuickJS). The rules
//! are the interface's `rules/*.js`: an interface update changes them, in the
//! app and in the streamer alike, with no new build.
//!
//! Each file adds its functions to `globalThis.rules`; [`Rules::call`] runs
//! one with a JSON value and returns its JSON answer. The files run in their
//! names' order, so `00-common.js` comes first.
//!
//! The engine runs on a thread of its own (a QuickJS runtime is not shared
//! between threads); calls wait for it, one after another.

use std::sync::mpsc;
use std::sync::{Arc, RwLock};

use serde_json::Value;

mod builtin {
    include!(concat!(env!("OUT_DIR"), "/builtin.rs"));
}

/// The rules built into this program.
pub fn builtin() -> Vec<(String, String)> {
    builtin::BUILTIN.iter().map(|(n, c)| (n.to_string(), c.to_string())).collect()
}

/// The rules in a folder (an interface folder's `rules`), or None when it
/// holds none.
pub fn from_dir(dir: &std::path::Path) -> Option<Vec<(String, String)>> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "js"))
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), std::fs::read_to_string(&p).ok()?)))
        .collect();
    v.sort();
    (!v.is_empty()).then_some(v)
}

struct Job {
    name: String,
    arg: String,
    reply: mpsc::Sender<Result<String, String>>,
}

/// A running engine with its rules.
pub struct Rules {
    tx: std::sync::Mutex<mpsc::Sender<Job>>,
    /// Where the rules came from (for the log).
    pub source: String,
}

const PRELUDE: &str = r#"
globalThis.rules = globalThis.rules || {};
globalThis.__call = (n, a) => {
    const f = globalThis.rules[n];
    if (typeof f !== 'function') throw new Error('no rule ' + n);
    const r = f(JSON.parse(a));
    return JSON.stringify(r === undefined ? null : r);
};
"#;

impl Rules {
    /// Starts an engine with `files` (name, code), run in their order. A file
    /// that fails to run is left out and told in the result's errors.
    pub fn start(files: Vec<(String, String)>, source: &str) -> (Rules, Vec<String>) {
        let (tx, rx) = mpsc::channel::<Job>();
        let (etx, erx) = mpsc::channel::<Vec<String>>();
        std::thread::Builder::new()
            .name("aura-rules".into())
            .spawn(move || {
                let rt = match rquickjs::Runtime::new() {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = etx.send(vec![format!("engine: {e}")]);
                        return;
                    }
                };
                rt.set_memory_limit(256 << 20);
                let ctx = match rquickjs::Context::full(&rt) {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = etx.send(vec![format!("engine: {e}")]);
                        return;
                    }
                };
                let mut errors = Vec::new();
                ctx.with(|ctx| {
                    let _ = ctx.eval::<(), _>(PRELUDE);
                    for (name, code) in &files {
                        if let Err(e) = ctx.eval::<(), _>(code.as_str()) {
                            errors.push(format!("{name}: {}", caught(&ctx, e)));
                        }
                    }
                });
                let _ = etx.send(errors);
                for job in rx {
                    let r = ctx.with(|ctx| -> Result<String, String> {
                        let f: rquickjs::Function = ctx.globals().get("__call").map_err(|e| caught(&ctx, e))?;
                        f.call::<_, String>((job.name.as_str(), job.arg.as_str())).map_err(|e| caught(&ctx, e))
                    });
                    let _ = job.reply.send(r);
                }
            })
            .expect("the rules' thread");
        let errors = erx.recv().unwrap_or_else(|_| vec!["engine: did not start".into()]);
        (Rules { tx: std::sync::Mutex::new(tx), source: source.to_string() }, errors)
    }

    /// Runs the rule `name` with `arg`; its answer, or why it failed.
    pub fn call(&self, name: &str, arg: &Value) -> Result<Value, String> {
        let (reply, rx) = mpsc::channel();
        let job = Job { name: name.to_string(), arg: arg.to_string(), reply };
        self.tx.lock().unwrap_or_else(|p| p.into_inner()).send(job).map_err(|_| "the rules' engine stopped".to_string())?;
        let s = rx.recv().map_err(|_| "the rules' engine stopped".to_string())??;
        serde_json::from_str(&s).map_err(|e| format!("rule {name}: {e}"))
    }
}

fn caught(ctx: &rquickjs::Ctx<'_>, e: rquickjs::Error) -> String {
    if let rquickjs::Error::Exception = e {
        let v = ctx.catch();
        if let Some(ex) = v.as_exception() {
            return format!("{}{}", ex.message().unwrap_or_default(), ex.stack().map(|s| format!("\n{s}")).unwrap_or_default());
        }
        return format!("{v:?}");
    }
    e.to_string()
}

static GLOBAL: RwLock<Option<Arc<Rules>>> = RwLock::new(None);

/// The program's rules: set at start ([`init`]) and again when an interface
/// update brings new ones; until then the built-in ones.
pub fn rules() -> Arc<Rules> {
    if let Some(r) = GLOBAL.read().unwrap_or_else(|p| p.into_inner()).as_ref() {
        return r.clone();
    }
    let mut g = GLOBAL.write().unwrap_or_else(|p| p.into_inner());
    g.get_or_insert_with(|| Arc::new(Rules::start(builtin(), "built in").0)).clone()
}

/// Sets the program's rules (an interface folder's or pack's, else the
/// built-in ones), in place of the ones before; the errors of files that did
/// not run. Rules whose every file fails are not taken: the ones before stay.
pub fn init(files: Option<Vec<(String, String)>>, source: &str) -> Vec<String> {
    let (files, source) = match files {
        Some(f) => (f, source),
        None => (builtin(), "built in"),
    };
    let n = files.len();
    let (r, errors) = Rules::start(files, source);
    if n > 0 && errors.len() >= n {
        return errors;
    }
    *GLOBAL.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(r));
    errors
}

/// Where the program's rules came from.
pub fn source() -> String {
    rules().source.clone()
}

/// Runs a rule of the program's rules.
pub fn call(name: &str, arg: &Value) -> Result<Value, String> {
    rules().call(name, arg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_rule_runs_with_json_and_answers_json() {
        let (r, errors) = Rules::start(vec![("a.js".into(), "rules.add = ({ a, b }) => ({ sum: a + b });".into())], "test");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(r.call("add", &json!({ "a": 2, "b": 3 })).unwrap(), json!({ "sum": 5 }));
    }

    #[test]
    fn a_missing_rule_or_a_throw_is_an_error() {
        let (r, _) = Rules::start(vec![("a.js".into(), "rules.bad = () => { throw new Error('nope'); };".into())], "test");
        assert!(r.call("none", &json!({})).unwrap_err().contains("no rule"));
        assert!(r.call("bad", &json!({})).unwrap_err().contains("nope"));
    }

    #[test]
    fn a_file_that_fails_is_told_and_the_rest_run() {
        let (r, errors) = Rules::start(vec![("a.js".into(), "this is not js".into()), ("b.js".into(), "rules.one = () => 1;".into())], "test");
        assert_eq!(errors.len(), 1);
        assert_eq!(r.call("one", &json!(null)).unwrap(), json!(1));
    }

    #[test]
    fn new_rules_take_the_place_of_the_old_unless_none_runs() {
        init(Some(vec![("a.js".into(), "rules.v = () => 1;".into())]), "one");
        assert_eq!(call("v", &json!(null)).unwrap(), json!(1));
        init(Some(vec![("a.js".into(), "rules.v = () => 2;".into())]), "two");
        assert_eq!(call("v", &json!(null)).unwrap(), json!(2));
        assert_eq!(init(Some(vec![("a.js".into(), "not js".into())]), "bad").len(), 1);
        assert_eq!(source(), "two");
    }

    #[test]
    fn the_built_in_rules_run() {
        let (_, errors) = Rules::start(builtin(), "built in");
        assert!(errors.is_empty(), "{errors:?}");
    }
}
