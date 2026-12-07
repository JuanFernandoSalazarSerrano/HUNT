//! Whitelisted job runner: pipelines, Claude agents. One job per target at a time. Live output through
//! [`stream`] (port of backend/app/jobs.py).

use crate::paths::{p, tdir};
use crate::sessions::event;
use crate::util::{self, now, py_str, splitlines, truthy};
use crate::{err, fail, R};
use nix::sys::signal::{kill as nix_kill, Signal};
use nix::unistd::Pid;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use tokio::sync::watch;

pub const TUNABLES: &[(&str, &str)] = &[
    ("PROBE_PORTS", r"^[0-9,\-]{1,200}$"),
    ("KATANA_DEPTH", r"^[1-5]$"),
    ("MAX_JS", r"^[0-9]{1,5}$"),
    ("DNS_RATE", r"^[0-9]{1,4}$"),
    ("STEP_TIMEOUT", r"^[0-9]{2,5}$"),
    ("PERMUTE_MAX", r"^[0-9]{1,7}$"),
    // content.sh: the list must also sit in an allowed folder (content.py checks it), and how many targets
    ("FUZZ_WORDLIST", r"^[A-Za-z0-9_./+-]{1,300}$"),
    ("FUZZ_MAX_HOSTS", r"^[0-9]{1,3}$"),
];

const MAX_LINES: usize = 5000;
/// What the reader takes per line: agents' stream-json events can be large and must stay parseable.
const MAX_LINE_BYTES: usize = 32 * 1024 * 1024;
/// What a shown (and kept) output line may hold.
const MAX_SHOWN_BYTES: usize = 16 * 1024;

#[derive(Default)]
struct State {
    ended: Option<f64>,
    rc: Option<i64>,
    pid: Option<i32>,
    lines: VecDeque<(u64, String)>,
    seq: u64,
    meta: Map<String, Value>,
}

pub struct Job {
    pub id: String,
    pub target: String,
    pub kind: String, // pipeline | agent
    pub label: String,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub started: f64,
    /// jobs of the same group may run side by side on one target (hunters); "" = alone
    pub group: String,
    st: Mutex<State>,
    tx: watch::Sender<u64>,
}

impl Job {
    fn st(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn public(&self) -> Value {
        let s = self.st();
        let cmd = self.argv.iter().take(3).cloned().collect::<Vec<_>>().join(" ") + if self.argv.len() > 3 { " …" } else { "" };
        json!({"id": self.id, "target": self.target, "kind": self.kind, "label": self.label, "started": self.started,
               "ended": s.ended, "rc": s.rc, "running": s.ended.is_none(), "lines": s.seq, "meta": s.meta, "cmd": cmd,
               "group": self.group})
    }

    pub fn running(&self) -> bool {
        self.st().ended.is_none()
    }

    fn emit(&self, line: impl Into<String>) {
        let mut line: String = line.into();
        if line.len() > MAX_SHOWN_BYTES {
            // one minified JS / JSON line must not sit in memory (5000 lines kept) and in the screen at full size
            let mut cut = MAX_SHOWN_BYTES;
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            let dropped = line.len() - cut;
            line.truncate(cut);
            line.push_str(&format!(" … [{dropped} more bytes]"));
        }
        let seq = {
            let mut s = self.st();
            s.seq += 1;
            let seq = s.seq;
            s.lines.push_back((seq, line));
            while s.lines.len() > MAX_LINES {
                s.lines.pop_front();
            }
            seq
        };
        self.tx.send_replace(seq);
    }
}

static JOBS: LazyLock<Mutex<HashMap<String, Arc<Job>>>> = LazyLock::new(Default::default);

fn jobs() -> MutexGuard<'static, HashMap<String, Arc<Job>>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn get(id: &str) -> Option<Arc<Job>> {
    jobs().get(id).cloned()
}

pub fn running_count() -> usize {
    jobs().values().filter(|j| j.running()).count()
}

