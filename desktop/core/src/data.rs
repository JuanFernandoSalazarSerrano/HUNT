//! Read-only views of a session's files (recon, scans, logs, hunt list, findings) + the few human edits
//! (port of backend/app/data.py).

use crate::paths::{inside, json_lines, p, read_text, rel_root, tail_text, tdir, TEXT_LIMIT};
use crate::sessions::{bridge, event, host_of_url, verdict_re};
use crate::util::{self, py_str, splitlines, truthy};
use crate::{err, Or500, R};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const LISTS: &[(&str, &str)] = &[
    ("subdomains", "recon/subdomains/all.txt"),
    ("resolved", "recon/dns/resolved.txt"),
    ("live", "recon/http/live.txt"),
    ("urls", "recon/urls/all.txt"),
    ("unique-urls", "recon/urls/unique.txt"),
    ("endpoints", "recon/js/endpoints.txt"),
    ("params", "recon/params/names.txt"),
];

pub const FIND_DIRS: &[(&str, &str)] = &[
    ("candidates", "findings/candidates"),
    ("refuted", "findings/refuted"),
    ("validated", "findings/validated"),
    ("rejected", "findings/rejected"),
    ("drafts", "reports/drafts"),
    ("submitted", "reports/submitted"),
];

fn find_dir(col: &str) -> Option<&'static str> {
    FIND_DIRS.iter().find(|(c, _)| *c == col).map(|x| x.1)
}

/// Python list slicing `rows[-n:]` (n == 0 keeps everything, like Python).
fn last_n<T: Clone>(v: &[T], n: i64) -> Vec<T> {
    let len = v.len() as i64;
    let start = if n > 0 { (len - n).max(0) } else if n == 0 { 0 } else { (-n).min(len) };
    v[start as usize..].to_vec()
}

pub fn text_list(name: &str, kind: &str, q: &str, limit: i64) -> R<Value> {
    let t = tdir(name)?;
    let pth: Option<PathBuf> = match kind {
        "secret-leads" => util::newest(&t, "recon/js/secret-leads_*.txt"),
        "cnames" => util::newest(&t, "recon/dns/cnames_*.txt"),
        k => match LISTS.iter().find(|(n, _)| *n == k) {
            Some((_, rel)) => Some(t.join(rel)),
            None => return err(404, "unknown list"),
        },
    };
    let newf = match kind {
        "subdomains" => Some("recon/subdomains/new_*.txt"),
        "live" => Some("recon/http/new-live_*.txt"),
        "endpoints" => Some("recon/js/new-endpoints_*.txt"),
        "params" => Some("recon/params/new-names_*.txt"),
        "urls" => Some("recon/urls/new_*.txt"),
        _ => None,
    };
    let newest_new = newf.and_then(|pat| util::newest(&t, pat));
    if !q.is_empty() {
        // searches aren't cached: one per keystroke, each up to megabytes, and rarely asked again unchanged
        return list_rows(pth.as_deref(), newest_new.as_deref(), q, limit);
    }
    let inputs: Vec<PathBuf> = pth.iter().chain(newest_new.iter()).cloned().collect();
    util::memo(&format!("list\0{name}\0{kind}\0{limit}"), &inputs, || list_rows(pth.as_deref(), newest_new.as_deref(), q, limit))
}

fn list_rows(pth: Option<&Path>, newest_new: Option<&Path>, q: &str, limit: i64) -> R<Value> {
    let text = pth.map(|f| read_text(f, 30_000_000)).unwrap_or_default();
    let mut rows: Vec<&str> = splitlines(&text).into_iter().filter(|l| !l.trim().is_empty()).collect();
    let total = rows.len();
    if !q.is_empty() {
        let ql = q.to_lowercase();
        if ql.is_ascii() {
            // no per-row allocation: ASCII case-insensitive search (to_lowercase only differs on non-ASCII text)
            let needle = ql.as_bytes();
            rows.retain(|r| r.is_ascii() && contains_ascii_ci(r.as_bytes(), needle) || !r.is_ascii() && r.to_lowercase().contains(&ql));
        } else {
            rows.retain(|r| r.to_lowercase().contains(&ql));
        }
    }
    let new_text = newest_new.map(|nf| read_text(nf, 5_000_000)).unwrap_or_default();
    let new: HashSet<&str> = splitlines(&new_text).into_iter().collect();
    let take = if limit >= 0 { limit as usize } else { rows.len().saturating_sub((-limit) as usize) };
    let out: Vec<Value> = rows.iter().take(take).map(|r| json!({"v": r, "new": new.contains(r)})).collect();
    Ok(json!({"file": pth.map(rel_root), "total": total, "matched": rows.len(), "rows": out}))
}

