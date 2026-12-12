//! Hunting sessions: one per program. Lives in ~/Desktop/Hunts/<name>/, symlinked as 50-targets/<name>
//! (port of backend/app/sessions.py).

use crate::paths::{self, p, read_text, tail_text, tdir, valid_name};
use crate::programfile::{self as pf, Wizard};
use crate::util::{self, count_lines, now, py_str, truthy};
use crate::{err, fail, Or500, R};
use serde_json::{json, Map, Value};
use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// session.json is read-modify-written from request threads and from the job loop: serialize it.
static META_LOCK: Mutex<()> = Mutex::new(());

pub fn meta_lock() -> MutexGuard<'static, ()> {
    META_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 00-hitl file names: <YYYYMMDD-HHMMSS>_<target>_<type>_<slug>.md (target names may contain '_').
pub fn hitl_fn_re() -> &'static regex::Regex {
    crate::re!(r"^([0-9]{8}-[0-9]{6})_([a-z0-9][a-z0-9._-]*?)_(action|finding|question)_(.+)\.md$")
}

pub fn verdict_re() -> &'static regex::Regex {
    crate::re!(r"(?m)^- Verdict:\s*(REFUTED|INCONCLUSIVE|SURVIVED)\s*$")
}

// ---------- session.json ----------
pub fn meta_path(t: &Path) -> PathBuf {
    t.join("session.json")
}

pub fn load_meta(t: &Path) -> Map<String, Value> {
    match fs::read_to_string(meta_path(t)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        Some(Value::Object(m)) => m,
        _ => {
            let mut m = Map::new();
            m.insert("created".into(), Value::Null);
            m.insert("sittings".into(), json!([]));
            m.insert("events".into(), json!([]));
            m
        }
    }
}

pub fn save_meta(t: &Path, m: &Map<String, Value>) -> std::io::Result<()> {
    let tmp = t.join("session.tmp");
    fs::write(&tmp, util::py_dumps(&Value::Object(m.clone()), Some(2)))?;
    fs::rename(&tmp, meta_path(t))
}

fn arr<'a>(m: &'a mut Map<String, Value>, k: &str) -> &'a mut Vec<Value> {
    if !matches!(m.get(k), Some(Value::Array(_))) {
        m.insert(k.into(), json!([]));
    }
    m.get_mut(k).and_then(Value::as_array_mut).unwrap()
}

/// Record a human action done through the terminal (shown in the sitting's journal entry).
pub fn event(name: &str, text: &str) {
    let Ok(t) = tdir(name) else { return };
    let _g = meta_lock();
    let mut m = load_meta(&t);
    let ev = arr(&mut m, "events");
    ev.push(json!({"ts": now(), "text": text}));
    if ev.len() > 500 {
        let cut = ev.len() - 500;
        ev.drain(..cut);
    }
    let _ = save_meta(&t, &m);
}

// ---------- listing ----------
pub fn location(name: &str) -> Value {
    let pth = p().targets.join(name);
    let real = util::resolve(&pth);
    let hunts = util::resolve(&p().hunts);
    let symlinked = fs::symlink_metadata(&pth).map(|m| m.file_type().is_symlink()).unwrap_or(false);
    json!({"path": real.to_string_lossy(), "symlinked": symlinked, "in_hunts": real != hunts && real.starts_with(&hunts)})
}

fn target_dirs(valid_only: bool) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(&p().targets)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v.into_iter()
        .filter(|d| {
            let n = util::file_name(d);
            d.is_dir() && n != "_template" && (!valid_only || valid_name(&n))
        })
        .collect()
}

pub fn session_dirs() -> Vec<PathBuf> {
    target_dirs(true)
}

/// Every target folder abc.py / state() count (no name check, like the Python code).
pub fn all_target_dirs() -> Vec<PathBuf> {
    target_dirs(false)
}

/// abc.py --json: the briefing numbers for every target (abc.py stays the single implementation).
pub fn abc_json() -> R<Value> {
    let script = p().root.join("30-automation/scripts/abc.py");
    let argv = vec![script.to_string_lossy().into_owned(), "--json".into()];
    let (rc, out, er) = util::run_cmd(&argv, &p().root, None, 60).or500()?;
    if rc != Some(0) {
        return err(500, format!("abc.py --json failed: {}", util::last_chars(er.trim(), 2000)));
    }
    serde_json::from_str(&out).or500()
}

