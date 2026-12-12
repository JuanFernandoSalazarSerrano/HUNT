//! One entry point for the screens: `api(method, "/api/...?...", body)` → the same JSON the Python server
//! returned for that path (routes from backend/app/main.py). There is no HTTP: the window calls this directly.

use crate::agents::{self, Launch};
use crate::paths::{p, rel_root, tdir};
use crate::programfile::{errors, render, Wizard};
use crate::util::{self, now};
use crate::{data, err, fail, hitl, jobs, sessions, Or500, R};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;

fn pct_decode(s: &str, plus: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' if plus => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query(qs: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for part in qs.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        m.insert(pct_decode(k, true), pct_decode(v, true)); // last value wins, like Starlette
    }
    m
}

fn body<T: DeserializeOwned>(b: &Value) -> R<T> {
    serde_json::from_value(b.clone()).map_err(|e| fail(422, format!("bad request body: {e}")))
}

fn int_q(q: &HashMap<String, String>, k: &str, d: i64) -> R<i64> {
    match q.get(k) {
        None => Ok(d),
        Some(v) => v.trim().parse().map_err(|_| fail(422, format!("query parameter {k} must be an integer"))),
    }
}

#[derive(Deserialize)]
struct StopBody {
    on: bool,
}
#[derive(Deserialize)]
struct TextBody {
    text: String,
}
#[derive(Deserialize)]
struct JournalBody {
    text: String,
    #[serde(default)]
    who: String,
}
#[derive(Deserialize)]
struct ItemsBody {
    items: Vec<String>,
}
#[derive(Deserialize)]
struct IntelBody {
    q: String,
}
#[derive(Deserialize)]
struct HelmBody {
    scope: String,
    #[serde(default)]
    target: Option<String>,
    text: String,
}
#[derive(Deserialize)]
struct ProxyBody {
    name: String,
    #[serde(default)]
    options: serde_json::Map<String, Value>,
}
#[derive(Deserialize)]
struct HuntBody {
    rows: Vec<Map<String, Value>>,
}
#[derive(Deserialize)]
struct MoveBody {
    rel: String,
    to: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    lesson: String,
}
#[derive(Deserialize)]
struct SketchBody {
    png: String,
}
fn d24() -> i64 {
    24
}
#[derive(Deserialize)]
struct DecideBody {
    name: String,
    decision: String,
    #[serde(default)]
    conditions: String,
    #[serde(default = "d24")]
    expires_h: i64,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    replace: bool,
}
#[derive(Deserialize)]
struct PipeBody {
    name: String,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    tunables: Map<String, Value>,
}
#[derive(Deserialize)]
struct AgentBody {
    #[serde(default)]
    agent: String,
    /// a finished agent run's job id: Continue it (resume its conversation) instead of a new launch
    #[serde(default)]
    resume: String,
    #[serde(default)]
    cls: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    asset: String,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    dry_run: bool,
}
fn get_m() -> String {
    "GET".into()
}
#[derive(Deserialize)]
struct ReqBody {
    url: String,
    #[serde(default = "get_m")]
    method: String,
    #[serde(default)]
    headers: Vec<String>,
    #[serde(default)]
    data: String,
    #[serde(default)]
    approval: String,
    #[serde(default)]
    save: bool,
}

async fn blocking<F: FnOnce() -> R<Value> + Send + 'static>(f: F) -> R<Value> {
    tokio::task::spawn_blocking(f).await.map_err(|e| fail(500, format!("internal error: {e}")))?
}