/// `hay.to_ascii_lowercase().contains(needle)` for an already-lowercase ASCII needle, without allocating.
fn contains_ascii_ci(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w.iter().zip(needle).all(|(a, b)| a.to_ascii_lowercase() == *b))
}

/// httpx's tech is a list, but older/odd lines carry a string or null: the UI always gets a list of strings.
fn strs(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().filter(|x| !x.is_null()).map(py_str).collect(),
        Some(x) if truthy(x) => vec![py_str(x)],
        _ => vec![],
    }
}

/// The httpx fields SURF shows. Everything else on the line (hashes, headers, chains…) is skipped unparsed.
/// `present` keeps "missing" (None) apart from JSON null (Some(Null)), exactly like `j.get(k)` on a map.
#[derive(serde::Deserialize)]
struct HttpxLine {
    #[serde(default, deserialize_with = "present")]
    url: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    input: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    host: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    a: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    host_ip: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    status_code: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    title: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    tech: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    webserver: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    content_length: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    cdn_name: Option<Value>,
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    <Value as serde::Deserialize>::deserialize(d).map(Some)
}

/// SURF's live hosts: the latest httpx record of every URL across all runs. Every daily run adds a file, so this
/// re-reads only when one of its inputs changed.
pub fn hosts(name: &str) -> R<Value> {
    let t = tdir(name)?;
    let files = util::glob_by_mtime(&t, "recon/http/httpx_*.jsonl");
    let new_f = util::newest(&t, "recon/http/new-live_*.txt");
    let cn_f = util::newest(&t, "recon/dns/cnames_*.txt");
    let blocks = t.join("logs/blocks.jsonl");
    let mut inputs = files.clone();
    inputs.extend(new_f.iter().cloned());
    inputs.extend(cn_f.iter().cloned());
    inputs.push(blocks.clone());
    util::memo(&format!("hosts\0{name}"), &inputs, || hosts_rows(&files, new_f.as_deref(), cn_f.as_deref(), &blocks))
}

fn hosts_rows(files: &[PathBuf], new_f: Option<&Path>, cn_f: Option<&Path>, blocks: &Path) -> R<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut by_url: HashMap<String, Map<String, Value>> = HashMap::new();
    let empty = json!("");
    for f in files {
        let fname = util::file_name(f);
        let seen: String = fname.chars().skip(6).take(8).collect();
        for line in util::jsonl_lines(&read_text(f, 50_000_000)) {
            // objects only (a derived struct would also accept a JSON array, positionally)
            if !line.trim_start().starts_with('{') {
                continue;
            }
            let Ok(j) = serde_json::from_str::<HttpxLine>(line) else { continue };
            let Some(Value::String(u)) = j.url else { continue };
            if u.is_empty() {
                continue;
            }
            let host = util::or(j.input.as_ref(), j.host.as_ref().unwrap_or(&empty)).clone();
            let ip = match j.a {
                Some(Value::Array(a)) => a.into_iter().next().unwrap_or(json!("")),
                _ => j.host_ip.unwrap_or(json!("")),
            };
            let mut h = Map::new();
            h.insert("url".into(), json!(u));
            h.insert("host".into(), host);
            h.insert("status".into(), j.status_code.unwrap_or(Value::Null));
            h.insert("title".into(), json!(py_str(util::or(j.title.as_ref(), &empty))));
            h.insert("tech".into(), json!(strs(j.tech.as_ref())));
            h.insert("server".into(), json!(py_str(util::or(j.webserver.as_ref(), &empty))));
            h.insert("length".into(), j.content_length.unwrap_or(Value::Null));
            h.insert("ip".into(), ip);
            h.insert("cdn".into(), j.cdn_name.unwrap_or(json!("")));
            h.insert("seen".into(), json!(seen));
            if !by_url.contains_key(&u) {
                order.push(u.clone());
            }
            by_url.insert(u, h);
        }
    }
    let new_text = new_f.map(|f| read_text(f, TEXT_LIMIT)).unwrap_or_default();
    let new: HashSet<&str> = splitlines(&new_text).into_iter().collect();
    let mut cn: HashMap<String, String> = HashMap::new();
    if let Some(cf) = cn_f {
        for l in splitlines(&read_text(cf, TEXT_LIMIT)) {
            if let Some(c) = crate::re!(r"^(\S+)\s+\[CNAME\]\s+\[(\S+)\]").captures(l) {
                cn.insert(c[1].to_string(), c[2].to_string());
            }
        }
    }
    let blocked: HashSet<String> = json_lines(blocks, 10_000_000)
        .iter()
        .map(|b| host_of_url(&py_str(util::or(b.get("url"), &json!("")))))
        .collect();
    let mut rows: Vec<(bool, String, Map<String, Value>)> = Vec::new();
    for u in order {
        let mut h = by_url.remove(&u).unwrap();
        let hn = host_of_url(&u);
        let is_new = new.contains(u.as_str());
        h.insert("new".into(), json!(is_new));
        h.insert("cname".into(), json!(cn.get(&hn).cloned().unwrap_or_default()));
        h.insert("blocked".into(), json!(blocked.contains(&hn)));
        h.insert("hostname".into(), json!(hn));
        rows.push((!is_new, hn, h));
    }
    rows.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let rows: Vec<Value> = rows.into_iter().map(|r| Value::Object(r.2)).collect();
    Ok(json!({"total": rows.len(), "rows": rows}))
}

