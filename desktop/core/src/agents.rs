//! Launch Claude Code subagents headless from fixed prompt templates. The human's confirmed click is the
//! explicit request (port of backend/app/agents.py).

use crate::data::{hunt_get, term_py};
use crate::paths::{p, rel_root, tdir};
use crate::sessions::bridge;
use crate::util::{self, py_str};
use crate::{err, jobs, R};
use serde_json::{json, Map, Value};
use std::fs;

pub const AGENTS: &[&str] = &["recon", "mapper", "scanner", "hunter", "validator", "reporter", "monitor"];

fn defaults() -> Map<String, Value> {
    // headless runs can't answer permission prompts. acceptEdits lets agents write notes/candidates; which shell
    // commands they may run, and which files stay locked, comes from agentperms.py (AGNT → Permissions).
    // agent_direct: run the role itself (`claude --agent <role>`), not a session that then launches it.
    match json!({"claude_bin": "claude", "max_turns": 60, "agent_extra_args": ["--permission-mode", "acceptEdits"], "model": "",
                 "agent_direct": true, "max_hunters": 3}) {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

fn c_u64(key: &str, dflt: u64) -> u64 {
    match config().get(key) {
        Some(Value::Number(n)) => n.as_f64().map(|f| if f < 0.0 { 0 } else { f.trunc() as u64 }).unwrap_or(dflt),
        _ => dflt,
    }
}

pub fn config() -> Map<String, Value> {
    let mut c = defaults();
    if let Some(Value::Object(o)) = fs::read_to_string(p().term.join("config.json")).ok().and_then(|s| serde_json::from_str(&s).ok()) {
        c.extend(o);
    }
    c
}

fn claude_bin(c: &Map<String, Value>) -> String {
    py_str(c.get("claude_bin").unwrap_or(&json!("claude")))
}

pub fn classes() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(p().root.join("10-tools/05-vuln-classes"))
        .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// The cost per agent lives in abc.py (one table for the briefing and AGNT). Read once per abc.py version,
/// not on every AGNT refresh (each read starts Python).
pub fn cost_table() -> R<Value> {
    let inputs = [p().root.join("30-automation/scripts/abc.py"), p().term.join("desktop/bridge.py")];
    util::memo("cost", &inputs, || bridge(&["cost"], None))
}

fn hunt_assets(target: &str) -> R<Vec<(String, String)>> {
    let h = hunt_get(target)?;
    Ok(h["rows"]
        .as_array()
        .map(|a| a.iter().map(|r| (py_str(&r["asset"]), py_str(&r["status"]))).collect())
        .unwrap_or_default())
}

pub fn options(target: &str) -> R<Value> {
    let t = tdir(target)?;
    let list = |sub: &str| {
        let mut v: Vec<String> = util::glob(&t, &format!("{sub}/*.md")).iter().map(|f| rel_root(f)).collect();
        v.sort();
        v
    };
    // Every row, by rank (the HUNT tab's numbering). The Status column is free text when an agent wrote it
    // (the HUNT tab shows such rows as "todo"), so only the human's own words close a row: done, dropped.
    let hunt: Vec<Value> = hunt_assets(target)?
        .into_iter()
        .enumerate()
        .filter(|(_, (a, _))| !a.is_empty())
        .map(|(i, (a, s))| {
            let st = s.trim().to_lowercase();
            let st = if ["next", "doing", "done", "dropped"].contains(&st.as_str()) { st } else { "todo".into() };
            json!({"n": i + 1, "asset": a, "status": st})
        })
        .take(100)
        .collect();
    let c = config();
    Ok(json!({"agents": AGENTS, "cost": cost_table()?, "classes": classes(), "candidates": list("findings/candidates"),
              "validated": list("findings/validated"), "hunt": hunt, "claude_found": util::which(&claude_bin(&c)).is_some(),
              "config": c, "last_run": last_run(&t)}))
}

/// The latest agent run on this target, with the commands Claude Code refused in it (AGNT and HOME show them).
pub fn last_run(t: &std::path::Path) -> Value {
    let Ok(text) = fs::read_to_string(t.join("logs/terminal-jobs.jsonl")) else { return Value::Null };
    for line in text.lines().rev() {
        let Ok(Value::Object(j)) = serde_json::from_str::<Value>(line) else { continue };
        if j.get("kind").and_then(Value::as_str) != Some("agent") {
            continue;
        }
        let meta = j.get("meta").cloned().unwrap_or(Value::Null);
        return json!({"id": j.get("id"), "label": j.get("label"), "ended": j.get("ended"), "rc": j.get("rc"),
                      "cost_usd": meta.get("cost_usd"), "refused": meta.get("refused").cloned().unwrap_or(json!([])),
                      "limit": limit_of(t, &j), "session_id": session_of(t, &j)});
    }
    Value::Null
}

/// A finished agent run on this target (logs/terminal-jobs.jsonl), by job id.
fn run_record(t: &std::path::Path, id: &str) -> Option<Map<String, Value>> {
    let text = fs::read_to_string(t.join("logs/terminal-jobs.jsonl")).ok()?;
    text.lines().rev().find_map(|l| match serde_json::from_str::<Value>(l) {
        Ok(Value::Object(j)) if j.get("id").and_then(Value::as_str) == Some(id) && j.get("kind").and_then(Value::as_str) == Some("agent") => Some(j),
        _ => None,
    })
}

/// Where Claude Code keeps its conversations (one folder per working directory).
fn claude_projects() -> std::path::PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) if !d.is_empty() => std::path::PathBuf::from(d).join("projects"),
        _ => std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".claude/projects"),
    }
}

