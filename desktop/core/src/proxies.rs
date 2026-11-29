//! PRXY tab: the helper proxies and the OOB listener, plus the Burp / Caido status.
//!
//! A proxy is a tool folder under 10-tools/06-proxy/ or 10-tools/07-oob-callbacks/ with run.sh, TOOL.md and
//! proxy.json. HUNT starts only what a proxy.json declares (never a typed command), with only the options it
//! declares, detached in its own session. Proxies are human infrastructure: agents never start or stop them,
//! STOP leaves them up, and closing the window stops the ones HUNT started. Burp and Caido are apps, not tools:
//! HUNT only watches them (80-terminal/config.json → watch_apps).

use crate::jobs::{descendants, signal_tree};
use crate::paths::{p, rel_root};
use crate::util::{self, now};
use crate::{err, fail, Or500, R};
use nix::sys::signal::Signal;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, MutexGuard};

const DIRS: [&str; 2] = ["10-tools/06-proxy", "10-tools/07-oob-callbacks"];
const SKIP: [&str; 6] = ["venv", ".venv", "node_modules", ".git", "__pycache__", "data"];
const GRACE_S: u64 = 5; // between the stop signal and SIGKILL, like jobs
const STARTUP_S: f64 = 20.0; // how long a proxy may take to open its port before PRXY says it isn't listening
/// Env names an option may never set, whatever a proxy.json says (they change what runs, not how).
const DENY_ENV: [&str; 9] = ["PATH", "HOME", "SHELL", "IFS", "ENV", "BASH_ENV", "CDPATH", "PS4", "PROMPT_COMMAND"];

#[derive(Clone)]
struct Opt {
    env: String,
    label: String,
    default: String,
    help: String,
    choices: Vec<String>,
}

#[derive(Clone)]
struct Show {
    label: String,
    re: regex::Regex,
    pick: String,
    copy: bool,
}

#[derive(Clone)]
struct Manifest {
    file: PathBuf,
    dir: PathBuf,
    name: String,
    title: String,
    kind: String,
    purpose: String,
    run: Option<PathBuf>,
    listen: Option<String>,
    port: Option<u16>,
    stop_signal: Signal,
    options: Vec<Opt>,
    show: Vec<Show>,
    setup: Vec<String>,
    problems: Vec<String>,
}

/// start / stop / sweep run one at a time (the reaper threads and the feed thread take it too)
static LOCK: Mutex<()> = Mutex::new(());
/// proxies HUNT asked to stop: their exit is "stopped", any other exit is "died"
static STOPPING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// pids this window spawned: a reaper thread waits on each, so sweep() leaves them alone
static OURS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn rundir() -> PathBuf {
    p().term.join(".run/proxies")
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

// ---------------------------------------------------------------- manifests

fn find_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut kids: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    kids.sort();
    for k in kids {
        let name = util::file_name(&k);
        let Ok(md) = fs::symlink_metadata(&k) else { continue };
        if md.is_file() && name == "proxy.json" {
            out.push(k);
        } else if md.is_dir() && depth > 0 && !SKIP.contains(&name.as_str()) && !name.starts_with('.') {
            find_files(&k, depth - 1, out);
        }
    }
}