pub fn scans(name: &str) -> R<Value> {
    let t = tdir(name)?;
    let files = util::glob_sorted(&t, "scans/nuclei_*.jsonl");
    util::memo(&format!("scans\0{name}"), &files, || scans_rows(&files))
}

fn scans_rows(files: &[PathBuf]) -> R<Value> {
    let mut hits: Vec<(i32, Value)> = Vec::new();
    for f in files {
        let fname = util::file_name(f);
        for line in util::jsonl_lines(&read_text(f, 20_000_000)) {
            let Ok(Value::Object(j)) = serde_json::from_str::<Value>(line) else { continue };
            let empty = Map::new();
            let info = j.get("info").and_then(Value::as_object).unwrap_or(&empty);
            let sev = info.get("severity").cloned().unwrap_or(json!("?"));
            let extracted = match j.get("extracted-results") {
                Some(Value::Array(a)) => json!(a.iter().take(3).cloned().collect::<Vec<_>>()),
                Some(Value::String(s)) if !s.is_empty() => json!(util::take_chars(s, 3)),
                _ => json!([]),
            };
            let order = match sev.as_str() {
                Some("critical") => 0,
                Some("high") => 1,
                Some("medium") => 2,
                Some("low") => 3,
                Some("info") => 4,
                _ => 5,
            };
            hits.push((order, json!({"severity": sev, "template": j.get("template-id").cloned().unwrap_or(json!("")),
                "name": info.get("name").cloned().unwrap_or(json!("")), "at": j.get("matched-at").cloned().unwrap_or(json!("")),
                "file": fname, "extracted": extracted})));
        }
    }
    hits.sort_by_key(|h| h.0);
    let total = hits.len();
    Ok(json!({"total": total, "rows": hits.into_iter().take(3000).map(|h| h.1).collect::<Vec<_>>()}))
}

pub fn logs(name: &str, kind: &str, n: i64) -> R<Value> {
    let t = tdir(name)?;
    let rev = |mut v: Vec<Value>| {
        v.reverse();
        json!({"rows": v})
    };
    match kind {
        "actions" => {
            // newest at the bottom of the file: read its end, not its start
            let text = tail_text(&t.join("logs/agent-actions.log"), 4_000_000);
            let rows: Vec<Value> = splitlines(&text).into_iter().filter(|l| !l.trim().is_empty()).map(|l| json!(l)).collect();
            Ok(rev(last_n(&rows, n)))
        }
        "blocks" | "jobs" => {
            let f = if kind == "blocks" { "logs/blocks.jsonl" } else { "logs/terminal-jobs.jsonl" };
            let rows: Vec<Value> = json_lines(&t.join(f), 4_000_000).into_iter().map(Value::Object).collect();
            Ok(rev(last_n(&rows, n)))
        }
        "pipelines" => {
            let mut fs_ = util::glob_by_mtime(&t, "logs/pipeline_*.log");
            fs_.reverse();
            let rows: Vec<Value> = fs_
                .iter()
                .take(50)
                .map(|f| {
                    let md = fs::metadata(f).ok();
                    json!({"file": util::file_name(f), "mtime": md.as_ref().map(util::mtime).unwrap_or(0.0),
                           "size": md.map(|m| m.len()).unwrap_or(0)})
                })
                .collect();
            Ok(json!({"rows": rows}))
        }
        _ => err(404, "unknown log"),
    }
}