pub fn list_sessions() -> R<Value> {
    let abc = abc_json()?;
    let mut out = Vec::new();
    let empty = vec![];
    for info in abc.get("targets").and_then(Value::as_array).unwrap_or(&empty) {
        let Some(mut info) = info.as_object().cloned() else { continue };
        let name = info.get("target").and_then(Value::as_str).unwrap_or("").to_string();
        let d = p().targets.join(&name);
        if !valid_name(&name) || !d.is_dir() {
            continue;
        }
        let m = load_meta(&d);
        let sittings = m.get("sittings").and_then(Value::as_array).cloned().unwrap_or_default();
        let open_s = sittings.iter().rev().find(|s| !truthy(s.get("end").unwrap_or(&Value::Null)));
        for (k, v) in today_deltas(&d) {
            info.insert(k, v);
        }
        if let Value::Object(loc) = location(&name) {
            for (k, v) in loc {
                info.insert(k, v);
            }
        }
        info.insert("created".into(), m.get("created").cloned().unwrap_or(Value::Null));
        info.insert(
            "last_opened".into(),
            sittings.last().and_then(|s| s.get("start")).cloned().unwrap_or(Value::Null),
        );
        info.insert("sitting_open".into(), json!(open_s.is_some()));
        info.insert("sitting_start".into(), open_s.and_then(|s| s.get("start")).cloned().unwrap_or(Value::Null));
        out.push(Value::Object(info));
    }
    Ok(json!({"hunts_dir": p().hunts.to_string_lossy(), "sessions": out}))
}

pub fn today_deltas(d: &Path) -> Map<String, Value> {
    let day = util::today("%Y%m%d");
    let mut m = Map::new();
    m.insert("new_subs".into(), json!(count_lines(&d.join(format!("recon/subdomains/new_{day}.txt")))));
    m.insert("new_live".into(), json!(count_lines(&d.join(format!("recon/http/new-live_{day}.txt")))));
    m.insert("new_endpoints".into(), json!(count_lines(&d.join(format!("recon/js/new-endpoints_{day}.txt")))));
    m
}

pub fn host_of_url(s: &str) -> String {
    match crate::re!(r"^https?://([^/:\n]+)").captures(s) {
        Some(c) => c[1].to_string(),
        None => s.to_string(),
    }
}