fn parse(file: &Path) -> Manifest {
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut m = Manifest {
        file: file.to_path_buf(),
        dir: dir.clone(),
        name: util::file_name(&dir),
        title: util::file_name(&dir),
        kind: "proxy".into(),
        purpose: String::new(),
        run: None,
        listen: None,
        port: None,
        stop_signal: Signal::SIGTERM,
        options: Vec::new(),
        show: Vec::new(),
        setup: Vec::new(),
        problems: Vec::new(),
    };
    let raw = fs::read(file).unwrap_or_default();
    if raw.len() > 64 * 1024 {
        m.problems.push("proxy.json is over 64 KB".into());
        return m;
    }
    let v: Value = match serde_json::from_slice(&raw) {
        Ok(v @ Value::Object(_)) => v,
        Ok(_) => {
            m.problems.push("proxy.json must be a JSON object".into());
            return m;
        }
        Err(e) => {
            m.problems.push(format!("proxy.json isn't valid JSON: {e}"));
            return m;
        }
    };
    let name = s(&v, "name");
    if crate::re!(r"^[a-z0-9][a-z0-9-]{0,39}$").is_match(&name) {
        m.name = name;
    } else {
        m.problems.push(format!("name {name:?} must be lowercase letters, digits and dashes"));
    }
    m.title = Some(s(&v, "title")).filter(|t| !t.is_empty()).unwrap_or_else(|| m.name.clone());
    m.kind = match s(&v, "kind").as_str() {
        "" | "proxy" => "proxy".into(),
        "oob" => "oob".into(),
        k => {
            m.problems.push(format!("kind {k:?} must be proxy or oob"));
            "proxy".into()
        }
    };
    m.purpose = s(&v, "purpose");
    // run: a file inside this tool folder, nothing else
    let run = s(&v, "run");
    let rp = Path::new(&run);
    if run.is_empty() || rp.is_absolute() || rp.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        m.problems.push(format!("run {run:?} must be a script inside the tool folder, like run.sh"));
    } else {
        let full = dir.join(rp);
        match (full.canonicalize(), dir.canonicalize()) {
            (Ok(f), Ok(d)) if f.starts_with(&d) && f.is_file() => {
                if fs::metadata(&f).map(|md| md.permissions().mode() & 0o111 == 0).unwrap_or(true) {
                    m.problems.push(format!("{run} isn't executable: chmod +x {}", rel_root(&full)));
                }
                m.run = Some(full);
            }
            (Ok(_), Ok(_)) => m.problems.push(format!("{run} isn't a file inside {}", rel_root(&dir))),
            _ => m.problems.push(format!("{run} not found in {}", rel_root(&dir))),
        }
    }
    match v.get("listen") {
        None | Some(Value::Null) => {}
        Some(Value::String(l)) => match l.trim().rsplit_once(':').map(|(h, pt)| (h.trim_matches(['[', ']']).to_string(), pt.parse::<u16>())) {
            Some((h, Ok(pt))) if pt > 0 && !h.is_empty() => {
                m.listen = Some(l.trim().to_string());
                m.port = Some(pt);
            }
            _ => m.problems.push(format!("listen {l:?} must be host:port, like 127.0.0.1:8899")),
        },
        Some(_) => m.problems.push("listen must be \"host:port\" or null".into()),
    }
    m.stop_signal = match s(&v, "stop_signal").to_uppercase().trim_start_matches("SIG") {
        "" | "TERM" => Signal::SIGTERM,
        "INT" => Signal::SIGINT,
        x => {
            m.problems.push(format!("stop_signal {x:?} must be TERM or INT"));
            Signal::SIGTERM
        }
    };
    for o in v.get("options").and_then(Value::as_array).cloned().unwrap_or_default() {
        let env = s(&o, "env");
        let bad_env = !crate::re!(r"^[A-Z][A-Z0-9_]{0,39}$").is_match(&env)
            || DENY_ENV.contains(&env.as_str())
            || ["LD_", "PYTHON", "BASH_", "DYLD_", "GIT_", "HUNT_"].iter().any(|x| env.starts_with(x));
        if bad_env {
            m.problems.push(format!("option env {env:?} isn't allowed (UPPER_CASE, and not PATH, LD_*, PYTHON*...)"));
            continue;
        }
        let choices: Vec<String> = o.get("choices").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let default = s(&o, "default");
        let valid = |x: &str| crate::re!(r"^[A-Za-z0-9._:,/@+-]{0,200}$").is_match(x);
        if choices.iter().any(|c| !valid(c)) || !valid(&default) {
            m.problems.push(format!("option {env}: values may only use letters, digits and ._:,/@+-"));
            continue;
        }
        if !choices.is_empty() && !choices.contains(&default) {
            m.problems.push(format!("option {env}: default {default:?} isn't one of its choices"));
            continue;
        }
        m.options.push(Opt { label: Some(s(&o, "label")).filter(|l| !l.is_empty()).unwrap_or_else(|| env.clone()), env, default, help: s(&o, "help"), choices });
    }
    for x in v.get("show").and_then(Value::as_array).cloned().unwrap_or_default() {
        let pat = s(&x, "regex");
        match regex::RegexBuilder::new(&pat).size_limit(1 << 20).build() {
            Ok(re) => m.show.push(Show {
                label: s(&x, "label"),
                re,
                pick: if s(&x, "pick") == "count" { "count".into() } else { "last".into() },
                copy: x.get("copy").and_then(Value::as_bool).unwrap_or(false),
            }),
            Err(e) => m.problems.push(format!("show {:?}: bad regex: {e}", s(&x, "label"))),
        }
    }
    m.setup = v.get("setup").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    m
}