pub fn file(name: &str, rel: &str) -> R<Value> {
    let t = tdir(name)?;
    let pth = inside(&t, rel)?;
    if !pth.is_file() {
        return err(404, "no such file");
    }
    Ok(json!({"path": rel_root(&t.join(rel)), "text": read_text(&pth, TEXT_LIMIT), "mtime": util::mtime_of(&pth)}))
}

// ---------- scope ----------
pub fn scope_get(name: &str) -> R<Value> {
    let t = tdir(name)?;
    Ok(json!({"in": read_text(&t.join("scope/in-scope.txt"), TEXT_LIMIT), "out": read_text(&t.join("scope/out-of-scope.txt"), TEXT_LIMIT),
              "program": read_text(&t.join("program.md"), TEXT_LIMIT)}))
}

pub fn scope_put(name: &str, which: &str, text: &str) -> R<Value> {
    let t = tdir(name)?;
    let f = match which {
        "in" => "scope/in-scope.txt",
        "out" => "scope/out-of-scope.txt",
        "program" => "program.md",
        _ => return err(400, "which must be in / out / program"),
    };
    let pth = t.join(f);
    let stamp = util::today("%Y%m%d-%H%M%S");
    let hist = t.join("scope/.history");
    if !hist.is_dir() {
        fs::create_dir(&hist).or500()?;
    }
    if pth.exists() {
        let dst = hist.join(format!("{}.{stamp}", util::file_name(&pth)));
        fs::copy(&pth, &dst).or500()?;
        if let Ok(md) = fs::metadata(&pth) {
            if let Ok(m) = md.modified() {
                let _ = fs::File::options().write(true).open(&dst).and_then(|f| f.set_modified(m));
            }
        }
    }
    fs::write(&pth, if text.ends_with('\n') { text.to_string() } else { format!("{text}\n") }).or500()?;
    event(name, &format!("edited {f} in the terminal"));
    Ok(json!({"ok": true}))
}

// ---------- program.md field by field (SCOP's Program form) ----------
// 80-terminal/programmd.py reads, checks and writes the fields, shared with `hunt --old` and the shell.

fn programmd(args: &[&str], stdin: Option<&str>) -> R<Value> {
    term_py("programmd.py", args, stdin)
}

/// Run one of 80-terminal's shared Python helpers (programmd.py, agentperms.py): JSON out, {ok:false} = an error.
pub fn term_py(name: &str, args: &[&str], stdin: Option<&str>) -> R<Value> {
    let script = p().term.join(name);
    let mut argv = vec!["/usr/bin/python3".to_string(), "-I".into(), script.to_string_lossy().into_owned()];
    argv.extend(args.iter().map(|a| a.to_string()));
    let (rc, out, er) = util::run_cmd(&argv, &p().root, stdin, 60).or500()?;
    let v: Value = match serde_json::from_str(out.trim()) {
        Ok(v) => v,
        Err(_) => {
            let tail: Vec<&str> = er.lines().rev().take(3).collect();
            let why = tail.into_iter().rev().collect::<Vec<_>>().join(" ");
            let code = rc.map(|c| c.to_string()).unwrap_or_else(|| "timeout".into());
            return err(500, format!("{name} failed (exit {code}): {why}"));
        }
    };
    if v.get("ok") == Some(&Value::Bool(false)) {
        let code = v.get("code").and_then(Value::as_u64).filter(|c| (400..600).contains(c)).unwrap_or(400) as u16;
        return err(code, py_str(v.get("error").unwrap_or(&Value::Null)));
    }
    Ok(v)
}