async fn tail_pipeline_logs(job: Arc<Job>, t: PathBuf) {
    // Pipelines print only their summary; the step-by-step progress is in logs/pipeline_<name>_<ts>.log.
    let mut pos: HashMap<PathBuf, u64> = HashMap::new();
    loop {
        for f in util::glob(&t, "logs/pipeline_*.log") {
            let Ok(md) = fs::metadata(&f) else { continue };
            if util::mtime(&md) < job.started - 2.0 {
                continue;
            }
            let at = *pos.get(&f).unwrap_or(&0);
            let size = md.len();
            if size > at {
                let chunk = read_range(&f, at, size);
                pos.insert(f.clone(), size);
                let text = String::from_utf8_lossy(&chunk).into_owned();
                for l in splitlines(&text) {
                    if let Some(rest) = l.strip_prefix(">>>") {
                        job.emit(format!("▶ {}", rest.chars().skip(1).collect::<String>()));
                    } else if !l.trim().is_empty() {
                        job.emit(format!("  {}", util::take_chars(l, 400)));
                    }
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

fn read_range(f: &Path, from: u64, to: u64) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut buf = Vec::new();
    if let Ok(mut fh) = fs::File::open(f) {
        if fh.seek(SeekFrom::Start(from)).is_ok() {
            let _ = fh.take(to - from).read_to_end(&mut buf);
        }
    }
    buf
}

/// Turn `claude -p --output-format stream-json` events into readable lines; record cost.
/// Never fails: an odd line is shown as-is.
pub fn fmt_stream_json(line: &str, meta: &mut Map<String, Value>) -> Vec<String> {
    match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(e)) => fmt_event(&e, meta).unwrap_or_else(|| vec![util::take_chars(line, 2000)]),
        _ => vec![line.to_string()],
    }
}

/// None = the event had an unexpected shape (Python raised and showed the raw line).
fn fmt_event(e: &Map<String, Value>, meta: &mut Map<String, Value>) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let null = Value::Null;
    let g = |k: &str| e.get(k).unwrap_or(&null);
    match g("type").as_str() {
        Some("assistant") => {
            let msg = g("message");
            let content = match msg {
                Value::Object(m) => m.get("content").unwrap_or(&null),
                m if truthy(m) => return None,
                _ => &null,
            };
            let items: Vec<&Value> = match content {
                Value::Array(a) => a.iter().collect(),
                Value::String(_) | Value::Object(_) => vec![],
                c if truthy(c) => return None,
                _ => vec![],
            };
            for c in items {
                let Value::Object(c) = c else { continue };
                match c.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = match c.get("text") {
                            None => "",
                            Some(Value::String(s)) => s.as_str(),
                            Some(_) => return None,
                        };
                        if !text.trim().is_empty() {
                            note_limit(text, meta);
                            out.extend(splitlines(text.trim_end()).into_iter().map(String::from));
                        }
                    }
                    Some("tool_use") => {
                        let empty = Map::new();
                        let inp = c.get("input").and_then(Value::as_object).unwrap_or(&empty);
                        let s = ["command", "file_path", "pattern", "description"]
                            .iter()
                            .filter_map(|k| inp.get(*k))
                            .find(|v| truthy(v))
                            .map(py_str)
                            .unwrap_or_default();
                        out.push(format!("→ {}: {}", py_str(c.get("name").unwrap_or(&null)), util::take_chars(&s, 200)));
                    }
                    _ => {}
                }
            }
        }
        Some("result") => {
            let cost = util::num(e.get("total_cost_usd"));
            meta.insert("cost_usd".into(), json!(cost));
            meta.insert("turns".into(), g("num_turns").clone());
            meta.insert("usage".into(), g("usage").clone());
            meta.insert("result_subtype".into(), g("subtype").clone());
            out.push(format!("■ result: {} · turns {} · ${:.4}", py_str(g("subtype")), py_str(g("num_turns")), cost.unwrap_or(0.0)));
            if truthy(g("result")) {
                note_limit(&py_str(g("result")), meta);
                out.push(String::new());
                out.extend(splitlines(&py_str(g("result"))).into_iter().map(String::from));
            }
            if let Some(Value::Array(d)) = e.get("permission_denials") {
                out.extend(refusals(d, meta));
            }
        }
        Some("user") => {
            let items = match g("message").get("content") {
                Some(Value::Array(a)) => a.as_slice(),
                _ => &[],
            };
            for c in items {
                let Value::Object(c) = c else { continue };
                if c.get("type").and_then(Value::as_str) != Some("tool_result") || c.get("is_error") != Some(&Value::Bool(true)) {
                    continue;
                }
                let text = match c.get("content") {
                    Some(Value::String(t)) => t.clone(),
                    Some(Value::Array(a)) => a.iter().filter_map(|x| x.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" "),
                    _ => String::new(),
                };
                if is_refusal(&text) {
                    out.push("  ✗ refused: you said no, nobody answered in time, or a locked file".into());
                }
            }
        }
        Some("system") if g("subtype").as_str() == Some("init") => {
            let sid = py_str(util::or(e.get("session_id"), &json!("")));
            if !sid.is_empty() {
                meta.insert("session_id".into(), json!(sid)); // AGNT → Continue resumes this conversation
            }
            let model = e.get("model").map(py_str).unwrap_or_else(|| "?".into());
            out.push(format!("■ claude session {} · model {model}", util::take_chars(&sid, 8)));
        }
        _ => {}
    }
    Some(out)
}

