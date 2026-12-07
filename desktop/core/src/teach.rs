//! AGNT's teacher: a read-only Claude agent the human talks to about one session (what the other agents did and found,
//! where the evidence is, how to check it). All the logic lives in `80-terminal/teach.py`, shared with `hunt --old` and
//! the terminal; this checks the session name and passes the script's JSON through.

use crate::data::term_py;
use crate::paths::{p, tdir};
use crate::util::py_str;
use crate::{err, R};
use serde_json::Value;

fn run(cmd: &str, t: &str, stdin: Option<&str>) -> R<Value> {
    tdir(t)?; // a session that exists, under a safe name, before the name reaches the script
    let hunts = p().hunts.to_string_lossy().into_owned();
    let v = term_py("teach.py", &[cmd, t, "--hunts", &hunts], stdin)?;
    // {ok:false,error} (busy, no claude, empty question) becomes a 409 the screen shows as-is
    if v.get("ok") == Some(&Value::Bool(false)) {
        return err(409, py_str(v.get("error").unwrap_or(&Value::Null)));
    }
    Ok(v)
}

pub fn state(t: &str) -> R<Value> {
    run("state", t, None)
}

pub fn info(t: &str) -> R<Value> {
    run("info", t, None)
}

pub fn start(t: &str, q: &str) -> R<Value> {
    run("start", t, Some(q))
}

pub fn stop(t: &str) -> R<Value> {
    run("stop", t, None)
}

pub fn new(t: &str) -> R<Value> {
    run("new", t, None)
}