pub fn program_get(name: &str) -> R<Value> {
    let t = tdir(name)?;
    programmd(&["get", &t.to_string_lossy()], None)
}

/// body: {"base": <hash from program_get>, "values": {field: value}, "accounts": {..}, "ignore": {item: bool}}, every
/// part optional (programmd.py documents them). Test-account values pass through to the script and are never logged.
pub fn program_put(name: &str, body: &Value) -> R<Value> {
    let t = tdir(name)?;
    let v = {
        // "Ignore for now" is written to session.json: hold its lock so a change-feed event can't overwrite it meanwhile
        let _g = body.get("ignore").map(|_| crate::sessions::meta_lock());
        programmd(&["write", &t.to_string_lossy()], Some(&body.to_string()))?
    };
    for e in v.get("events").and_then(Value::as_array).into_iter().flatten() {
        event(name, &py_str(e));
    }
    Ok(v)
}

pub fn scope_test(name: &str, items: &[String]) -> R<Value> {
    let t = tdir(name)?;
    let req = json!({"in": t.join("scope/in-scope.txt"), "out": t.join("scope/out-of-scope.txt"),
                     "items": items.iter().take(500).collect::<Vec<_>>()});
    let res = bridge(&["scope"], Some(&req.to_string()))?;
    Ok(json!({"stop": p().stop.exists(), "rows": res.get("rows").cloned().unwrap_or(json!([]))}))
}

// ---------- hunt list (notes/attack-surface.md) ----------
const HUNT_HDR: &str = "| # | Asset / feature | Why it's interesting | Ideas to test | Status |";

fn hunt_split(txt: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let lines: Vec<String> = splitlines(txt).into_iter().map(String::from).collect();
    let Some(i) = lines.iter().position(|l| l.trim().starts_with("| #")) else {
        return (lines, vec![], vec![]);
    };
    let mut j = i + 2;
    while j < lines.len() && lines[j].trim().starts_with('|') {
        j += 1;
    }
    let n = lines.len();
    let rows = if i + 2 < j.min(n) { lines[i + 2..j.min(n)].to_vec() } else { vec![] };
    (lines[..i].to_vec(), rows, lines[j.min(n)..].to_vec())
}

pub fn hunt_get(name: &str) -> R<Value> {
    let t = tdir(name)?;
    let (_, rows, _) = hunt_split(&read_text(&t.join("notes/attack-surface.md"), TEXT_LIMIT));
    let mut out = Vec::new();
    for l in rows {
        let mut c: Vec<String> = l.trim().trim_matches('|').split('|').map(|x| x.trim().to_string()).collect();
        while c.len() < 5 {
            c.push(String::new());
        }
        if c[1..4].iter().any(|x| !x.is_empty()) {
            let st = if c[4].is_empty() { "todo".to_string() } else { c[4].clone() };
            out.push(json!({"asset": c[1], "why": c[2], "ideas": c[3], "status": st}));
        }
    }
    Ok(json!({"rows": out}))
}

pub fn hunt_put(name: &str, rows: &[Value]) -> R<Value> {
    let t = tdir(name)?;
    let pth = t.join("notes/attack-surface.md");
    let (mut pre, _, post) = hunt_split(&read_text(&pth, TEXT_LIMIT));
    if pre.is_empty() {
        pre = vec![format!("# {name} attack surface / hunt list"), String::new()];
    }
    let cell = |v: Option<&Value>| -> String {
        let s = match v {
            Some(x) if truthy(x) => py_str(x),
            _ => String::new(),
        };
        s.replace('|', "/").replace(['\r', '\n'], " ").trim().to_string()
    };
    // number only the rows that are kept
    let keep: Vec<&Map<String, Value>> = rows.iter().filter_map(Value::as_object).filter(|r| !cell(r.get("asset")).is_empty()).collect();
    let mut body = vec![HUNT_HDR.to_string(), "|---|---|---|---|---|".to_string()];
    for (i, r) in keep.iter().enumerate() {
        let st = cell(r.get("status"));
        body.push(format!(
            "| {} | {} | {} | {} | {} |",
            i + 1,
            cell(r.get("asset")),
            cell(r.get("why")),
            cell(r.get("ideas")),
            if st.is_empty() { "todo".to_string() } else { st }
        ));
    }
    let all: Vec<String> = pre.into_iter().chain(body).chain(post).collect();
    fs::write(&pth, all.join("\n") + "\n").or500()?;
    event(name, &format!("reordered / edited the hunt list ({} rows)", keep.len()));
    Ok(json!({"ok": true}))
}