/// Claude Code's words when the human's plan ran out ("You've hit your 5-hour limit · resets 7:20pm (…)"): kept as
/// meta.limit, so the run shows as stopped by the limit, with AGNT's Continue, not as an ordinary failure.
pub fn limit_line(text: &str) -> Option<String> {
    // a line that starts with it, so an agent quoting a target's "you have reached your request limit" mid-sentence doesn't count
    let re = crate::re!(r"(?i)^(?:you've|you have) (?:hit|reached) your [^\n]{0,60}limit|^claude(?: ai)? usage limit reached|^(?:you're|you are) out of (?:extra )?usage");
    text.lines().map(str::trim).find(|l| re.is_match(l)).map(|l| util::take_chars(l, 200))
}

fn note_limit(text: &str, meta: &mut Map<String, Value>) {
    if !meta.contains_key("limit") {
        if let Some(l) = limit_line(text) {
            meta.insert("limit".into(), json!(l));
        }
    }
}

/// Claude Code's words when a permission rule (or the lack of one) stopped a tool call.
pub fn is_refusal(text: &str) -> bool {
    ["requires approval", "require approval", "has been denied", "denied by your permission settings", "requested permissions"]
        .iter()
        .any(|k| text.contains(k))
}

/// The result event's permission_denials → meta.refused (deduplicated, capped) + the lines that say so.
fn refusals(d: &[Value], meta: &mut Map<String, Value>) -> Vec<String> {
    let mut list: Vec<Value> = meta.get("refused").and_then(Value::as_array).cloned().unwrap_or_default();
    for x in d {
        let id = x.get("tool_use_id").map(py_str).unwrap_or_default();
        if !id.is_empty() && list.iter().any(|y| y.get("id").map(py_str) == Some(id.clone())) {
            continue;
        }
        if list.len() >= 50 {
            break;
        }
        let inp = x.get("tool_input");
        let what = ["command", "file_path", "path", "url", "pattern"]
            .iter()
            .find_map(|k| inp.and_then(|i| i.get(*k)).filter(|v| truthy(v)).map(py_str))
            .unwrap_or_default();
        list.push(json!({"id": id, "tool": x.get("tool_name").map(py_str).unwrap_or_default(), "what": util::take_chars(&what, 300)}));
    }
    if list.is_empty() {
        return vec![];
    }
    let n = list.len();
    let mut out = vec![String::new(), format!(
        "■ {n} {} refused (you said no, nobody answered in time, or a locked file), so the result is incomplete, not \"nothing found\".",
        if n == 1 { "command was" } else { "commands were" }
    )];
    for x in list.iter().take(12) {
        out.push(format!("  ✗ {}: {}", py_str(&x["tool"]), py_str(&x["what"])));
    }
    if n > 12 {
        out.push(format!("  … and {} more (AGNT lists them all)", n - 12));
    }
    out.push("  Allow what's safe in AGNT → Permissions, then run the agent again.".into());
    meta.insert("refused".into(), Value::Array(list));
    out
}

fn meaning(rc: i64) -> &'static str {
    match rc {
        0 => "ok",
        2 => "refused (see summary)",
        3 => "STOP active: halted",
        124 => "timed out",
        -15 | -9 => "killed",
        _ => "",
    }
}