/// The screens' only door into the core. `path` may carry a query string (`/api/programs?q=acme`).
pub async fn api(method: &str, path: &str, b: Value) -> R<Value> {
    let m = method.to_ascii_uppercase();
    let (pth, qs) = path.split_once('?').unwrap_or((path, ""));
    let q = query(qs);
    // like uvicorn/Starlette: the path is percent-decoded first, then matched (so "%2F" can't sneak inside a segment)
    let decoded = pct_decode(pth, false);
    let segs: Vec<String> = decoded.trim_start_matches('/').trim_end_matches('/').split('/').map(String::from).collect();
    let s: Vec<&str> = segs.iter().map(String::as_str).collect();
    let opt = |k: &str| q.get(k).cloned();

    // async routes (they start or signal processes)
    match (m.as_str(), s.as_slice()) {
        ("POST", ["api", "stop"]) => {
            let b: StopBody = body(&b)?;
            let mut killed = 0;
            if b.on {
                fs::write(&p().stop, format!("STOP pressed in the HUNT terminal at {}\n", util::today("%Y-%m-%d %H:%M:%S"))).or500()?;
                killed = jobs::kill_all("STOP pressed");
            } else if p().stop.exists() {
                fs::remove_file(&p().stop).or500()?;
            }
            return Ok(json!({"stop": p().stop.exists(), "killed": killed}));
        }
        ("POST", ["api", "sessions", t, "run"]) => {
            let b: PipeBody = body(&b)?;
            return Ok(jobs::start_pipeline(t, &b.name, &b.flags, &b.tunables)?.public());
        }
        ("POST", ["api", "jobs", jid, "kill"]) => return jobs::kill(jid),
        ("GET", ["api", "jobs"]) => return Ok(jobs::listing(opt("target").as_deref())),
        ("POST", ["api", "sessions", t, "agents"]) => {
            let b: AgentBody = body(&b)?;
            let t = t.to_string();
            // prompt/argv need files + python (blocking); the job itself starts on this runtime
            let rt = tokio::runtime::Handle::current();
            return tokio::task::spawn_blocking(move || {
                let _g = rt.enter();
                if !b.resume.is_empty() {
                    return agents::resume(&t, &b.resume, b.confirm, b.dry_run);
                }
                agents::launch(&t, Launch { agent: &b.agent, cls: &b.cls, text: &b.text, file: &b.file, asset: &b.asset, confirm: b.confirm, dry_run: b.dry_run })
            })
            .await
            .map_err(|e| fail(500, format!("internal error: {e}")))?;
        }
        ("POST", ["api", "sessions", t, "req"]) => {
            let b: ReqBody = body(&b)?;
            return req_send(t, b).await;
        }
        _ => {}
    }

    // everything else reads / writes files: run it off the async threads
    let m2 = m.clone();
    let segs2 = segs.clone();
    blocking(move || {
        let s: Vec<&str> = segs2.iter().map(String::as_str).collect();
        let opt = |k: &str| q.get(k).cloned();
        match (m2.as_str(), s.as_slice()) {
            ("GET", ["api", "state"]) => {
                let pend = util::glob(&p().hitl, "pending/*.md").into_iter().filter(|f| f.is_file()).count();
                let running: Vec<Value> = jobs::listing(None).as_array().cloned().unwrap_or_default().into_iter()
                    .filter(|j| j["running"] == json!(true)).collect();
                let blocked: usize = sessions::all_target_dirs().iter().map(|d| util::count_lines(&d.join("logs/blocks.jsonl"))).sum();
                let helm = !crate::paths::read_text(&p().hitl.join("HELM.md"), 200_000).trim().is_empty();
                Ok(json!({"time": now(), "stop": p().stop.exists(), "pending": pend, "running": running, "blocks": blocked,
                          "root": p().root.to_string_lossy(), "helm": helm, "proxies_up": crate::proxies::up_count()}))
            }
            ("GET", ["api", "brief"]) => {
                let mut argv = vec![p().root.join("30-automation/scripts/abc.py").to_string_lossy().into_owned()];
                if let Some(t) = opt("target").filter(|t| !t.is_empty()) {
                    argv.push(t);
                }
                let (_, out, _) = util::run_cmd(&argv, &p().root, None, 30).or500()?;
                Ok(json!({"text": out}))
            }
            ("GET", ["api", "sessions"]) => sessions::list_sessions(),
            ("GET", ["api", "tape"]) => Ok(sessions::tape(40)),
            ("GET", ["api", "programs"]) => Ok(sessions::programs(&opt("q").unwrap_or_default())),
            ("POST", ["api", "sessions", "preview"]) => {
                let w: Wizard = body(&b)?;
                Ok(json!({"program": render(&w), "errors": errors(&w)}))
            }
            ("POST", ["api", "sessions"]) => sessions::create(&body::<Wizard>(&b)?),
            ("POST", ["api", "sessions", "freeroam"]) => {
                let fb = body::<Value>(&b)?;
                let name = fb.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let targets: Vec<String> = fb
                    .get("targets")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                sessions::create_freeroam(&name, &targets)
            }
            ("POST", ["api", "sessions", t, "adopt"]) => sessions::adopt(t),
            ("POST", ["api", "sessions", t, "open"]) => sessions::open_sitting(t),
            ("POST", ["api", "sessions", t, "close"]) => sessions::close_sitting(t),
            ("GET", ["api", "sessions", t, "verify"]) => sessions::verify(t, None),
            ("GET", ["api", "sessions", t, "summary"]) => text_of(&tdir(t)?.join("SUMMARY.md")),
            ("GET", ["api", "sessions", t, "hosts"]) => data::hosts(t),
            ("GET", ["api", "sessions", t, "list", kind]) => {
                let limit = int_q(&q, "limit", 5000)?.min(50000);
                data::text_list(t, kind, &opt("q").unwrap_or_default(), limit)
            }
            ("GET", ["api", "sessions", t, "scans"]) => data::scans(t),
            ("GET", ["api", "sessions", t, "logs", kind]) => data::logs(t, kind, int_q(&q, "n", 400)?.min(5000)),
            ("GET", ["api", "sessions", t, "file"]) => match opt("path") {
                Some(rel) => data::file(t, &rel),
                None => err(422, "query parameter path is required"),
            },
            ("GET", ["api", "helm"]) => crate::helm::get(opt("target").as_deref()),
            ("GET", ["api", "helm", "history"]) => crate::helm::history(&opt("scope").unwrap_or_default(), opt("target").as_deref(), &opt("name").unwrap_or_default()),
            ("PUT", ["api", "helm"]) => {
                let h: HelmBody = body(&b)?;
                crate::helm::put(&h.scope, h.target.as_deref(), &h.text)
            }
            ("GET", ["api", "pipelines"]) => Ok(crate::pipes::listing()),
            ("PUT", ["api", "pipelines"]) => crate::pipes::put(&body::<TextBody>(&b)?.text),
            ("PUT", ["api", "agents", "permissions"]) => agents::permissions_put(&body::<Value>(&b)?),
            ("POST", ["api", "agents", "asks", id]) => agents::answer(id, &body::<Value>(&b)?),
            ("POST", ["api", "intel"]) => crate::pipes::intel(&body::<IntelBody>(&b)?.q),
            ("GET", ["api", "sessions", t, "wordlists"]) => crate::pipes::wordlists(t),
            ("GET", ["api", "ask"]) => crate::ask::state(),
            ("GET", ["api", "ask", "info"]) => crate::ask::info(),
            ("GET", ["api", "ask", "find"]) => crate::ask::find(&opt("q").unwrap_or_default()),
            ("GET", ["api", "ask", "section"]) => crate::ask::show(&opt("id").unwrap_or_default()),
            ("POST", ["api", "ask"]) => crate::ask::start(&body::<IntelBody>(&b)?.q),
            ("POST", ["api", "ask", "stop"]) => crate::ask::stop(),
            ("POST", ["api", "ask", "new"]) => crate::ask::new(),
            ("GET", ["api", "sessions", t, "teacher"]) => crate::teach::state(t),
            ("GET", ["api", "sessions", t, "teacher", "info"]) => crate::teach::info(t),
            ("POST", ["api", "sessions", t, "teacher"]) => crate::teach::start(t, &body::<IntelBody>(&b)?.q),
            ("POST", ["api", "sessions", t, "teacher", "stop"]) => crate::teach::stop(t),
            ("POST", ["api", "sessions", t, "teacher", "new"]) => crate::teach::new(t),
            ("GET", ["api", "proxies"]) => Ok(crate::proxies::state()),
            ("POST", ["api", "proxies", "start"]) => {
                let x: ProxyBody = body(&b)?;
                crate::proxies::start(&x.name, &x.options)
            }
            ("POST", ["api", "proxies", "stop"]) => crate::proxies::stop(&body::<ProxyBody>(&b)?.name),
            ("GET", ["api", "sessions", t, "scope"]) => data::scope_get(t),
            ("PUT", ["api", "sessions", t, "scope", which]) => data::scope_put(t, which, &body::<TextBody>(&b)?.text),
            ("POST", ["api", "sessions", t, "scope", "test"]) => data::scope_test(t, &body::<ItemsBody>(&b)?.items),
            ("GET", ["api", "sessions", t, "program"]) => data::program_get(t),
            ("PUT", ["api", "sessions", t, "program"]) => data::program_put(t, &b),
            ("GET", ["api", "sessions", t, "hunt"]) => data::hunt_get(t),
            ("PUT", ["api", "sessions", t, "hunt"]) => {
                let rows: Vec<Value> = body::<HuntBody>(&b)?.rows.into_iter().map(Value::Object).collect();
                data::hunt_put(t, &rows)
            }
            ("GET", ["api", "sessions", t, "findings"]) => data::findings(t),
            ("POST", ["api", "sessions", t, "findings", "move"]) => {
                let b: MoveBody = body(&b)?;
                data::finding_move(t, &b.rel, &b.to, &b.reason, &b.lesson)
            }
            ("GET", ["api", "sessions", t, "journal"]) => text_of(&tdir(t)?.join("notes/journal.md")),
            ("POST", ["api", "sessions", t, "journal"]) => {
                // "teacher": an answer the human saved from AGNT's teacher (the heading says so); anything else is theirs
                let jb = body::<JournalBody>(&b)?;
                sessions::journal_add(t, &jb.text, if jb.who == "teacher" { "teacher answer, saved by you" } else { "human" })?;
                Ok(json!({"ok": true}))
            }
            ("POST", ["api", "sessions", t, "sketch"]) => sketch_save(t, &body::<SketchBody>(&b)?.png),
            // desktop only (the browser downloads the file itself): PAINT with no session open
            ("POST", ["api", "downloads", "sketch"]) => sketch_download(&body::<SketchBody>(&b)?.png),
            ("GET", ["api", "hitl"]) => Ok(hitl::list_all(opt("target").as_deref())),
            ("GET", ["api", "hitl", bx, name]) => hitl::get(bx, name),
            ("POST", ["api", "hitl", "decide"]) => {
                let b: DecideBody = body(&b)?;
                hitl::decide(&b.name, &b.decision, &b.conditions, b.expires_h, &b.reason, b.replace)
            }
            ("GET", ["api", "sessions", t, "agents"]) => agents::options(t),
            ("GET", ["api", "agents", "permissions"]) => agents::permissions(),
            ("GET", ["api", "agents", "asks"]) => agents::asks(),
            // Starlette: an unmatched GET falls through to the page route (404); any other method is a 405
            ("GET", _) => err(404, "Not Found"),
            _ => err(405, "Method Not Allowed"),
        }
    })
    .await
}