// ---------- findings ----------
fn front(txt: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(c) = crate::re!(r"(?s)^---\n(.*?)\n---").captures(txt) {
        for l in splitlines(&c[1]) {
            if let Some((k, v)) = l.split_once(':') {
                out.insert(k.trim().to_string(), v.split('#').next().unwrap_or("").trim().to_string());
            }
        }
    }
    out
}

pub fn findings(name: &str) -> R<Value> {
    let t = tdir(name)?;
    let mut cols = Map::new();
    for (col, d) in FIND_DIRS {
        let mut items = Vec::new();
        for f in util::glob_sorted(&t, &format!("{d}/*.md")) {
            let txt = read_text(&f, 200_000);
            let fm = front(&txt);
            let fname = util::file_name(&f);
            let title = match crate::re!(r"(?m)^# (.+)$").captures(&txt) {
                Some(h) => h[1].to_string(),
                None => fm.get("title").cloned().unwrap_or_else(|| util::stem(&f)),
            };
            let get = |k: &str| fm.get(k).cloned().unwrap_or_default();
            items.push(json!({"file": fname, "rel": format!("{d}/{fname}"), "path": rel_root(&t.join(d).join(&fname)),
                "title": util::take_chars(&title, 140), "class": get("vuln_class"), "severity": get("severity_estimate"),
                "verdict": verdict_re().captures(&txt).map(|v| v[1].to_string()), "mtime": util::mtime_of(&f)}));
        }
        cols.insert(col.to_string(), Value::Array(items));
    }
    Ok(Value::Object(cols))
}

/// `str(Path(rel).parent)`: pathlib drops "." parts and repeated slashes.
fn py_parent(rel: &str) -> String {
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if parts.len() <= 1 {
        return ".".into();
    }
    let lead = if rel.starts_with('/') { "/" } else { "" };
    format!("{lead}{}", parts[..parts.len() - 1].join("/"))
}

pub fn finding_move(name: &str, rel: &str, to: &str, reason: &str, lesson: &str) -> R<Value> {
    let t = tdir(name)?;
    let src = inside(&t, rel)?;
    const ALLOWED: &[(&str, &str)] = &[
        ("findings/candidates", "validated"),
        ("findings/candidates", "rejected"),
        ("findings/refuted", "validated"),
        ("findings/refuted", "rejected"),
        ("findings/validated", "rejected"),
        ("reports/drafts", "submitted"),
    ];
    let srcdir = py_parent(rel);
    if !ALLOWED.contains(&(srcdir.as_str(), to)) || !src.is_file() {
        return err(400, format!("can't move {srcdir} → {to}"));
    }
    if to == "rejected" && reason.trim().is_empty() {
        return err(422, "a rejection needs a reason (false positive / duplicate / N/A / ...)");
    }
    let dst_dir = t.join(find_dir(to).unwrap());
    fs::create_dir_all(&dst_dir).or500()?;
    let fname = util::file_name(&src);
    let dst = dst_dir.join(&fname);
    if dst.exists() {
        return err(409, format!("{fname} already exists in {to}"));
    }
    let today = util::today("%Y-%m-%d");
    let mut note = format!("\n\n## Human decision ({today})\n- Moved to **{to}** in the HUNT terminal\n");
    if !reason.trim().is_empty() {
        note += &format!("- Reason: {}\n", reason.trim());
    }
    fs::write(&src, read_text(&src, 5_000_000).trim_end_matches('\n').to_string() + &note).or500()?;
    fs::rename(&src, &dst).or500()?;
    let mut lesson_path = Value::Null;
    if !lesson.trim().is_empty() {
        let ld = p().root.join("60-knowledge/lessons-learned");
        fs::create_dir_all(&ld).or500()?;
        let st = util::stem(&src);
        let slug = util::take_chars(&crate::re!(r"[^a-z0-9-]+").replace_all(&st.to_lowercase(), "-"), 50);
        let lp = ld.join(format!("{}_{name}_{slug}.md", util::today("%Y%m%d")));
        fs::write(
            &lp,
            format!("# Lesson: {st} ({name})\n\n- Date: {today}\n- Outcome: {to}\n- Reason: {}\n\n{}\n", reason.trim(), lesson.trim()),
        )
        .or500()?;
        lesson_path = json!(rel_root(&lp));
    }
    ledger_outcome(&p().root.join("40-agents/validator-ledger.csv"), &fname, to);
    let why = if reason.trim().is_empty() { String::new() } else { format!(" ({})", util::take_chars(reason.trim(), 80)) };
    event(name, &format!("moved {fname} → {to}{why}"));
    Ok(json!({"ok": true, "to": rel_root(&dst), "lesson": lesson_path}))
}