async fn run(job: Arc<Job>) {
    let t = p().targets.join(&job.target);
    let mut tail = None;
    let rc: i64 = match spawn(&job) {
        Err(e) => {
            job.emit(format!("■ failed to run: {e}"));
            -1
        }
        Ok((mut child, lines)) => {
            let pid = child.id().map(|x| x as i32);
            job.st().pid = pid;
            job.emit(format!("■ started {} (pid {})", job.label, pid.map(|x| x.to_string()).unwrap_or_else(|| "?".into())));
            if job.kind == "pipeline" {
                tail = Some(tokio::spawn(tail_pipeline_logs(job.clone(), t.clone())));
            }
            let mut lines = lines;
            while let Some(raw) = lines.recv().await {
                let mut line = String::from_utf8_lossy(&raw).into_owned();
                while line.ends_with('\n') {
                    line.pop();
                }
                if job.kind == "agent" {
                    let out = {
                        let mut s = job.st();
                        fmt_stream_json(&line, &mut s.meta)
                    };
                    for l in out {
                        job.emit(l);
                    }
                } else {
                    job.emit(line);
                }
            }
            match child.wait().await {
                Ok(st) => {
                    use std::os::unix::process::ExitStatusExt;
                    st.code().map(|c| c as i64).or_else(|| st.signal().map(|s| -(s as i64))).unwrap_or(-1)
                }
                Err(e) => {
                    job.emit(format!("■ failed to run: {e}"));
                    if let Some(pid) = pid {
                        signal_tree(pid, Signal::SIGKILL); // don't leave an untracked process behind
                    }
                    -1
                }
            }
        }
    };
    job.st().rc = Some(rc);
    if let Some(tail) = tail {
        // one more pass over the step log, then stop tailing
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        tail.abort();
    }
    let end = now();
    let limit = job.st().meta.get("limit").map(py_str);
    if let Some(l) = &limit {
        job.emit(format!("■ stopped by your usage limit ({l}). Once it resets, press Continue in AGNT: the agent resumes \
                          this same conversation and looks at the current state first."));
    }
    job.emit(format!("■ finished rc={rc} {} · {}s", meaning(rc), (end - job.started) as i64));
    // only now: a viewer's stream ends once the job has ended AND it has every line, the last one included
    {
        let mut s = job.st();
        s.ended = Some(end);
        let seq = s.seq;
        drop(s);
        job.tx.send_replace(seq);
    }
    let mut rec = match job.public() {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    rec.shift_remove("running");
    rec.insert("argv".into(), json!(job.argv));
    let all: String = job.st().lines.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("\n") + "\n";
    let _ = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(t.join("logs/terminal-jobs.jsonl"))
        .and_then(|mut f| f.write_all((util::py_dumps(&Value::Object(rec), None) + "\n").as_bytes()));
    let slug: String = util::take_chars(&crate::re!(r"[^a-z0-9-]").replace_all(&job.label.to_lowercase(), "-"), 40);
    let _ = fs::write(t.join(format!("logs/terminal-job_{}_{slug}.log", util::local_fmt(job.started, "%Y%m%d-%H%M%S"))), all);
    let cost = util::num(job.st().meta.get("cost_usd")).map(|c| format!(" (${c:.3})")).unwrap_or_default();
    let refused = job.st().meta.get("refused").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let refused = if refused > 0 { format!(" · {refused} refused") } else { String::new() };
    let lim = if job.st().meta.contains_key("limit") { " · usage limit" } else { "" };
    event(&job.target, &format!("{} {} finished rc={rc}{cost}{refused}{lim}", job.kind, job.label));
}

type Spawned = (tokio::process::Child, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>);

fn spawn(job: &Job) -> std::io::Result<Spawned> {
    let (reader, writer) = std::io::pipe()?;
    let mut cmd = tokio::process::Command::new(&job.argv[0]);
    cmd.args(&job.argv[1..])
        .current_dir(&p().root)
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .kill_on_drop(false);
    for (k, v) in &job.env {
        cmd.env(k, v);
    }
    if job.kind == "agent" {
        // a nested Claude Code env (terminal started from inside Claude Code) confuses `claude -p`
        for (k, _) in std::env::vars_os() {
            let ks = k.to_string_lossy();
            if ks == "CLAUDECODE" || ks.starts_with("CLAUDE_CODE_") {
                cmd.env_remove(&k);
            }
        }
        // permbridge.py (the live permission asks) tells HUNT which job is asking; the MCP call waits for the human
        cmd.env("HUNT_JOB", &job.id).env("HUNT_TARGET", &job.target).env("MCP_TOOL_TIMEOUT", "3700000");
    }
    // own session + process group (start_new_session=True): Ctrl-C / SIGHUP of the app don't reach the job
    unsafe {
        cmd.pre_exec(|| nix::unistd::setsid().map(|_| ()).map_err(std::io::Error::from));
    }
    let child = cmd.spawn()?;
    drop(cmd); // closes our copies of the pipe's write end, so EOF arrives when the job's processes exit
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let mut r = BufReader::with_capacity(64 * 1024, reader);
        loop {
            let mut buf = Vec::new();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    buf.truncate(MAX_LINE_BYTES);
                    if tx.send(buf).is_err() {
                        break;
                    }
                }
            }
        }
    });
    Ok((child, rx))
}