fn manifests() -> Vec<Manifest> {
    let mut files = Vec::new();
    for d in DIRS {
        find_files(&p().root.join(d), 3, &mut files);
    }
    let mut out: Vec<Manifest> = Vec::new();
    for f in files {
        let mut m = parse(&f);
        if let Some(o) = out.iter().find(|o| o.name == m.name) {
            m.problems.push(format!("name {:?} is also used by {}", m.name, rel_root(&o.file)));
            m.name = format!("{}-{}", m.name, out.len() + 1);
        }
        out.push(m);
    }
    out
}

// ---------------------------------------------------------------- processes and sockets

/// Field 22 of /proc/<pid>/stat (start time in clock ticks): tells a live proxy from a reused pid.
fn start_ticks(pid: i32) -> Option<u64> {
    let st = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = st.rsplit_once(')')?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    if f.first() == Some(&"Z") || f.first() == Some(&"X") {
        return None; // zombie: already dead
    }
    f.get(19)?.parse().ok()
}

fn comm(pid: i32) -> String {
    fs::read_to_string(format!("/proc/{pid}/comm")).map(|x| x.trim().to_string()).unwrap_or_default()
}

fn cmdline(pid: i32) -> Vec<String> {
    fs::read(format!("/proc/{pid}/cmdline"))
        .map(|b| b.split(|c| *c == 0).filter(|x| !x.is_empty()).map(|x| String::from_utf8_lossy(x).into_owned()).collect())
        .unwrap_or_default()
}

#[derive(Clone)]
struct Listener {
    addr: String,
    port: u16,
    all: bool, // 0.0.0.0 or :: (reachable from the network, not just this machine)
    inode: u64,
}

fn hex_ip(h: &str) -> Option<(String, bool)> {
    let words: Vec<u32> = (0..h.len() / 8).map(|i| u32::from_str_radix(&h[i * 8..i * 8 + 8], 16)).collect::<Result<_, _>>().ok()?;
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    match bytes.len() {
        4 => {
            let ip = std::net::Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
            Some((ip.to_string(), ip.is_unspecified()))
        }
        16 => {
            let a: [u8; 16] = bytes.try_into().ok()?;
            let ip = std::net::Ipv6Addr::from(a);
            match ip.to_ipv4_mapped() {
                Some(v4) => Some((v4.to_string(), v4.is_unspecified())),
                None => Some((format!("[{ip}]"), ip.is_unspecified())),
            }
        }
        _ => None,
    }
}

/// Every TCP socket in LISTEN state on this machine (/proc/net/tcp + tcp6).
fn listeners() -> Vec<Listener> {
    let mut out = Vec::new();
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(txt) = fs::read_to_string(f) else { continue };
        for line in txt.lines().skip(1) {
            let c: Vec<&str> = line.split_whitespace().collect();
            if c.len() < 10 || c[3] != "0A" {
                continue;
            }
            let Some((ip, port)) = c[1].split_once(':') else { continue };
            let (Some((addr, all)), Ok(port), Ok(inode)) = (hex_ip(ip), u16::from_str_radix(port, 16), c[9].parse::<u64>()) else { continue };
            out.push(Listener { addr: format!("{addr}:{port}"), port, all, inode });
        }
    }
    out
}