/// The conversation files Claude Code still keeps whose id starts with `prefix`.
fn sessions_like(prefix: &str) -> Vec<String> {
    let mut ids: Vec<String> = fs::read_dir(claude_projects())
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|d| util::glob(&d.path(), &format!("{prefix}*.jsonl")))
        .map(|f| util::stem(&f))
        .filter(|s| crate::re!(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").is_match(s))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The run's saved log (logs/terminal-job_<started>_<label>.log), named the way jobs.rs names it.
fn run_log(t: &std::path::Path, j: &Map<String, Value>) -> Option<String> {
    let started = j.get("started").and_then(Value::as_f64)?;
    let label = j.get("label").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let slug = util::take_chars(&crate::re!(r"[^a-z0-9-]").replace_all(&label, "-"), 40);
    fs::read_to_string(t.join(format!("logs/terminal-job_{}_{slug}.log", util::local_fmt(started, "%Y%m%d-%H%M%S")))).ok()
}

/// The usage-limit message that stopped the run, if one did (meta.limit; older runs: their saved log).
fn limit_of(t: &std::path::Path, j: &Map<String, Value>) -> Option<String> {
    let m = j.get("meta").and_then(|m| m.get("limit")).and_then(Value::as_str).map(String::from);
    m.or_else(|| jobs::limit_line(&run_log(t, j)?))
}

/// The run's Claude conversation, if Claude Code still keeps it: meta.session_id, or for runs from before HUNT saved
/// it, the 8-character prefix its saved log shows ("■ claude session 1a2b3c4d"), when exactly one conversation matches.
fn session_of(t: &std::path::Path, j: &Map<String, Value>) -> Option<String> {
    let sid = j.get("meta").and_then(|m| m.get("session_id")).and_then(Value::as_str).map(String::from);
    let sid = sid.or_else(|| {
        let log = run_log(t, j)?;
        let pre = crate::re!(r"■ claude session ([0-9a-f]{8}) ").captures(&log)?[1].to_string();
        let all = sessions_like(&pre);
        if all.len() == 1 { all.into_iter().next() } else { None }
    })?;
    let ok = crate::re!(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").is_match(&sid);
    (ok && sessions_like(&sid).contains(&sid)).then_some(sid)
}

/// What a continued run is told: the task is already in the conversation; time has passed, so look before acting.
pub fn continue_prompt(target: &str, why: &str) -> String {
    format!("Continue your previous run on {target}: {why}. Time has passed and the human may have acted since, so look at \
             the current state first: 00-hitl/STOP, 00-hitl/HELM.md and 50-targets/{target}/HELM.md, your requests in \
             00-hitl/pending/, approved/ and rejected/, the files you were writing, and 50-targets/{target}/logs/agent-actions.log \
             for what you already sent. Don't redo finished steps or resend logged requests. Then carry on exactly where you \
             left off, and end with the final report you were going to write.")
}

/// AGNT → Continue: resume a finished agent run's own conversation (`claude -p … --resume <session>`), with the same
/// role, the current permissions and a prompt that makes it re-check the state first.
pub fn resume(target: &str, id: &str, confirm: bool, dry_run: bool) -> R<Value> {
    let t = tdir(target)?;
    let Some(rec) = run_record(&t, id) else { return err(404, "no finished agent run with that id on this target") };
    let label = rec.get("label").and_then(Value::as_str).unwrap_or("").to_string();
    let meta = rec.get("meta").cloned().unwrap_or(Value::Null);
    let base = label.trim_end_matches(" (continued)");
    let (agent, cls) = match (meta.get("agent").and_then(Value::as_str), meta.get("cls").and_then(Value::as_str)) {
        (Some(a), c) => (a.to_string(), c.unwrap_or("").to_string()),
        _ => base.split_once(' ').map(|(a, c)| (a.to_string(), c.to_string())).unwrap_or((base.to_string(), String::new())),
    };
    if !AGENTS.contains(&agent.as_str()) {
        return err(400, format!("can't tell which agent run {id} was"));
    }
    let Some(sid) = session_of(&t, &rec) else {
        return err(409, "Claude Code no longer keeps that run's conversation (or HUNT never saw its id): launch a new run instead");
    };
    let why = match (limit_of(&t, &rec).as_deref(), rec.get("rc").and_then(Value::as_i64)) {
        (Some(l), _) => format!("it stopped because the human's usage limit ran out (\"{l}\")"),
        (None, Some(0)) => "it ended, and the human asked you to keep going".to_string(),
        (None, rc) => format!("it stopped before the end (rc={})", rc.map(|r| r.to_string()).unwrap_or_else(|| "?".into())),
    };
    let prompt = continue_prompt(target, &why);
    let mut argv = argv_for(target, &agent, &prompt)?;
    argv.push("--resume".into());
    argv.push(sid.clone());
    let cost = cost_table()?.get(agent.as_str()).cloned().unwrap_or(json!("?"));
    if dry_run || !confirm {
        let perms = permissions()?;
        return Ok(json!({"dry_run": true, "prompt": prompt, "argv": argv, "cost": cost, "cwd": p().root.to_string_lossy(),
                         "allow": perms.get("allow"), "rules": perms.get("rules"), "session_id": sid, "label": label}));
    }
    if util::which(&argv[0]).is_none() {
        return err(500, format!("{} not found on PATH", argv[0]));
    }
    let mut m = Map::new();
    m.insert("prompt".into(), json!(prompt));
    m.insert("cost_class".into(), cost);
    m.insert("agent".into(), json!(agent));
    m.insert("cls".into(), json!(cls));
    m.insert("resumed_from".into(), json!(id));
    m.insert("session_id".into(), json!(sid));
    if agent == "hunter" {
        m.insert("group".into(), json!("hunter"));
        m.insert("parallel".into(), json!(c_u64("max_hunters", 3).clamp(1, 10)));
    }
    let who = if agent == "hunter" && !cls.is_empty() { format!("hunter-{cls}") } else { agent.clone() };
    let j = jobs::start(target, "agent", &format!("{base} (continued)"), argv, vec![("REQ_AGENT".into(), who)], m)?;
    Ok(json!({"job": j.public(), "prompt": prompt}))
}

fn hunts_arg() -> String {
    p().hunts.to_string_lossy().into_owned()
}

/// AGNT → Permissions: the list agents may run without asking, each entry checked, and what's always locked.
pub fn permissions() -> R<Value> {
    term_py("agentperms.py", &["show", "--hunts", &hunts_arg()], None)
}

pub fn permissions_put(body: &Value) -> R<Value> {
    term_py("agentperms.py", &["set", "--hunts", &hunts_arg()], Some(&body.to_string()))
}

/// What agents are waiting on right now (permbridge.py's questions), with the job's label when HUNT knows it.
pub fn asks() -> R<Value> {
    let mut r = term_py("agentperms.py", &["asks"], None)?;
    let all = jobs::listing(None);
    if let Some(Value::Array(a)) = r.get_mut("asks") {
        for q in a.iter_mut() {
            let id = q["job"].as_str().unwrap_or("").to_string();
            if let Some(j) = all.as_array().and_then(|l| l.iter().find(|j| !id.is_empty() && j["id"] == id.as_str())) {
                q["label"] = j["label"].clone();
                if q["target"].as_str().unwrap_or("").is_empty() {
                    q["target"] = j["target"].clone();
                }
            }
        }
    }
    Ok(r)
}

/// The human's answer to one ask (once | always | deny, + a note for the agent). Recorded in the session's events.
pub fn answer(id: &str, body: &Value) -> R<Value> {
    let Value::Object(mut m) = body.clone() else { return err(400, "send a JSON object") };
    m.insert("id".into(), json!(id));
    let r = term_py("agentperms.py", &["answer", "--hunts", &hunts_arg()], Some(&Value::Object(m).to_string()))?;
    let t = r["target"].as_str().unwrap_or("");
    if !t.is_empty() && tdir(t).is_ok() {
        crate::sessions::event(t, r["event"].as_str().unwrap_or(""));
    }
    Ok(r)
}

/// The fixed prompt, plus the HELM sentence every run gets (the steering is in the files, never in the prompt).
pub fn prompt_for(target: &str, agent: &str, cls: &str, file: &str, asset: &str) -> R<String> {
    prompt_with(target, agent, cls, "", file, asset)
}

/// `cls` is a class folder, "auto" (the hunter picks the most logical class) or "custom" (`text` is the human's own words)
pub fn prompt_with(target: &str, agent: &str, cls: &str, text: &str, file: &str, asset: &str) -> R<String> {
    let base = base_prompt(target, agent, cls, text, file, asset)?;
    let helm = format!("{base}. HELM first: read 00-hitl/HELM.md and 50-targets/{target}/HELM.md (missing or empty = skip)");
    Ok(if is_freeroam(target) { format!("{helm}. {FREEROAM_NOTE}") } else { helm })
}

/// What every agent run on a freeroam session is told (AGENTS.md §13). The same sentence as backend/app/agents.py.
pub const FREEROAM_NOTE: &str = "FREEROAM session (AGENTS.md section 13): the human's lab or CTF. Every host is in scope and T2 \
needs no approval: run payload tools and `req --tier T2` directly, with no HITL request. Still pipe hosts through \
scope-check.py (it passes everything except what out-of-scope.txt fences off), keep STOP, req and the action log, and \
stay on the lab: no real users' data, money or third parties";

/// A freeroam session: its program.md carries `| Mode | **freeroam** |` (the FREE key writes it).
pub fn is_freeroam(target: &str) -> bool {
    tdir(target)
        .ok()
        .and_then(|t| fs::read_to_string(t.join("program.md")).ok())
        .is_some_and(|s| crate::re!(r"(?im)^\|\s*Mode\s*\|\s*\**\s*freeroam\b").is_match(&s))
}

/// the human's own words for a custom hunt: one line, no control characters, at most 600 characters
pub fn clean_text(text: &str) -> R<String> {
    let t: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return err(400, "write what the hunter should look for");
    }
    if t.chars().count() > 600 {
        return err(400, "keep what you write under 600 characters");
    }
    Ok(t)
}

fn base_prompt(target: &str, agent: &str, cls: &str, text: &str, file: &str, asset: &str) -> R<String> {
    let t = tdir(target)?;
    match agent {
        "recon" | "mapper" | "scanner" | "monitor" => Ok(format!("run {agent} on {target}")),
        "hunter" => {
            let mut pr = match cls {
                "auto" => format!(
                    "run hunter on {target}, class: pick the most logical bug class for {} yourself (a folder of \
                     10-tools/05-vuln-classes/ or any other class). One class only: name it and say why before you start",
                    if asset.is_empty() { "the top open item of the ranked hunt list" } else { "this hunt-list item" }),
                "custom" => format!("run hunter on {target}, class as the human wrote it: \"{}\"", clean_text(text)?),
                _ if classes().iter().any(|c| c == cls) => format!("run hunter on {target}, class {cls}"),
                _ => return err(400, "pick a vuln class"),
            };
            if !asset.is_empty() {
                if !hunt_assets(target)?.iter().any(|(a, _)| a == asset) {
                    return err(400, "asset must be a row of the hunt list");
                }
                pr += &format!(", focus on hunt-list item: {asset}");
            }
            Ok(pr)
        }
        "validator" | "reporter" => {
            let sub = if agent == "validator" { "findings/candidates" } else { "findings/validated" };
            let base = util::resolve(&t.join(sub));
            let ok = if file.is_empty() {
                None
            } else {
                let f = util::resolve(&p().root.join(file));
                (f.parent() == Some(base.as_path()) && f.is_file()).then_some(f)
            };
            let Some(f) = ok else { return err(400, format!("pick a file from {sub}/")) };
            // validator: ONLY the target and the path. Never the hunter's reasoning (deny agent must not be anchored)
            Ok(format!("run {agent} on {}", rel_root(&t.join(sub).join(util::file_name(&f)))))
        }
        _ => err(400, "unknown agent"),
    }
}

pub fn argv_for(target: &str, agent: &str, prompt: &str) -> R<Vec<String>> {
    let c = config();
    let turns = match c.get("max_turns") {
        Some(Value::Number(n)) => n.as_f64().map(|f| f.trunc() as i64).unwrap_or(60),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(60),
        _ => 60,
    };
    let mut argv = vec![claude_bin(&c), "-p".into(), prompt.into(), "--output-format".into(), "stream-json".into(),
                        "--verbose".into(), "--max-turns".into(), turns.to_string()];
    if let Some(m) = c.get("model").filter(|m| util::truthy(m)) {
        argv.push("--model".into());
        argv.push(py_str(m));
    }
    if c.get("agent_direct").map(util::truthy).unwrap_or(true) && AGENTS.contains(&agent) {
        argv.push("--agent".into());
        argv.push(agent.into());
    }
    // --add-dir, the headless note, --allowedTools …, --disallowedTools … (variadic: keep another flag after them)
    // a freeroam session's run also gets the lab tool list (agentperms.py, AGENTS.md §13)
    let perms = term_py("agentperms.py", &["argv", "--hunts", &hunts_arg(), "--target", target], None)?;
    argv.extend(perms.get("args").and_then(Value::as_array).into_iter().flatten().map(py_str));
    if let Some(Value::Array(a)) = c.get("agent_extra_args") {
        argv.extend(a.iter().map(py_str));
    }
    Ok(argv)
}

pub struct Launch<'a> {
    pub agent: &'a str,
    pub cls: &'a str,
    pub text: &'a str,
    pub file: &'a str,
    pub asset: &'a str,
    pub confirm: bool,
    pub dry_run: bool,
}

pub fn launch(target: &str, l: Launch) -> R<Value> {
    let prompt = prompt_with(target, l.agent, l.cls, l.text, l.file, l.asset)?;
    let argv = argv_for(target, l.agent, &prompt)?;
    let cost = cost_table()?.get(l.agent).cloned().unwrap_or(json!("?"));
    if l.dry_run || !l.confirm {
        let perms = permissions()?;
        return Ok(json!({"dry_run": true, "prompt": prompt, "argv": argv, "cost": cost, "cwd": p().root.to_string_lossy(),
                         "allow": perms.get("allow"), "rules": perms.get("rules")}));
    }
    if util::which(&argv[0]).is_none() {
        return err(500, format!("{} not found on PATH", argv[0]));
    }
    let label = if l.cls.is_empty() { l.agent.to_string() } else { format!("{} {}", l.agent, l.cls) };
    let mut meta = Map::new();
    meta.insert("prompt".into(), json!(prompt));
    meta.insert("cost_class".into(), cost);
    meta.insert("agent".into(), json!(l.agent));
    meta.insert("cls".into(), json!(l.cls));
    if l.agent == "hunter" {
        // hunters may run side by side: req's rate limit is shared across processes, so together they keep the program's rate
        let max = c_u64("max_hunters", 3).clamp(1, 10);
        meta.insert("group".into(), json!("hunter"));
        meta.insert("parallel".into(), json!(max));
    }
    // the role files ask for hunter-<class>: set it here, because Claude Code refuses `REQ_AGENT=… req …` headless
    let who = if l.agent == "hunter" && !l.cls.is_empty() { format!("hunter-{}", l.cls) } else { l.agent.to_string() };
    let j = jobs::start(target, "agent", &label, argv, vec![("REQ_AGENT".into(), who)], meta)?;
    Ok(json!({"job": j.public(), "prompt": prompt}))
}