/// Recent events across all sessions, newest first: what the ticker tape shows.
pub fn tape(limit: usize) -> Value {
    let mut ev: Vec<(f64, Value)> = Vec::new();
    let day = util::today("%Y%m%d");
    // ts stays the number it was (a job record's int stays an int, like Python); f64 only for sorting
    let mut push = |ts: Value, t: &str, kind: &str, text: String| {
        ev.push((util::num(Some(&ts)).unwrap_or(0.0), json!({"ts": ts, "t": t, "kind": kind, "text": text})));
    };
    for d in session_dirs() {
        let t = util::file_name(&d);
        for (rel, what) in [
            (format!("recon/subdomains/new_{day}.txt"), "subdomains"),
            (format!("recon/http/new-live_{day}.txt"), "live hosts"),
            (format!("recon/js/new-endpoints_{day}.txt"), "JS endpoints"),
        ] {
            let f = d.join(&rel);
            let n = count_lines(&f);
            if n > 0 {
                let w = if n > 1 { what.to_string() } else { what.replace("hosts", "host").trim_end_matches('s').to_string() };
                push(json!(util::mtime_of(&f)), &t, "new", format!("+{n} {w}"));
            }
        }
        let bl = d.join("logs/blocks.jsonl");
        let rows = paths::json_lines(&bl, 200_000);
        for b in &rows[rows.len().saturating_sub(8)..] {
            let host = host_of_url(&py_str(util::or(b.get("url"), &json!(""))));
            let ts = util::or(b.get("ts"), b.get("time").unwrap_or(&Value::Null));
            let ts = match ts {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                Value::Bool(x) => *x as i32 as f64,
                other => util::parse_iso_ts(&py_str(other)).unwrap_or_else(|| util::mtime_of(&bl)),
            };
            let vendor = b.get("vendor").map(py_str).unwrap_or_else(|| "?".into());
            push(json!(ts), &t, "block", format!("blocked by {vendor} on {host}"));
        }
        let jl = paths::json_lines(&d.join("logs/terminal-jobs.jsonl"), 200_000);
        for j in &jl[jl.len().saturating_sub(8)..] {
            let rc = j.get("rc").unwrap_or(&Value::Null);
            let ok = matches!(rc, Value::Number(n) if n.as_f64() == Some(0.0)) || matches!(rc, Value::Bool(false));
            let cost = match j.get("meta") {
                Some(Value::Object(m)) => util::num(m.get("cost_usd")),
                _ => None,
            };
            // an agent run that hit refusals is incomplete: say so, in red
            let refused = j.get("meta").and_then(|m| m.get("refused")).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
            let zero = json!(0);
            let ts = match util::or(j.get("ended"), util::or(j.get("started"), &zero)) {
                Value::Number(n) => Value::Number(n.clone()),
                _ => json!(0),
            };
            let label = py_str(j.get("label").unwrap_or(&Value::Null));
            let mut text = format!("{label} {}", if ok { "finished".to_string() } else { format!("failed rc={}", py_str(rc)) });
            if let Some(c) = cost.filter(|c| *c != 0.0) {
                text += &format!(" ${c:.2}");
            }
            if refused > 0 {
                text += &format!(" · {refused} refused");
            }
            push(ts, &t, if ok && refused == 0 { "done" } else { "fail" }, text);
        }
        for f in util::glob(&d, "findings/candidates/*.md") {
            if !verdict_re().is_match(&read_text(&f, 200_000)) {
                push(json!(util::mtime_of(&f)), &t, "cand", format!("candidate needs a validator: {}", util::stem(&f)));
            }
        }
        let hf = d.join("HELM.md");
        if hf.is_file() && !read_text(&hf, 200_000).trim().is_empty() {
            push(json!(util::mtime_of(&hf)), &t, "helm", "HELM updated".to_string());
        }
    }
    for f in util::glob(&p().hitl, "pending/*.md") {
        let name = util::file_name(&f);
        if let Some(m) = hitl_fn_re().captures(&name) {
            push(json!(util::mtime_of(&f)), &m[2], "wait", format!("waiting on you: {} {}", &m[3], &m[4]));
        }
    }
    let hf = p().hitl.join("HELM.md");
    if hf.is_file() && !read_text(&hf, 200_000).trim().is_empty() {
        push(json!(util::mtime_of(&hf)), "HELM", "helm", "global steering updated".to_string());
    }
    for (ts, text) in crate::proxies::tape_events(8) {
        let kind = if text.contains(" died") { "prxyfail" } else { "prxy" };
        push(json!(ts), "PRXY", kind, text);
    }
    ev.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Value::Array(ev.into_iter().take(limit).map(|x| x.1).collect())
}

// ---------- program picker (Chaos list) ----------
pub fn programs(q: &str) -> Value {
    static CHAOS: OnceLock<Vec<Value>> = OnceLock::new();
    let all = CHAOS.get_or_init(|| {
        fs::read_to_string(&p().chaos)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("programs").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    });
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return json!([]);
    }
    let name_of = |p: &Value| p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let mut hits: Vec<&Value> = all.iter().filter(|p| p.is_object() && name_of(p).to_lowercase().contains(&q)).collect();
    hits.sort_by_key(|p| {
        let n = name_of(p);
        (!n.to_lowercase().starts_with(&q), n.chars().count())
    });
    let mut res = Vec::new();
    for pr in hits.into_iter().take(12) {
        let name = name_of(pr);
        let url = pr.get("url").and_then(Value::as_str).unwrap_or("").to_string();
        let plat = ["hackerone", "bugcrowd", "intigriti", "yeswehack", "hackenproof", "immunefi", "federacy"]
            .into_iter()
            .find(|k| url.contains(k))
            .unwrap_or("");
        let domains: Vec<Value> = pr.get("domains").and_then(Value::as_array).map(|a| a.iter().take(200).cloned().collect()).unwrap_or_default();
        let slug = crate::re!(r"[^a-z0-9._-]+").replace_all(&name.to_lowercase(), "-").trim_matches('-').to_string();
        res.push(json!({"name": name, "url": url, "platform": plat, "bounty": pr.get("bounty").cloned().unwrap_or(Value::Null),
                        "domains": domains, "slug": slug}));
    }
    Value::Array(res)
}