/// socket inode -> owning pid, for the inodes asked about (only processes this user can see).
fn socket_owners(want: &HashSet<u64>, only: Option<&HashSet<i32>>) -> HashMap<u64, i32> {
    let mut out = HashMap::new();
    if want.is_empty() {
        return out;
    }
    let pids: Vec<i32> = match only {
        Some(o) => o.iter().copied().collect(),
        None => fs::read_dir("/proc").map(|rd| rd.flatten().filter_map(|e| e.file_name().to_string_lossy().parse().ok()).collect()).unwrap_or_default(),
    };
    for pid in pids {
        let Ok(rd) = fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
        for e in rd.flatten() {
            let Ok(l) = fs::read_link(e.path()) else { continue };
            let l = l.to_string_lossy();
            if let Some(n) = l.strip_prefix("socket:[").and_then(|x| x.strip_suffix(']')).and_then(|x| x.parse::<u64>().ok()) {
                if want.contains(&n) {
                    out.insert(n, pid);
                }
            }
        }
        if out.len() == want.len() {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------- pid files, events, logs

fn pid_file(name: &str) -> PathBuf {
    rundir().join(format!("{name}.json"))
}

fn read_json(f: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(f).ok()?).ok()
}

/// (pid, start ticks) of a proxy HUNT started, if it's still that process.
fn alive(name: &str) -> Option<(i32, Value)> {
    let rec = read_json(&pid_file(name))?;
    let pid = rec.get("pid")?.as_i64()? as i32;
    let ticks = rec.get("ticks").and_then(Value::as_u64);
    (start_ticks(pid).is_some() && start_ticks(pid) == ticks).then_some((pid, rec))
}

fn event(text: &str) {
    let _ = fs::create_dir_all(rundir());
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(rundir().join("events.jsonl"))
        .and_then(|mut f| f.write_all((json!({"ts": now(), "text": text}).to_string() + "\n").as_bytes()));
}

fn events(n: usize) -> Vec<(f64, String)> {
    let txt = crate::paths::tail_text(&rundir().join("events.jsonl"), 64 * 1024);
    let mut out: Vec<(f64, String)> = txt
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| Some((v.get("ts")?.as_f64()?, v.get("text")?.as_str()?.to_string())))
        .collect();
    let k = out.len().saturating_sub(n);
    out.drain(..k);
    out
}

/// What the ticker tape shows: started / stopped / died, newest last.
pub fn tape_events(n: usize) -> Vec<(f64, String)> {
    events(n)
}

fn log_line(name: &str, text: &str) {
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(rundir().join(format!("{name}.log")))
        .and_then(|mut f| writeln!(f, "=== {} {text} ===", util::local_fmt(now(), "%Y-%m-%d %H:%M:%S")));
}

fn strip_ansi(s: &str) -> String {
    crate::re!(r"\x1b\[[0-9;?]*[ -/]*[@-~]").replace_all(s, "").into_owned()
}

fn read_tail(f: &Path, max: u64) -> String {
    let Ok(mut fh) = fs::File::open(f) else { return String::new() };
    let len = fh.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = fh.seek(SeekFrom::Start(len.saturating_sub(max)));
    let mut b = Vec::new();
    let _ = fh.take(max).read_to_end(&mut b);
    strip_ansi(&String::from_utf8_lossy(&b))
}

// ---------------------------------------------------------------- lifecycle

fn finish(name: &str, pid: i32, status: Option<std::process::ExitStatus>) {
    let _g = lock(&LOCK);
    let same = read_json(&pid_file(name)).and_then(|r| r.get("pid").and_then(Value::as_i64)) == Some(pid as i64);
    if !same {
        return;
    }
    let _ = fs::remove_file(pid_file(name));
    let stopped = lock(&STOPPING).remove(name);
    let (rc, sig) = (status.and_then(|s| s.code()), status.and_then(|s| s.signal()));
    let how = match (rc, sig) {
        (Some(c), _) => format!("exit {c}"),
        (_, Some(s)) => format!("killed by {}", Signal::try_from(s).map(|x| x.as_str().to_string()).unwrap_or(format!("signal {s}"))),
        _ => "exit code unknown: started by an earlier HUNT window".into(),
    };
    let what = if stopped { "stopped" } else { "died" };
    let _ = fs::write(
        rundir().join(format!("{name}.last.json")),
        json!({"ended": now(), "how": what, "detail": how, "pid": pid}).to_string(),
    );
    log_line(name, &format!("{what} ({how})"));
    event(&if stopped { format!("{name} stopped") } else { format!("{name} died ({how})") });
    lock(&OURS).remove(&pid);
}

/// Pid files whose process is gone and that no reaper thread watches (an earlier window started them).
fn sweep() {
    let Ok(rd) = fs::read_dir(rundir()) else { return };
    for e in rd.flatten() {
        let f = e.path();
        let n = util::file_name(&f);
        let Some(name) = n.strip_suffix(".json").filter(|x| !x.ends_with(".last")) else { continue };
        let Some(pid) = read_json(&f).and_then(|r| r.get("pid").and_then(Value::as_i64)).map(|x| x as i32) else { continue };
        if lock(&OURS).contains(&pid) || alive(name).is_some() {
            continue;
        }
        finish(name, pid, None);
    }
}

pub fn start(name: &str, opts: &Map<String, Value>) -> R<Value> {
    let ms = manifests();
    let Some(m) = ms.iter().find(|m| m.name == name) else {
        return err(404, format!("no proxy named {name:?} (PRXY lists the proxy.json files in 10-tools/06-proxy and 10-tools/07-oob-callbacks)"));
    };
    if !m.problems.is_empty() {
        return err(400, format!("{}: fix its proxy.json first: {}", rel_root(&m.file), m.problems.join("; ")));
    }
    let Some(run) = m.run.clone() else { return err(400, "no run script") };
    sweep();
    {
        let _g = lock(&LOCK);
        if let Some((pid, _)) = alive(name) {
            return err(409, format!("{name} is already running (pid {pid})"));
        }
        if let Some(port) = m.port {
            if let Some(l) = listeners().into_iter().find(|l| l.port == port) {
                let who = socket_owners(&HashSet::from([l.inode]), None).get(&l.inode).map(|pid| format!("{} (pid {pid})", comm(*pid))).unwrap_or_else(|| "a process HUNT can't see (another user)".into());
                return err(409, format!("port {port} is already in use by {who}. Stop that first, or it's this proxy started outside HUNT."));
            }
        }
        for k in opts.keys() {
            if !m.options.iter().any(|o| &o.env == k) {
                return err(400, format!("{name} has no option {k}"));
            }
        }
        let mut env = Vec::new();
        let mut used = Map::new();
        for o in &m.options {
            let v = match opts.get(&o.env) {
                None | Some(Value::Null) => o.default.clone(),
                Some(Value::String(x)) => x.trim().to_string(),
                Some(x) => x.to_string(),
            };
            if !o.choices.is_empty() && !o.choices.contains(&v) {
                return err(400, format!("{}: {v:?} isn't one of: {}", o.label, o.choices.join(", ")));
            }
            if !crate::re!(r"^[A-Za-z0-9._:,/@+-]{0,200}$").is_match(&v) {
                return err(400, format!("{}: only letters, digits and ._:,/@+- are allowed", o.label));
            }
            used.insert(o.env.clone(), json!(v));
            env.push((o.env.clone(), v));
        }
        fs::create_dir_all(rundir()).or500()?;
        let log = rundir().join(format!("{name}.log"));
        if log.exists() {
            let _ = fs::rename(&log, rundir().join(format!("{name}.log.1"))); // one previous run kept
        }
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&log).or500()?;
        let desc: String = env.iter().map(|(k, v)| format!(" {k}={v}")).collect();
        let _ = writeln!(f, "=== {} started by HUNT:{desc} {} ===", util::local_fmt(now(), "%Y-%m-%d %H:%M:%S"), rel_root(&run));
        let mut cmd = Command::new(&run);
        cmd.current_dir(&m.dir).stdin(Stdio::null()).stdout(f.try_clone().or500()?).stderr(f);
        for (k, _) in std::env::vars_os() {
            let ks = k.to_string_lossy();
            if ks == "CLAUDECODE" || ks.starts_with("CLAUDE_CODE_") {
                cmd.env_remove(&k);
            }
        }
        for (k, v) in &env {
            cmd.env(k, v);
        }
        // own session: the window's process group, Ctrl-C and SIGHUP don't reach it; PRXY / close stop it
        unsafe {
            cmd.pre_exec(|| nix::unistd::setsid().map(|_| ()).map_err(std::io::Error::from));
        }
        let mut child = cmd.spawn().map_err(|e| fail(500, format!("could not start {}: {e}", rel_root(&run))))?;
        let pid = child.id() as i32;
        lock(&OURS).insert(pid);
        lock(&STOPPING).remove(name);
        let rec = json!({"pid": pid, "ticks": start_ticks(pid), "started": now(), "options": used, "window": std::process::id()});
        if let Err(e) = fs::write(pid_file(name), rec.to_string()) {
            let _ = child.kill();
            return err(500, format!("could not write {}: {e}", rel_root(&pid_file(name))));
        }
        let _ = fs::remove_file(rundir().join(format!("{name}.last.json")));
        let n = name.to_string();
        std::thread::spawn(move || {
            let st = child.wait().ok();
            finish(&n, pid, st);
        });
        event(&format!("{name} started{}", if desc.is_empty() { String::new() } else { format!(" ({})", desc.trim()) }));
    }
    Ok(state())
}

