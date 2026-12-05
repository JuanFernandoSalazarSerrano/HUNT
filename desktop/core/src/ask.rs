//! ASK: search the manual (free) and ask Claude about HUNT or anything. All the logic lives in `80-terminal/ask.py`,
//! shared with `hunt --old` and the terminal; this only runs it and passes its JSON through.

use crate::paths::p;
use crate::util::{self, py_str};
use crate::{err, Or500, R};
use serde_json::Value;

fn run(args: &[&str], stdin: Option<&str>, timeout_s: u64) -> R<Value> {
    let script = p().term.join("ask.py");
    let mut argv = vec!["/usr/bin/python3".to_string(), script.to_string_lossy().into_owned()];
    argv.extend(args.iter().map(|a| a.to_string()));
    let (rc, out, er) = util::run_cmd(&argv, &p().term, stdin, timeout_s).or500()?;
    match serde_json::from_str::<Value>(out.trim()) {
        Ok(v) => Ok(v),
        Err(_) => {
            let tail: Vec<&str> = er.lines().rev().take(3).collect();
            let why = tail.into_iter().rev().collect::<Vec<_>>().join(" ");
            err(500, format!("ask.py failed (exit {}): {}", rc.map(|c| c.to_string()).unwrap_or_else(|| "timeout".into()), why))
        }
    }
}

/// `{ok:false,error}` from ask.py (busy, no claude, empty question) becomes a 409 the screen shows as-is.
fn ok_or_409(v: Value) -> R<Value> {
    if v.get("ok") == Some(&Value::Bool(false)) {
        return err(409, py_str(v.get("error").unwrap_or(&Value::Null)));
    }
    Ok(v)
}

pub fn info() -> R<Value> {
    let v = run(&["info"], None, 30)?;
    if v.get("manual").is_none() {
        return err(500, py_str(v.get("error").unwrap_or(&Value::Null)));   // the manual file is missing
    }
    Ok(v)
}

pub fn state() -> R<Value> {
    run(&["state"], None, 15)
}

pub fn find(q: &str) -> R<Value> {
    let q = q.trim();
    if q.chars().count() > 300 {
        return err(400, "search with fewer words (300 characters at most)");
    }
    if q.is_empty() {
        return Ok(serde_json::json!({"query": "", "hits": []}));
    }
    run(&["find", "--json", q], None, 30)
}

pub fn show(id: &str) -> R<Value> {
    if id.is_empty() || id.len() > 60 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return err(400, "bad section id");
    }
    let v = run(&["show", "--json", id], None, 30)?;
    if v.get("id").is_none() {
        return err(404, py_str(v.get("error").unwrap_or(&Value::Null)));
    }
    Ok(v)
}

pub fn start(q: &str) -> R<Value> {
    ok_or_409(run(&["start"], Some(q), 20)?)
}

pub fn stop() -> R<Value> {
    run(&["stop"], None, 15)
}

pub fn new() -> R<Value> {
    ok_or_409(run(&["new"], None, 15)?)
}