// ---------- create / adopt ----------
fn move_to_hunts(name: &str) -> R<()> {
    let src = p().targets.join(name);
    if fs::symlink_metadata(&src).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        return Ok(());
    }
    fs::create_dir_all(&p().hunts).or500()?;
    let dst = p().hunts.join(name);
    if dst.exists() {
        return err(409, format!("{} already exists", dst.display()));
    }
    if fs::rename(&src, &dst).is_err() {
        // another filesystem: let mv copy it
        let argv = ["mv", "--", &src.to_string_lossy(), &dst.to_string_lossy()].map(String::from).to_vec();
        let (rc, _, er) = util::run_cmd(&argv, &p().root, None, 600).or500()?;
        if rc != Some(0) {
            return err(500, format!("could not move the session folder: {}", er.trim()));
        }
    }
    std::os::unix::fs::symlink(&dst, &src).or500()
}

pub fn create(w: &Wizard) -> R<Value> {
    let name = w.name.trim().to_string();
    if !valid_name(&name) {
        return err(400, "name must be lowercase [a-z0-9._-], max 63 chars");
    }
    let tp = p().targets.join(&name);
    if tp.exists() || fs::symlink_metadata(&tp).is_ok() || p().hunts.join(&name).exists() {
        return err(409, format!("a session named {name} already exists"));
    }
    let errs = pf::errors(w);
    if !errs.is_empty() {
        return err(422, errs.join("; "));
    }
    let plat = if w.platform.is_empty() { "unknown".to_string() } else { w.platform.clone() };
    let argv = vec![p().root.join("30-automation/scripts/new-target.sh").to_string_lossy().into_owned(), name.clone(), plat];
    let (rc, out, er) = util::run_cmd(&argv, &p().root, None, 60).or500()?;
    if rc != Some(0) {
        let why = if er.trim().is_empty() { out.trim().to_string() } else { er.trim().to_string() };
        return err(500, format!("new-target.sh failed: {why}"));
    }
    move_to_hunts(&name)?;
    let t = p().targets.join(&name);
    fs::write(t.join("program.md"), pf::render(w)).or500()?;
    fs::write(t.join("scope/in-scope.txt"), pf::scope_file("in", &name, &w.in_scope)).or500()?;
    fs::write(t.join("scope/out-of-scope.txt"), pf::scope_file("out", &name, &w.out_scope)).or500()?;
    let sdir = p().secrets.join("targets");
    if !sdir.is_dir() {
        fs::create_dir_all(&sdir).or500()?;
        fs::set_permissions(&sdir, fs::Permissions::from_mode(0o700)).or500()?;
    }
    let sec = sdir.join(format!("{name}.env"));
    {
        use std::io::Write;
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&sec).or500()?;
        f.write_all(pf::secrets_env(&name, &w.accounts).as_bytes()).or500()?;
    }
    fs::set_permissions(&sec, fs::Permissions::from_mode(0o600)).or500()?;
    let mut m = Map::new();
    m.insert("created".into(), json!(now()));
    m.insert("wizard_version".into(), json!(1));
    m.insert("sittings".into(), json!([]));
    m.insert("events".into(), json!([]));
    save_meta(&t, &m).or500()?;
    let n_in = w.in_scope.iter().filter(|x| !x.trim().is_empty()).count();
    let n_out = w.out_scope.iter().filter(|x| !x.trim().is_empty()).count();
    journal_insert(
        &t,
        &format!(
            "## {} · terminal\n- Did: session created with the wizard ({n_in} in-scope, {n_out} out-of-scope entries, max tier {})\n\
             - Next: passive recon (T0) → `recon-passive.sh {name}`\n",
            util::today("%Y-%m-%d"),
            w.max_tier
        ),
    )
    .or500()?;
    let mut res = Map::new();
    res.insert("name".into(), json!(name));
    res.insert("check".into(), verify(&name, Some(w))?);
    if let Value::Object(loc) = location(&name) {
        res.extend(loc);
    }
    Ok(Value::Object(res))
}