/// SUMMARY.md / the journal. Capped at 2 MB (newest journal entries are at the top, so they're what's kept):
/// a journal written by daily cron runs for a year would otherwise be resent whole on every refresh.
fn text_of(f: &std::path::Path) -> R<Value> {
    Ok(json!({"text": crate::paths::read_text(f, 2_000_000)}))
}

fn png_bytes(png: &str) -> R<Vec<u8>> {
    use base64::Engine;
    let (head, payload) = png.split_once(',').unwrap_or((png, ""));
    if head != "data:image/png;base64" || payload.len() > 12_000_000 {
        return err(400, "expected a PNG data URL under 9 MB");
    }
    let raw = base64::engine::general_purpose::STANDARD.decode(payload).map_err(|_| fail(400, "bad base64"))?;
    if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return err(400, "not a PNG");
    }
    Ok(raw)
}

/// PAINT without a session (desktop window): ~/Downloads/sketch_<YYYYMMDD-HHMMSS>.png, never overwriting.
fn sketch_download(png: &str) -> R<Value> {
    let raw = png_bytes(png)?;
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).ok_or_else(|| fail(500, "HOME is not set"))?;
    let d = home.join("Downloads");
    fs::create_dir_all(&d).or500()?;
    let stamp = util::today("%Y%m%d-%H%M%S");
    let mut f = d.join(format!("sketch_{stamp}.png"));
    let mut n = 1;
    while f.exists() {
        n += 1;
        f = d.join(format!("sketch_{stamp}_{n}.png"));
    }
    fs::write(&f, raw).or500()?;
    Ok(json!({"path": f.to_string_lossy()}))
}