pub fn start(target: &str, kind: &str, label: &str, argv: Vec<String>, env: Vec<(String, String)>, meta: Map<String, Value>) -> R<Arc<Job>> {
    tdir(target)?;
    if p().stop.exists() {
        return err(423, "00-hitl/STOP exists: active work is halted. Release STOP first.");
    }
    let rt = tokio::runtime::Handle::try_current().map_err(|_| fail(500, "internal error: no async runtime"))?;
    let (tx, _) = watch::channel(0u64);
    // meta "group" + "parallel": up to that many jobs of the group together, never next to another kind of job
    let group = meta.get("group").and_then(Value::as_str).unwrap_or("").to_string();
    let parallel = meta.get("parallel").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
    let job = Arc::new(Job {
        id: util::rand_hex(10),
        target: target.into(),
        kind: kind.into(),
        label: label.into(),
        argv,
        env,
        started: now(),
        group: group.clone(),
        st: Mutex::new(State { meta, ..Default::default() }),
        tx,
    });
    {
        let mut all = jobs();
        let busy: Vec<&Arc<Job>> = all.values().filter(|j| j.target == target && j.running()).collect();
        if let Some(j) = busy.iter().find(|j| group.is_empty() || j.group != group) {
            return err(409, if group.is_empty() || j.group.is_empty() {
                format!("'{}' is still running on {target} (one job per target; only hunters run side by side)", j.label)
            } else {
                format!("'{}' is still running on {target}: {group}s run side by side, but not next to other jobs", j.label)
            });
        }
        if !group.is_empty() && busy.len() >= parallel {
            return err(409, format!("{} {group}s are already running on {target} (max_hunters in 80-terminal/config.json)", busy.len()));
        }
        all.insert(job.id.clone(), job.clone());
        let mut old: Vec<(f64, String)> = all.values().filter_map(|j| j.st().ended.map(|e| (e, j.id.clone()))).collect();
        old.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let drop_n = old.len().saturating_sub(40);
        for (_, id) in old.into_iter().take(drop_n) {
            all.remove(&id);
        }
    }
    rt.spawn(run(job.clone()));
    Ok(job)
}

pub fn start_pipeline(target: &str, name: &str, flags: &[String], tunables: &Map<String, Value>) -> R<Arc<Job>> {
    // listed in 30-automation/pipelines/pipelines.conf (the human's file, read now), valid, and its script exists
    let allowed = crate::pipes::runnable(name)?.flags;
    let bad: Vec<&String> = flags.iter().filter(|f| !allowed.contains(f)).collect();
    if !bad.is_empty() {
        let list = bad.iter().map(|b| util::py_repr(b)).collect::<Vec<_>>().join(", ");
        return err(400, format!("flags not allowed for {name}: [{list}]"));
    }
    let mut env = Vec::new();
    for (k, v) in tunables {
        let v = py_str(v).trim().to_string();
        if v.is_empty() {
            continue;
        }
        let ok = TUNABLES.iter().find(|(n, _)| n == k).map(|(_, re)| regex::Regex::new(re).map(|r| r.is_match(&v)).unwrap_or(false));
        if ok != Some(true) {
            return err(400, format!("bad tunable {k}={}", util::py_repr(&v)));
        }
        env.push((k.clone(), v));
    }
    let mut argv = vec!["bash".to_string(), crate::pipes::script(name).to_string_lossy().into_owned(), target.into()];
    argv.extend(flags.iter().cloned());
    let label = std::iter::once(name.to_string()).chain(flags.iter().cloned()).collect::<Vec<_>>().join(" ");
    start(target, "pipeline", &label, argv, env, Map::new())
}