/// Create a freeroam session (AGENTS.md §13): one click, name + optional targets, no wizard.
/// Same folder and move as `create`, but program.md / scope come from the freeroam renderers.
pub fn create_freeroam(name: &str, targets: &[String]) -> R<Value> {
    let name = name.trim().to_string();
    if !valid_name(&name) {
        return err(400, "name must be lowercase [a-z0-9._-], max 63 chars");
    }
    let tp = p().targets.join(&name);
    if tp.exists() || fs::symlink_metadata(&tp).is_ok() || p().hunts.join(&name).exists() {
        return err(409, format!("a session named {name} already exists"));
    }
    let argv = vec![
        p().root.join("30-automation/scripts/new-target.sh").to_string_lossy().into_owned(),
        name.clone(),
        "freeroam".to_string(),
    ];
    let (rc, out, er) = util::run_cmd(&argv, &p().root, None, 60).or500()?;
    if rc != Some(0) {
        let why = if er.trim().is_empty() { out.trim().to_string() } else { er.trim().to_string() };
        return err(500, format!("new-target.sh failed: {why}"));
    }
    move_to_hunts(&name)?;
    let t = p().targets.join(&name);
    fs::write(t.join("program.md"), pf::render_freeroam(&name)).or500()?;
    fs::write(t.join("scope/in-scope.txt"), pf::freeroam_scope_in(&name, targets)).or500()?;
    fs::write(t.join("scope/out-of-scope.txt"), pf::scope_file("out", &name, &[])).or500()?;
    let sdir = p().secrets.join("targets");
    if !sdir.is_dir() {
        fs::create_dir_all(&sdir).or500()?;
        fs::set_permissions(&sdir, fs::Permissions::from_mode(0o700)).or500()?;
    }
    let sec = sdir.join(format!("{name}.env"));
    {
        use std::io::Write;
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&sec).or500()?;
        f.write_all(pf::secrets_env(&name, &[]).as_bytes()).or500()?;
    }
    fs::set_permissions(&sec, fs::Permissions::from_mode(0o600)).or500()?;
    let mut m = Map::new();
    m.insert("created".into(), json!(now()));
    m.insert("wizard_version".into(), json!(1));
    m.insert("freeroam".into(), json!(true));
    m.insert("sittings".into(), json!([]));
    m.insert("events".into(), json!([]));
    save_meta(&t, &m).or500()?;
    let n = targets.iter().filter(|x| !x.trim().is_empty()).count();
    journal_insert(
        &t,
        &format!(
            "## {} · terminal\n- Did: freeroam session created ({n} target{} named; every host in scope, no approvals, AGENTS.md §13)\n- Next: go — e.g. `recon-active.sh {name}`, a hunter, or req/fetcherandcleaner straight at a box\n",
            util::today("%Y-%m-%d"),
            if n == 1 { "" } else { "s" },
        ),
    )
    .or500()?;
    let mut res = Map::new();
    res.insert("name".into(), json!(name));
    res.insert("freeroam".into(), json!(true));
    res.insert("check".into(), verify(&name, None)?);
    if let Value::Object(loc) = location(&name) {
        res.extend(loc);
    }
    Ok(Value::Object(res))
}

/// What req and scope-check read from the session (through bridge.py, so the parsers are the originals).
pub fn bridge(args: &[&str], stdin: Option<&str>) -> R<Value> {
    let script = p().term.join("desktop/bridge.py");
    let mut argv = vec!["python3".to_string(), "-I".into(), script.to_string_lossy().into_owned()];
    argv.extend(args.iter().map(|s| s.to_string()));
    let (rc, out, er) = util::run_cmd(&argv, &p().root, stdin, 60).or500()?;
    if rc != Some(0) {
        return err(500, format!("bridge.py {} failed: {}", args.first().unwrap_or(&""), util::last_chars(er.trim(), 2000)));
    }
    serde_json::from_str(&out).or500()
}