/// PAINT: store a sketch as notes/sketches/sketch_<YYYYMMDD-HHMMSS>.png inside the session.
fn sketch_save(t: &str, png: &str) -> R<Value> {
    let raw = png_bytes(png)?;
    let d = tdir(t)?.join("notes/sketches");
    fs::create_dir_all(&d).or500()?;
    let f = d.join(format!("sketch_{}.png", util::today("%Y%m%d-%H%M%S")));
    fs::write(&f, raw).or500()?;
    sessions::event(t, &format!("saved sketch {}", util::file_name(&f)));
    Ok(json!({"path": rel_root(&f)}))
}

const SAFE_METHODS: &[&str] = &["GET", "HEAD", "OPTIONS"];

async fn req_send(t: &str, b: ReqBody) -> R<Value> {
    tdir(t)?;
    if p().stop.exists() {
        return err(423, "STOP is active");
    }
    let m = b.method.to_uppercase();
    if m.is_empty() || !m.chars().all(char::is_alphabetic) || m.chars().count() > 10 {
        return err(400, "bad method");
    }
    let lu = b.url.to_lowercase();
    if !(lu.starts_with("http://") || lu.starts_with("https://")) {
        // also stops a "-…" value being read as a req option
        return err(400, "the URL must start with http:// or https://");
    }
    let mut argv: Vec<String> = vec![p().root.join("10-tools/bin/req").to_string_lossy().into_owned(), t.into(), b.url.clone(),
                                     "-X".into(), m.clone(), "-i".into(), "--agent".into(), "human:terminal".into()];
    for h in &b.headers {
        if !h.trim().is_empty() {
            argv.push("-H".into());
            argv.push(h.trim().into());
        }
    }
    if !SAFE_METHODS.contains(&m.as_str()) || !b.data.is_empty() {
        if b.approval.is_empty() {
            return err(422, format!("{m} with a body is T2: pick an approval from 00-hitl/approved/ or HELM"));
        }
        if b.approval == "HELM" {
            // req checks that a HELM approval line names the host (and every redirect hop) and applies its rate
            argv.extend(["--tier".into(), "T2".into(), "--approval".into(), "HELM".into()]);
            if !b.data.is_empty() {
                argv.extend(["-d".into(), b.data.clone()]);
            }
        } else {
            let ap_name = std::path::Path::new(&b.approval).file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let ap = p().hitl.join("approved").join(&ap_name);
            if ap_name.is_empty() || !ap.is_file() {
                return err(400, "approval file not found in 00-hitl/approved/");
            }
            let info = hitl::item("approved", &ap);
            let target = info.get("target").and_then(Value::as_str).unwrap_or("?");
            if target != t {
                return err(403, format!("that approval is for {target}, not {t}"));
            }
            if info.get("expired") == Some(&json!(true)) {
                return err(403, format!("that approval expired ({}h): ask again", util::py_str(&info["expires_h"])));
            }
            argv.extend(["--tier".into(), "T2".into(), "--approval".into(), rel_root(&ap)]);
            if !b.data.is_empty() {
                argv.extend(["-d".into(), b.data.clone()]);
            }
        }
    }
    if b.save {
        argv.push("--save".into());
    }
    let mut cmd = tokio::process::Command::new(&argv[0]);
    cmd.args(&argv[1..]).current_dir(&p().root).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    let child = cmd.spawn().or500()?;
    let out = match tokio::time::timeout(std::time::Duration::from_secs(120), child.wait_with_output()).await {
        Ok(r) => r.or500()?,
        Err(_) => return err(504, "req timed out"), // dropping the child kills it (kill_on_drop)
    };
    let rc = out.status.code().map(|c| c as i64).unwrap_or(-1);
    let meaning = match rc {
        0 => "response",
        1 => "OUT OF SCOPE: nothing sent",
        2 => "error",
        3 => "STOP active",
        4 => "BLOCKED by anti-bot",
        5 => "network error",
        _ => "?",
    };
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let n = out.stdout.len().min(400_000);
    Ok(json!({"rc": rc, "meaning": meaning, "stderr": util::last_chars(&stderr, 4000),
              "body": String::from_utf8_lossy(&out.stdout[..n]), "truncated": out.stdout.len() > 400_000}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding() {
        assert_eq!(pct_decode("a%20b+c", true), "a b c");
        assert_eq!(pct_decode("a+b", false), "a+b");
        assert_eq!(pct_decode("100%", true), "100%");
        assert_eq!(pct_decode("%zz", true), "%zz");
        assert_eq!(query("q=acme&limit=5&q=x").get("q").map(String::as_str), Some("x"));
    }
}