/// All child processes, recursively. Needed because `timeout` (used by the pipelines) moves its child
/// into a new process group, so killing our group alone would leave nuclei/httpx running.
pub fn descendants(pid: i32) -> Vec<i32> {
    let mut kids: HashMap<i32, Vec<i32>> = HashMap::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for d in rd.flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            let Ok(cpid) = name.parse::<i32>() else { continue };
            let Ok(stat) = fs::read_to_string(d.path().join("stat")) else { continue };
            let Some((_, rest)) = stat.rsplit_once(')') else { continue };
            let Some(ppid) = rest.split_whitespace().nth(1).and_then(|x| x.parse::<i32>().ok()) else { continue };
            kids.entry(ppid).or_default().push(cpid);
        }
    }
    let mut out = Vec::new();
    let mut todo = vec![pid];
    while let Some(x) = todo.pop() {
        for c in kids.get(&x).cloned().unwrap_or_default() {
            out.push(c);
            todo.push(c);
        }
    }
    out
}

pub fn signal_tree(pid: i32, sig: Signal) {
    let mut all = vec![pid];
    all.extend(descendants(pid));
    for x in all {
        let _ = nix_kill(Pid::from_raw(x), sig);
    }
}

fn terminate(job: &Arc<Job>, why: &str) {
    let Some(pid) = job.st().pid else { return };
    let n = descendants(pid).len();
    signal_tree(pid, Signal::SIGTERM);
    job.emit(format!("■ {why}: SIGTERM to {} process(es)", 1 + n));
    let j = job.clone();
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            if j.running() {
                j.emit("■ still alive after SIGTERM: SIGKILL");
                signal_tree(pid, Signal::SIGKILL);
            }
        });
    }
}

pub fn kill(job_id: &str) -> R<Value> {
    match get(job_id) {
        Some(j) if j.running() && j.st().pid.is_some() => {
            terminate(&j, "kill requested");
            Ok(json!({"ok": true}))
        }
        _ => err(404, "no running job with that id"),
    }
}

/// SIGTERM (then SIGKILL after 5 s) to every running job. `why` goes into each job's output.
pub fn kill_all(why: &str) -> usize {
    let all: Vec<Arc<Job>> = jobs().values().cloned().collect();
    let mut n = 0;
    for j in all {
        if j.running() && j.st().pid.is_some() {
            terminate(&j, why);
            n += 1;
        }
    }
    n
}

pub fn listing(target: Option<&str>) -> Value {
    let mut all: Vec<Arc<Job>> = jobs().values().cloned().collect();
    all.sort_by(|a, b| b.started.partial_cmp(&a.started).unwrap_or(std::cmp::Ordering::Equal));
    let t = target.filter(|t| !t.is_empty());
    Value::Array(all.iter().filter(|j| t.is_none_or(|t| j.target == t)).map(|j| j.public()).collect())
}

pub enum StreamMsg {
    Line(u64, String),
    End(Value),
    Gone,
}