/// Round-trip: does what req / scope-check read match what the human typed?
pub fn verify(name: &str, w: Option<&Wizard>) -> R<Value> {
    let t = tdir(name)?;
    let b = bridge(&["program", &t.to_string_lossy()], None)?;
    let cfg = b.get("cfg").cloned().unwrap_or(json!({}));
    let g = |k: &str| cfg.get(k).cloned().unwrap_or(Value::Null);
    let n_in = b.get("in_rules").and_then(Value::as_i64).unwrap_or(0);
    let mut problems: Vec<String> = Vec::new();
    if let Some(w) = w {
        let mut want = Map::new();
        for h in &w.headers {
            if let Some(c) = pf::hdr_re().captures(&pf::clean_line(h)) {
                want.insert(c[1].to_string(), json!(c[2].to_string()));
            }
        }
        let got = g("headers");
        let same = match got.as_object() {
            Some(o) => o.len() == want.len() && o.iter().all(|(k, v)| want.get(k) == Some(v)),
            None => false,
        };
        if !same {
            problems.push(format!(
                "headers parsed as {}, expected {}",
                util::py_repr_value(&got),
                util::py_repr_value(&Value::Object(want))
            ));
        }
        let rate = g("rate").as_f64().unwrap_or(0.0);
        if let Some(r) = w.rate_limit.filter(|r| *r != 0.0) {
            if (rate - r).abs() > 1e-9 {
                problems.push(format!("rate parsed as {}", util::py_repr_value(&g("rate"))));
            }
        }
        if g("max_tier") != json!(w.max_tier) || g("evasion") != json!(w.evasion) || g("status") != json!("active") {
            problems.push("tier / evasion / status mismatch".into());
        }
        let typed = w.in_scope.iter().filter(|x| !x.split('#').next().unwrap_or("").trim().is_empty()).count() as i64;
        if n_in != typed {
            problems.push(format!("{} in-scope line(s) could not be parsed", typed - n_in));
        }
        if typed == 0 {
            problems.push("in-scope.txt lists no host yet: add them in SCOP when you have them (until then scope-check refuses every request)".into());
        }
    }
    Ok(json!({"status": g("status"), "max_tier": g("max_tier"), "rate": g("rate"), "rate_source": g("rate_source"),
              "headers": g("headers"), "user_agent": g("user_agent"), "evasion": g("evasion"),
              "in_rules": n_in, "out_rules": b.get("out_rules").cloned().unwrap_or(json!(0)), "problems": problems}))
}

pub fn adopt(name: &str) -> R<Value> {
    tdir(name)?;
    move_to_hunts(name)?;
    let t = p().targets.join(name);
    {
        let _g = meta_lock();
        if !meta_path(&t).exists() {
            let mut m = Map::new();
            m.insert("created".into(), json!(util::mtime_of(&t)));
            m.insert("sittings".into(), json!([]));
            m.insert("events".into(), json!([]));
            save_meta(&t, &m).or500()?;
        }
    }
    Ok(location(name))
}

// ---------- sittings ----------
pub fn open_sitting(name: &str) -> R<Value> {
    let t = tdir(name)?;
    let _g = meta_lock();
    let mut m = load_meta(&t);
    let s = arr(&mut m, "sittings");
    let need = match s.last() {
        None => true,
        Some(last) => truthy(last.get("end").unwrap_or(&Value::Null)),
    };
    if need {
        s.push(json!({"start": now()}));
    }
    let cur = s.last().cloned().unwrap_or(Value::Null);
    if need {
        save_meta(&t, &m).or500()?;
    }
    Ok(cur)
}

pub fn close_sitting(name: &str) -> R<Value> {
    let t = tdir(name)?;
    let _g = meta_lock();
    close_sitting_locked(&t)
}