/// Record the human's outcome in 40-agents/validator-ledger.csv for this finding. A later decision
/// (validated, then rejected) replaces the earlier one; anything else already written by hand is kept.
pub fn ledger_outcome(led: &Path, fname: &str, to: &str) {
    if !led.exists() || (to != "validated" && to != "rejected") {
        return;
    }
    let Ok(mut rd) = csv::ReaderBuilder::new().has_headers(false).flexible(true).from_path(led) else { return };
    let mut rows: Vec<Vec<String>> = Vec::new();
    for r in rd.records() {
        let Ok(r) = r else { return };
        rows.push(r.iter().map(String::from).collect());
    }
    let Some(head) = rows.first() else { return };
    let (Some(fi), Some(hi)) = (head.iter().position(|h| h == "finding_file"), head.iter().position(|h| h == "human_outcome")) else {
        return;
    };
    let mut changed = false;
    for r in rows.iter_mut().skip(1) {
        if r.len() > fi.max(hi) {
            let base = Path::new(r[fi].trim()).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let cur = r[hi].trim().to_string();
            if base == fname && ["", "validated", "rejected"].contains(&cur.as_str()) && cur != to {
                r[hi] = to.to_string();
                changed = true;
            }
        }
    }
    if changed {
        let Ok(mut w) = csv::WriterBuilder::new().flexible(true).terminator(csv::Terminator::CRLF).from_path(led) else { return };
        for r in &rows {
            let _ = w.write_record(r);
        }
        let _ = w.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunt_table_split() {
        let txt = "# t\n\n| # | a | b | c | d |\n|---|---|---|---|---|\n| 1 | x | y | z | todo |\n| 2 | | | | |\n\nafter\n";
        let (pre, rows, post) = hunt_split(txt);
        assert_eq!(pre, vec!["# t", ""]);
        assert_eq!(rows.len(), 2);
        assert_eq!(post, vec!["", "after"]);
        let (pre, rows, post) = hunt_split("| # | a |");
        assert!(pre.is_empty() && rows.is_empty() && post.is_empty());
    }

    #[test]
    fn parent_like_pathlib() {
        assert_eq!(py_parent("findings/candidates/x.md"), "findings/candidates");
        assert_eq!(py_parent("./findings//candidates/x.md"), "findings/candidates");
        assert_eq!(py_parent("x.md"), ".");
    }

    #[test]
    fn ledger_exact_name_and_later_decision_wins() {
        let d = std::env::temp_dir().join(format!("hunt-core-test-{}", util::rand_hex(8)));
        fs::create_dir_all(&d).unwrap();
        let led = d.join("ledger.csv");
        fs::write(&led, "date,finding_file,human_outcome\r\n1,findings/candidates/a.md,\r\n2,findings/candidates/aa.md,\r\n3,x/a.md,dup by hand\r\n").unwrap();
        ledger_outcome(&led, "a.md", "validated");
        assert_eq!(fs::read_to_string(&led).unwrap(),
                   "date,finding_file,human_outcome\r\n1,findings/candidates/a.md,validated\r\n2,findings/candidates/aa.md,\r\n3,x/a.md,dup by hand\r\n");
        ledger_outcome(&led, "a.md", "rejected");
        assert!(fs::read_to_string(&led).unwrap().contains("a.md,rejected\r\n"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn python_slices() {
        let v = vec![1, 2, 3, 4];
        assert_eq!(last_n(&v, 2), vec![3, 4]);
        assert_eq!(last_n(&v, 0), vec![1, 2, 3, 4]);
        assert_eq!(last_n(&v, 9), vec![1, 2, 3, 4]);
    }
}