/// Every line after `since`, live, then End once the job has finished (the "finished" line is always sent
/// first). Stops early when `sink` returns false. Drop the future to cancel it.
pub async fn stream(job_id: &str, since: u64, mut sink: impl FnMut(StreamMsg) -> bool) {
    let Some(job) = get(job_id) else {
        sink(StreamMsg::Gone);
        return;
    };
    let mut rx = job.tx.subscribe();
    let mut last = since;
    loop {
        rx.borrow_and_update();
        let (batch, ended) = {
            let s = job.st();
            (s.lines.iter().filter(|(n, _)| *n > last).cloned().collect::<Vec<_>>(), s.ended.is_some())
        };
        let had = !batch.is_empty();
        for (n, l) in batch {
            if !sink(StreamMsg::Line(n, l)) {
                return;
            }
            last = n;
        }
        if ended && !had {
            sink(StreamMsg::End(job.public()));
            return;
        }
        if !had && rx.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_json_lines() {
        let mut m = Map::new();
        assert_eq!(fmt_stream_json("plain text", &mut m), vec!["plain text"]);
        assert_eq!(fmt_stream_json("[1]", &mut m), vec!["[1]"]);
        let a = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hi\nthere \n"},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#;
        assert_eq!(fmt_stream_json(a, &mut m), vec!["hi", "there", "→ Bash: ls"]);
        // the human's plan ran out: meta.limit (first line only), and the init event's session id for AGNT's Continue
        let mut lm = Map::new();
        fmt_stream_json(r#"{"type":"system","subtype":"init","session_id":"11111111-2222-4333-8444-555555555555","model":"m"}"#, &mut lm);
        fmt_stream_json(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ok\nYou've hit your 5-hour limit · resets 7:20pm (America/New_York)"}]}}"#, &mut lm);
        fmt_stream_json(r#"{"type":"result","subtype":"success","result":"Claude AI usage limit reached|1700000000"}"#, &mut lm);
        assert_eq!(lm["limit"], "You've hit your 5-hour limit · resets 7:20pm (America/New_York)");
        assert_eq!(lm["session_id"], "11111111-2222-4333-8444-555555555555");
        assert_eq!(limit_line("Claude AI usage limit reached|1700000000").as_deref(), Some("Claude AI usage limit reached|1700000000"));
        assert_eq!(limit_line("the rate limit of the program is 5/s"), None);
        assert_eq!(limit_line("The API answered: you have reached your request limit"), None);
        let r = r#"{"type":"result","subtype":"success","num_turns":3,"total_cost_usd":0.25,"result":"done"}"#;
        assert_eq!(fmt_stream_json(r, &mut m), vec!["■ result: success · turns 3 · $0.2500", "", "done"]);
        assert_eq!(m.get("cost_usd"), Some(&json!(0.25)));
        let bad = r#"{"type":"assistant","message":"oops"}"#;
        assert_eq!(fmt_stream_json(bad, &mut m), vec![bad]);
        let s = r#"{"type":"system","subtype":"init","session_id":"abcdef1234","model":"m"}"#;
        assert_eq!(fmt_stream_json(s, &mut m), vec!["■ claude session abcdef12 · model m"]);
        let r2 = r#"{"type":"result","total_cost_usd":"x"}"#;
        assert_eq!(fmt_stream_json(r2, &mut m), vec!["■ result: None · turns None · $0.0000"]);
    }

    #[test]
    fn stream_json_refusals() {
        let mut m = Map::new();
        // live: a refused tool call (string or list content); an ordinary tool error says nothing extra
        let u = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"This command requires approval"}]}}"#;
        assert_eq!(fmt_stream_json(u, &mut m), vec!["  ✗ refused: you said no, nobody answered in time, or a locked file"]);
        let u2 = r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":[{"type":"text","text":"Permission to use Bash with command x has been denied."}]}]}}"#;
        assert_eq!(fmt_stream_json(u2, &mut m).len(), 1);
        let u3 = r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"exit 1"},{"type":"tool_result","is_error":false,"content":"requires approval"}]}}"#;
        assert!(fmt_stream_json(u3, &mut m).is_empty());
        // end: permission_denials → meta.refused, deduplicated across result events, capped, counted
        let r = r#"{"type":"result","subtype":"success","num_turns":2,"total_cost_usd":0.1,"result":"done","permission_denials":[
            {"tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"req info acme"}},
            {"tool_name":"Write","tool_use_id":"t2","tool_input":{"file_path":"/w/00-hitl/approved/x.md"}}]}"#;
        let out = fmt_stream_json(&r.replace('\n', ""), &mut m);
        assert_eq!(out[3], "");
        assert_eq!(out[4], "■ 2 commands were refused (you said no, nobody answered in time, or a locked file), so the result is incomplete, not \"nothing found\".");
        assert_eq!(out[5], "  ✗ Bash: req info acme");
        assert_eq!(out[6], "  ✗ Write: /w/00-hitl/approved/x.md");
        let again = r#"{"type":"result","permission_denials":[{"tool_name":"Bash","tool_use_id":"t1","tool_input":{"command":"req info acme"}},{"tool_name":"Bash","tool_use_id":"t3","tool_input":{"command":"curl x"}}]}"#;
        fmt_stream_json(again, &mut m);
        assert_eq!(m["refused"].as_array().map(Vec::len), Some(3));
        let many: Vec<Value> = (0..80).map(|i| json!({"tool_name":"Bash","tool_use_id":format!("m{i}"),"tool_input":{"command":"x".repeat(400)}})).collect();
        let out = fmt_stream_json(&json!({"type":"result","permission_denials":many}).to_string(), &mut m);
        assert_eq!(m["refused"].as_array().map(Vec::len), Some(50));
        assert_eq!(m["refused"][49]["what"].as_str().map(|s| s.chars().count()), Some(300));
        assert!(out.iter().any(|l| l == "  … and 38 more (AGNT lists them all)"));
        assert!(!fmt_stream_json(r#"{"type":"result","permission_denials":[]}"#, &mut Map::new()).iter().any(|l| l.contains("refused")));
    }
}