fn close_sitting_locked(t: &Path) -> R<Value> {
    let mut m = load_meta(t);
    let open = match m.get("sittings").and_then(Value::as_array).and_then(|s| s.last()) {
        Some(last) => !truthy(last.get("end").unwrap_or(&Value::Null)),
        None => false,
    };
    if !open {
        return err(409, "no open sitting");
    }
    let end = now();
    let start = {
        let s = arr(&mut m, "sittings");
        let cur = s.last().unwrap();
        util::num(cur.get("start")).ok_or_else(|| fail(500, "internal error: sitting has no start"))?
    };
    let mut agents: std::collections::BTreeMap<String, i64> = Default::default();
    for line in util::splitlines(&tail_text(&t.join("logs/agent-actions.log"), 8_000_000)) {
        let ts = line.split(" | ").next().unwrap_or("").trim();
        let Some(when) = util::parse_iso_ts(ts) else { continue };
        if when >= start {
            let k = crate::re!(r"agent=([^ |]+)").captures(line).map(|c| c[1].to_string()).unwrap_or_else(|| "?".into());
            *agents.entry(k).or_insert(0) += 1;
        }
    }
    let evs: Vec<String> = m
        .get("events")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|e| util::num(e.get("ts")).map(|x| x >= start).unwrap_or(false))
                .map(|e| py_str(e.get("text").unwrap_or(&Value::Null)))
                .collect()
        })
        .unwrap_or_default();
    let dur = ((end - start) / 60.0) as i64;
    let did = if agents.is_empty() {
        "no target traffic".to_string()
    } else {
        agents.iter().map(|(k, v)| format!("{k} {v} cmd")).collect::<Vec<_>>().join(", ")
    };
    let last30: Vec<&String> = evs.iter().skip(evs.len().saturating_sub(30)).collect();
    let cur = {
        let s = arr(&mut m, "sittings");
        let cur = s.last_mut().unwrap().as_object_mut().ok_or_else(|| fail(500, "internal error: bad sitting"))?;
        cur.insert("end".into(), json!(end));
        cur.insert("summary".into(), json!({"minutes": dur, "commands": agents, "events": last30}));
        Value::Object(cur.clone())
    };
    save_meta(t, &m).or500()?;
    let a = util::local_fmt(start, "%Y-%m-%d");
    let entry = format!(
        "## {a} · sitting {}–{} ({dur} min, terminal)\n- Traffic: {did}\n{}",
        util::local_fmt(start, "%H:%M"),
        util::local_fmt(end, "%H:%M"),
        evs.iter().skip(evs.len().saturating_sub(15)).map(|e| format!("- {e}\n")).collect::<String>()
    );
    journal_insert(t, &entry).or500()?;
    Ok(cur)
}

/// Newest entry first: insert before the first "## " heading.
pub fn journal_insert(t: &Path, entry: &str) -> std::io::Result<()> {
    let j = t.join("notes/journal.md");
    let txt = match fs::read(&j) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(_) => format!("# {} journal\n", util::file_name(t)),
    };
    let entry = entry.trim_end_matches('\n').to_string() + "\n";
    let out = match txt.find("\n## ") {
        None => format!("{}\n\n{}", txt.trim_end_matches('\n'), entry),
        Some(i) => format!("{}{}\n{}", &txt[..i + 1], entry, &txt[i + 1..]),
    };
    if let Some(parent) = j.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&j, out)
}

pub fn journal_add(name: &str, text: &str, who: &str) -> R<()> {
    let t = tdir(name)?;
    let body: Vec<String> = util::splitlines(text.trim())
        .into_iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| if l.starts_with("- ") { l.to_string() } else { format!("- {l}") })
        .collect();
    journal_insert(&t, &format!("## {} · {who}\n{}\n", util::today("%Y-%m-%d %H:%M"), body.join("\n"))).or500()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hitl_names_with_underscores() {
        let c = hitl_fn_re().captures("20261126-154000_zz_two_action_fuzz_api.md").unwrap();
        assert_eq!((&c[1], &c[2], &c[3], &c[4]), ("20261126-154000", "zz_two", "action", "fuzz_api"));
        assert!(hitl_fn_re().captures("notes.md").is_none());
    }

    #[test]
    fn journal_newest_first() {
        let d = std::env::temp_dir().join(format!("hunt-core-test-{}", util::rand_hex(8)));
        fs::create_dir_all(d.join("notes")).unwrap();
        fs::write(d.join("notes/journal.md"), "# x journal\n\n## old\n- a\n").unwrap();
        journal_insert(&d, "## new\n- b\n\n").unwrap();
        assert_eq!(fs::read_to_string(d.join("notes/journal.md")).unwrap(), "# x journal\n\n## new\n- b\n\n## old\n- a\n");
        fs::write(d.join("notes/journal.md"), "# x journal\n").unwrap();
        journal_insert(&d, "## first\n").unwrap();
        assert_eq!(fs::read_to_string(d.join("notes/journal.md")).unwrap(), "# x journal\n\n## first\n");
        fs::remove_dir_all(&d).unwrap();
    }
}