fn signal_stop(name: &str, pid: i32, sig: Signal, why: &str) {
    lock(&STOPPING).insert(name.to_string());
    let n = 1 + descendants(pid).len();
    log_line(name, &format!("{why}: {} to {n} process(es)", sig.as_str()));
    signal_tree(pid, sig);
    let (name, ticks) = (name.to_string(), start_ticks(pid));
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(GRACE_S));
        if ticks.is_some() && start_ticks(pid) == ticks {
            log_line(&name, "still alive after the stop signal: SIGKILL");
            signal_tree(pid, Signal::SIGKILL);
        }
    });
}

pub fn stop(name: &str) -> R<Value> {
    let ms = manifests();
    let sig = ms.iter().find(|m| m.name == name).map(|m| m.stop_signal).unwrap_or(Signal::SIGTERM);
    {
        let _g = lock(&LOCK);
        match alive(name) {
            Some((pid, _)) => signal_stop(name, pid, sig, "stop pressed in PRXY"),
            None => {
                let port = ms.iter().find(|m| m.name == name).and_then(|m| m.port);
                if port.is_some_and(|pt| listeners().iter().any(|l| l.port == pt)) {
                    return err(409, format!("{name} was started outside HUNT: HUNT only stops what it started. Stop it where you started it."));
                }
                return err(409, format!("{name} isn't running"));
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    Ok(state())
}

/// Names of the proxies HUNT started (this window or an earlier one) that are still running.
pub fn started_alive() -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(rundir())
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| util::file_name(&e.path()).strip_suffix(".json").filter(|x| !x.ends_with(".last")).map(str::to_string))
                .filter(|n| alive(n).is_some())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Closing the window: stop every proxy HUNT started (stop signal, then SIGKILL after 5 s). Returns how many.
pub fn stop_all(why: &str) -> usize {
    let sigs: HashMap<String, Signal> = manifests().into_iter().map(|m| (m.name, m.stop_signal)).collect();
    let _g = lock(&LOCK);
    let names = started_alive();
    for n in &names {
        if let Some((pid, _)) = alive(n) {
            signal_stop(n, pid, *sigs.get(n).unwrap_or(&Signal::SIGTERM), why);
        }
    }
    names.len()
}

/// Proxies that are up (HUNT-started and alive, or their port is open): the status bar count.
pub fn up_count() -> usize {
    let ls: HashSet<u16> = listeners().iter().map(|l| l.port).collect();
    manifests().iter().filter(|m| alive(&m.name).is_some() || m.port.is_some_and(|pt| ls.contains(&pt))).count()
}

/// Change-feed key "proxies": listening sockets, HUNT's proxy pids, their logs, the events file, the manifests.
pub fn signature() -> String {
    sweep();
    let mut h: u64 = 0xcbf29ce484222325;
    let mut up = |b: &[u8]| {
        for c in b {
            h ^= *c as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    let mut ls: Vec<String> = listeners().iter().map(|l| format!("{}/{}", l.addr, l.inode)).collect();
    ls.sort();
    up(ls.join(",").as_bytes());
    let stamp = |f: &Path| fs::metadata(f).map(|m| format!("{}:{}", util::mtime(&m), m.len())).unwrap_or_default();
    for m in manifests() {
        up(m.name.as_bytes());
        up(stamp(&m.file).as_bytes());
        up(alive(&m.name).map(|(pid, _)| pid.to_string()).unwrap_or_default().as_bytes());
        up(stamp(&rundir().join(format!("{}.log", m.name))).as_bytes());
    }
    up(stamp(&rundir().join("events.jsonl")).as_bytes());
    up(p().stop.exists().to_string().as_bytes());
    format!("{h:016x}")[..10].to_string()
}

// ---------------------------------------------------------------- state for the tab

fn default_apps() -> Value {
    json!([
        {"name": "Burp Suite", "match": "(?i)burpsuite", "port": 8080, "note": "req's Burp setting (BURP in req.py) is http://127.0.0.1:8080"},
        {"name": "Caido", "match": "(?i)^caido", "port": 8080, "note": ""}
    ])
}

fn apps(ls: &[Listener], skip: &HashSet<i32>) -> Vec<Value> {
    let cfg = read_json(&p().term.join("config.json")).and_then(|c| c.get("watch_apps").cloned()).unwrap_or_else(default_apps);
    let procs: Vec<(i32, Vec<String>)> = fs::read_dir("/proc")
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_string_lossy().parse::<i32>().ok()).filter(|p| !skip.contains(p)).map(|p| (p, cmdline(p))).collect())
        .unwrap_or_default();
    let list = cfg.as_array().cloned().unwrap_or_default();
    // match the program name and any .jar it runs, not every argument (a folder named burp-* isn't Burp)
    let matched: Vec<Option<HashSet<i32>>> = list
        .iter()
        .map(|a| {
            let re = regex::RegexBuilder::new(&s(a, "match")).size_limit(1 << 20).build().ok()?;
            Some(
                procs
                    .iter()
                    .filter(|(_, argv)| {
                        argv.first().map(|a0| re.is_match(&util::file_name(Path::new(a0)))).unwrap_or(false)
                            || argv.iter().any(|x| x.ends_with(".jar") && re.is_match(&util::file_name(Path::new(x))))
                    })
                    .map(|(p, _)| *p)
                    .collect(),
            )
        })
        .collect();
    let who = |pid: i32| -> String {
        let app = list.iter().zip(&matched).find(|(_, m)| m.as_ref().is_some_and(|m| m.contains(&pid))).map(|(a, _)| s(a, "name"));
        format!("{} (pid {pid})", app.unwrap_or_else(|| comm(pid)))
    };
    let mut out = Vec::new();
    for (a, m) in list.iter().zip(&matched) {
        let name = s(a, "name");
        let Some(pids) = m.clone() else {
            out.push(json!({"name": name, "error": "bad match regex in 80-terminal/config.json watch_apps"}));
            continue;
        };
        let want = a.get("port").and_then(Value::as_u64).map(|x| x as u16);
        let inodes: HashSet<u64> = ls.iter().map(|l| l.inode).collect();
        let own = socket_owners(&inodes, Some(&pids));
        let mine: Vec<&Listener> = ls.iter().filter(|l| own.contains_key(&l.inode)).collect();
        let port_ok = want.is_some_and(|w| mine.iter().any(|l| l.port == w));
        let taken = match want {
            Some(w) if !port_ok => ls.iter().find(|l| l.port == w).map(|l| {
                socket_owners(&HashSet::from([l.inode]), None).get(&l.inode).map(|pid| who(*pid)).unwrap_or_else(|| "a process HUNT can't see".into())
            }),
            _ => None,
        };
        let mut pl: Vec<i32> = pids.into_iter().collect();
        pl.sort();
        out.push(json!({
            "name": name, "running": !pl.is_empty(), "pids": pl, "port": want, "port_ok": port_ok, "port_taken_by": taken,
            "listen": mine.iter().map(|l| json!({"addr": l.addr, "port": l.port, "all": l.all})).collect::<Vec<_>>(),
            "note": s(a, "note"),
        }));
    }
    out
}

pub fn state() -> Value {
    sweep();
    let ls = listeners();
    let ms = manifests();
    let me = std::process::id() as i32;
    let mut skip: HashSet<i32> = descendants(me).into_iter().collect();
    skip.insert(me);
    let mut rows = Vec::new();
    for m in &ms {
        let run = alive(&m.name);
        let port_l: Vec<&Listener> = m.port.map(|pt| ls.iter().filter(|l| l.port == pt).collect()).unwrap_or_default();
        let mut tree: HashSet<i32> = HashSet::new();
        if let Some((pid, _)) = &run {
            tree.insert(*pid);
            tree.extend(descendants(*pid));
        }
        let want: HashSet<u64> = port_l.iter().map(|l| l.inode).collect();
        let owners = socket_owners(&want, None);
        let ours = port_l.iter().any(|l| owners.get(&l.inode).is_some_and(|o| tree.contains(o)));
        let started = run.as_ref().and_then(|(_, r)| r.get("started").and_then(Value::as_f64));
        let (st, why) = match (&run, m.port) {
            (Some(_), None) => ("up", "running".to_string()),
            (Some(_), Some(_)) if ours => ("up", format!("listening on {}", port_l.iter().map(|l| l.addr.clone()).collect::<Vec<_>>().join(", "))),
            (Some(_), Some(pt)) if started.is_some_and(|t| now() - t < STARTUP_S) && port_l.is_empty() => ("starting", format!("starting, port {pt} not open yet")),
            (Some(_), Some(pt)) if port_l.is_empty() => ("no-listen", format!("running, but nothing listens on port {pt}: see the log")),
            (Some(_), Some(pt)) => ("no-listen", format!("running, but port {pt} belongs to another process")),
            (None, Some(pt)) if !port_l.is_empty() => {
                let who = port_l.iter().find_map(|l| owners.get(&l.inode)).map(|pid| format!("{} (pid {pid})", comm(*pid))).unwrap_or_else(|| "a process HUNT can't see".into());
                ("outside", format!("port {pt} is open, held by {who}: started outside HUNT (only shown, never stopped by HUNT)"))
            }
            _ => ("down", "stopped".to_string()),
        };
        let log_f = rundir().join(format!("{}.log", m.name));
        let tail = read_tail(&log_f, 12 * 1024);
        let tail: Vec<&str> = tail.lines().collect();
        let tail = tail[tail.len().saturating_sub(60)..].join("\n");
        let full = if m.show.is_empty() { String::new() } else { read_tail(&log_f, 4 << 20) };
        let show: Vec<Value> = m
            .show
            .iter()
            .map(|x| {
                let v = if x.pick == "count" {
                    json!(x.re.find_iter(&full).count())
                } else {
                    x.re.captures_iter(&full).last().map(|c| json!(c.get(1).or(c.get(0)).map(|g| g.as_str()).unwrap_or(""))).unwrap_or(Value::Null)
                };
                json!({"label": x.label, "value": v, "copy": x.copy})
            })
            .collect();
        let all_net = port_l.iter().any(|l| l.all);
        rows.push(json!({
            "name": m.name, "title": m.title, "kind": m.kind, "purpose": m.purpose,
            "path": rel_root(&m.dir), "manifest": rel_root(&m.file), "run": m.run.as_ref().map(|r| rel_root(r)),
            "listen": m.listen, "port": m.port, "stop_signal": m.stop_signal.as_str(),
            "options": m.options.iter().map(|o| json!({"env": o.env, "label": o.label, "default": o.default, "help": o.help, "choices": o.choices})).collect::<Vec<_>>(),
            "setup": m.setup, "problems": m.problems,
            "state": st, "why": why, "exposed": all_net,
            "pid": run.as_ref().map(|(pid, _)| *pid), "started": started,
            "uptime": started.map(|t| (now() - t).max(0.0)),
            "earlier_window": run.as_ref().is_some_and(|(_, r)| r.get("window").and_then(Value::as_u64) != Some(std::process::id() as u64)),
            "options_used": run.as_ref().and_then(|(_, r)| r.get("options").cloned()),
            "last": if run.is_none() { read_json(&rundir().join(format!("{}.last.json", m.name))) } else { None },
            "show": show, "log": tail, "log_path": rel_root(&log_f),
        }));
    }
    json!({
        "available": true,
        "stop": p().stop.exists(),
        "proxies": rows,
        "apps": apps(&ls, &skip),
        "events": events(20).into_iter().rev().map(|(ts, t)| json!({"ts": ts, "text": t})).collect::<Vec<_>>(),
        "dirs": DIRS,
    })
}
