//! HUNT v2 checks (HELM + PRXY + pipelines.conf + ASK + SCOP's program form). Not a normal test: it starts processes and writes files, so it only runs when
//! asked, against a scratch copy of the workspace:
//!   HUNT_ROOT=<scratch>/Tools HUNTS_DIR=<scratch>/Hunts PATH=<scratch>/fakebin:$PATH \
//!     cargo test --test v2 -- --ignored --nocapture --test-threads 1
//! The scratch copy needs the test proxies in 10-tools/06-proxy/test/, and a fake interactsh-client and a fake claude
//! (stream-json, no login, no tokens) on PATH.

use serde_json::{json, Value};
use std::time::Duration;

async fn call(m: &str, p: &str, b: Value) -> Result<Value, (u16, String)> {
    hunt_core::api(m, p, b).await.map_err(|e| (e.status, e.detail))
}

async fn ok(m: &str, p: &str, b: Value) -> Value {
    match call(m, p, b).await {
        Ok(v) => v,
        Err((s, d)) => panic!("{m} {p} -> {s} {d}"),
    }
}

async fn refused(m: &str, p: &str, b: Value, want: u16, has: &str) {
    match call(m, p, b.clone()).await {
        Ok(v) => panic!("{m} {p} {b} should be refused, got {v}"),
        Err((s, d)) => {
            assert_eq!(s, want, "{m} {p} {b}: {d}");
            assert!(d.contains(has), "{m} {p}: {d:?} should mention {has:?}");
            println!("  refused {s}: {d}");
        }
    }
}

fn row(st: &Value, name: &str) -> Value {
    st["proxies"].as_array().unwrap().iter().find(|r| r["name"] == name).cloned().unwrap_or_else(|| panic!("no row {name}"))
}

async fn proxy(name: &str) -> Value {
    row(&ok("GET", "/api/proxies", Value::Null).await, name)
}

async fn wait_state(name: &str, want: &str, secs: f64) -> Value {
    let t0 = std::time::Instant::now();
    loop {
        let r = proxy(name).await;
        if r["state"] == want {
            return r;
        }
        if t0.elapsed().as_secs_f64() > secs {
            panic!("{name}: state {} ({}) after {secs}s, wanted {want}\nlog:\n{}", r["state"], r["why"], r["log"].as_str().unwrap_or(""));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn root() -> std::path::PathBuf {
    let r = std::path::PathBuf::from(std::env::var("HUNT_ROOT").expect("HUNT_ROOT must point at a scratch copy"));
    // the real workspace is the one this code lives in: <workspace>/80-terminal/desktop/core
    let real = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let inside = match (r.canonicalize(), real.canonicalize()) {
        (Ok(a), Ok(b)) => a.starts_with(b),
        _ => false,
    };
    assert!(!inside, "refusing to run against the real workspace ({})", real.display());
    r
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn helm() {
    let r = root();
    println!("HELM");
    let g = ok("GET", "/api/helm", Value::Null).await;
    assert_eq!(g["global"]["empty"], true);
    assert!(g["session"].is_null());
    let v1 = "Focus on IDOR in the API this week.\n\n## Approvals\n- param fuzzing with ffuf | api.acme.test | 2/s\n- not a bullet line\n";
    let a = ok("PUT", "/api/helm", json!({"scope": "global", "text": v1})).await;
    let ap = a["global"]["approvals"].as_array().unwrap().clone();
    assert_eq!(ap.len(), 2);
    assert_eq!(ap[0]["hosts"], json!(["api.acme.test"]));
    assert_eq!(ap[0]["rate"], 2.0);
    assert!(!ap[1]["problems"].as_array().unwrap().is_empty());
    assert_eq!(a["global"]["history"].as_array().unwrap().len(), 0);
    let first_mtime = a["global"]["mtime"].as_f64().unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let v2 = v1.replace("- not a bullet line\n", "- nuclei full templates | *.acme.test | 1/s\n");
    let b = ok("PUT", "/api/helm", json!({"scope": "global", "text": v2})).await;
    let h = b["global"]["history"].as_array().unwrap().clone();
    assert_eq!(h.len(), 1, "one old version kept");
    let ap = b["global"]["approvals"].as_array().unwrap();
    assert!((ap[0]["since"].as_f64().unwrap() - first_mtime).abs() < 0.01, "an unchanged line keeps its first time: {}", ap[0]);
    assert!(ap[1]["since"].as_f64().unwrap() > first_mtime + 1.0, "the new line is new");
    let name = h[0]["name"].as_str().unwrap();
    let old = ok("GET", &format!("/api/helm/history?scope=global&name={name}"), Value::Null).await;
    assert_eq!(old["text"], v1);
    assert!((old["mtime"].as_f64().unwrap() - first_mtime).abs() < 0.01, "history keeps the old mtime");
    // saving the same text again makes no new version
    let c = ok("PUT", "/api/helm", json!({"scope": "global", "text": v2})).await;
    assert_eq!(c["global"]["history"].as_array().unwrap().len(), 1);

    let s = ok("PUT", "/api/helm", json!({"scope": "session", "target": "acme", "text": "## Approvals\n- sqlmap level 1 on /login | scope | 1/s\n"})).await;
    let sa = &s["session"]["approvals"][0];
    assert_eq!(sa["hosts"], json!(["scope"]), "`scope` works in a session HELM: {sa}");
    assert!(sa["problems"].as_array().unwrap().is_empty());
    assert_eq!(s["session"]["path"], "50-targets/acme/HELM.md");
    assert!(r.join("50-targets/acme/HELM.md").is_file());
    let sj = std::fs::read_to_string(r.join("50-targets/acme/session.json")).unwrap_or_default();
    assert!(sj.contains("edited HELM.md in the terminal"), "the edit is a session event");
    let g2 = ok("PUT", "/api/helm", json!({"scope": "global", "text": "## Approvals\n- x | scope\n"})).await;
    assert!(!g2["global"]["approvals"][0]["problems"].as_array().unwrap().is_empty(), "`scope` refused in the global HELM");
    ok("PUT", "/api/helm", json!({"scope": "global", "text": v2})).await;

    refused("PUT", "/api/helm", json!({"scope": "session", "text": "x"}), 400, "needs a target").await;
    refused("PUT", "/api/helm", json!({"scope": "nope", "text": "x"}), 400, "global or session").await;
    refused("PUT", "/api/helm", json!({"scope": "session", "target": "../x", "text": "x"}), 400, "bad session name").await;
    refused("GET", "/api/helm/history?scope=global&name=../../AGENTS.md", Value::Null, 400, "bad history name").await;
    refused("PUT", "/api/helm", json!({"scope": "global", "text": "a".repeat(200_001)}), 413, "limited").await;

    let st = ok("GET", "/api/state", Value::Null).await;
    assert_eq!(st["helm"], true);
    let tape = ok("GET", "/api/tape", Value::Null).await.to_string();
    assert!(tape.contains("global steering updated") && tape.contains("HELM updated"), "ticker shows both HELM edits");
    // the one HELM parser answers req's question
    let chk = |host: &str| {
        std::process::Command::new("python3").args(["-I", &r.join("30-automation/scripts/helm.py").to_string_lossy(), "check", "acme", host]).output().unwrap()
    };
    let o = chk("api.acme.test");
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("HELM:global#1"), "{o:?}");
    let o = chk("x.acme.test");
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("HELM:global#2"), "wildcard line: {o:?}");
    let o = chk("acme.test");
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("HELM:acme#1"), "only the session's `scope` line covers the apex: {o:?}");
    let pr = hunt_core::agents::prompt_for("acme", "recon", "", "", "").unwrap();
    assert_eq!(pr, "run recon on acme. HELM first: read 00-hitl/HELM.md and 50-targets/acme/HELM.md (missing or empty = skip)");
    std::fs::write(r.join("50-targets/acme/findings/candidates/20261127_x.md"), "## Claim\nx\n").unwrap();
    let pv = hunt_core::agents::prompt_for("acme", "validator", "", "50-targets/acme/findings/candidates/20261127_x.md", "").unwrap();
    assert_eq!(pv, "run validator on 50-targets/acme/findings/candidates/20261127_x.md. HELM first: read 00-hitl/HELM.md and 50-targets/acme/HELM.md (missing or empty = skip)");
    println!("HELM ok");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn prxy() {
    let r = root();
    println!("PRXY");
    let st = ok("GET", "/api/proxies", Value::Null).await;
    let names: Vec<&str> = st["proxies"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    println!("  found: {names:?}");
    for n in ["ja4", "interactsh", "echo", "dies"] {
        assert!(row(&st, n)["problems"].as_array().unwrap().is_empty(), "{n}: {}", row(&st, n)["problems"]);
    }
    for (n, has) in [("badrun", "must be a script inside"), ("badenv", "isn't allowed"), ("notjson", "valid JSON")] {
        let p = row(&st, n)["problems"].to_string();
        assert!(p.contains(has), "{n}: {p}");
    }
    assert!(row(&st, "badenv")["problems"].to_string().contains("._:,/@+-"), "a value with ; is refused");
    assert!(st["apps"].as_array().unwrap().iter().any(|a| a["name"] == "Burp Suite"));

    refused("POST", "/api/proxies/start", json!({"name": "badrun"}), 400, "fix its proxy.json").await;
    refused("POST", "/api/proxies/start", json!({"name": "nope"}), 404, "no proxy named").await;
    refused("POST", "/api/proxies/start", json!({"name": "echo", "options": {"ECHO_MODE": "c"}}), 400, "isn't one of").await;
    refused("POST", "/api/proxies/start", json!({"name": "echo", "options": {"LD_PRELOAD": "/tmp/x.so"}}), 400, "has no option").await;
    refused("POST", "/api/proxies/start", json!({"name": "echo", "options": {"ECHO_TAG": "a;id"}}), 400, "only letters").await;
    refused("POST", "/api/proxies/stop", json!({"name": "echo"}), 409, "isn't running").await;

    let sig0 = hunt_core::proxies::signature();
    ok("POST", "/api/proxies/start", json!({"name": "echo", "options": {"ECHO_MODE": "b", "ECHO_TAG": "t1"}})).await;
    let e = wait_state("echo", "up", 8.0).await;
    assert_ne!(hunt_core::proxies::signature(), sig0, "the feed sees the start");
    assert!(e["log"].as_str().unwrap().contains("mode=b tag=t1 ldp=none"), "only declared options reach it: {}", e["log"]);
    assert_eq!(e["options_used"], json!({"ECHO_MODE": "b", "ECHO_TAG": "t1"}));
    assert_eq!(e["earlier_window"], false);
    for _ in 0..2 {
        let _ = std::process::Command::new("curl").args(["-s", "-o", "/dev/null", "http://127.0.0.1:18899/"]).status();
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    let e = proxy("echo").await;
    assert_eq!(e["show"][0]["value"], 2, "hit count from the log: {}", e["show"]);
    refused("POST", "/api/proxies/start", json!({"name": "echo"}), 409, "already running").await;
    assert_eq!(hunt_core::proxies::started_alive(), vec!["echo".to_string()]);
    assert!(ok("GET", "/api/state", Value::Null).await["proxies_up"].as_u64().unwrap() >= 1);

    // killed from outside: "died"
    let pid = e["pid"].as_i64().unwrap() as i32;
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), nix::sys::signal::Signal::SIGKILL).unwrap();
    let d = wait_state("echo", "down", 5.0).await;
    assert_eq!(d["last"]["how"], "died");
    assert!(d["last"]["detail"].as_str().unwrap().contains("SIGKILL"), "{}", d["last"]);

    // exits at once: "died (exit 3)"
    ok("POST", "/api/proxies/start", json!({"name": "dies"})).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let d = proxy("dies").await;
    assert_eq!(d["state"], "down");
    assert_eq!(d["last"]["detail"], "exit 3");
    assert!(d["log"].as_str().unwrap().contains("boom: config missing"));

    // port taken by something HUNT didn't start: shown, never started over, never stopped
    let mut other = std::process::Command::new("python3").args(["-m", "http.server", "18899", "--bind", "127.0.0.1"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let o = wait_state("echo", "outside", 5.0).await;
    assert!(o["why"].as_str().unwrap().contains(&format!("pid {}", other.id())), "{}", o["why"]);
    refused("POST", "/api/proxies/start", json!({"name": "echo"}), 409, "already in use").await;
    refused("POST", "/api/proxies/stop", json!({"name": "echo"}), 409, "started outside HUNT").await;
    let _ = other.kill();
    let _ = other.wait();

    // interactsh (fake binary, same output as v1.4.1): callback domain, interactions, stopped with SIGINT
    ok("POST", "/api/proxies/start", json!({"name": "interactsh", "options": {"OOB_SESSION": "keep", "OOB_POLL": "10"}})).await;
    tokio::time::sleep(Duration::from_millis(1800)).await;
    let i = proxy("interactsh").await;
    assert_eq!(i["state"], "up");
    assert_eq!(i["show"][0]["value"], "cn5d3r7k3kn0fnv2a1hg8c3ox7d6mu6p1.oast.fun", "{}", i["show"]);
    assert_eq!(i["show"][0]["copy"], true);
    assert_eq!(i["show"][1]["value"], 2);
    ok("POST", "/api/proxies/stop", json!({"name": "interactsh"})).await;
    let i = wait_state("interactsh", "down", 7.0).await;
    assert_eq!(i["last"]["how"], "stopped", "{}", i["last"]);
    assert!(i["log"].as_str().unwrap().contains("session saved on SIGINT"), "PRXY stops it with SIGINT");
    let data = r.join("10-tools/07-oob-callbacks/interactsh/data");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&data).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(data.join("session.yaml")).unwrap().permissions().mode() & 0o777, 0o600);

    // the real ja4 impersonator (listens on 127.0.0.1 only, sends nothing by itself)
    ok("POST", "/api/proxies/start", json!({"name": "ja4", "options": {"CHROME_PROFILE": "chrome146"}})).await;
    let j = wait_state("ja4", "up", 15.0).await;
    assert!(j["why"].as_str().unwrap().contains("127.0.0.1:8899"), "{}", j["why"]);
    assert_eq!(j["exposed"], false);

    // STOP leaves proxies up
    std::fs::write(r.join("00-hitl/STOP"), "test\n").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let st = ok("GET", "/api/proxies", Value::Null).await;
    assert_eq!(st["stop"], true);
    assert_eq!(row(&st, "ja4")["state"], "up");
    std::fs::remove_file(r.join("00-hitl/STOP")).unwrap();

    // a proxy an earlier window started (pid file, still alive): listed as HUNT's, stopped on close
    let mut sl = std::process::Command::new("setsid").args(["sleep", "60"]).spawn().unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let spid = sl.id() as i32;
    let stat = std::fs::read_to_string(format!("/proc/{spid}/stat")).unwrap();
    let ticks: u64 = stat.rsplit_once(')').unwrap().1.split_whitespace().nth(19).unwrap().parse().unwrap();
    std::fs::write(r.join("80-terminal/.run/proxies/dies.json"), json!({"pid": spid, "ticks": ticks, "started": 1.0, "window": 1}).to_string()).unwrap();
    let d = proxy("dies").await;
    assert_eq!(d["earlier_window"], true);
    assert_eq!(d["state"], "no-listen");

    ok("POST", "/api/proxies/start", json!({"name": "echo"})).await;
    wait_state("echo", "up", 8.0).await;
    let alive = hunt_core::proxies::started_alive();
    assert_eq!(alive, vec!["dies".to_string(), "echo".to_string(), "ja4".to_string()]);
    // closing the window
    assert_eq!(hunt_core::proxies::stop_all("HUNT window closed"), 3);
    let _ = sl.wait();
    for n in ["echo", "ja4", "dies"] {
        let x = wait_state(n, "down", 8.0).await;
        assert_eq!(x["last"]["how"], "stopped", "{n}: {}", x["last"]);
    }
    assert!(hunt_core::proxies::started_alive().is_empty());
    let ev = ok("GET", "/api/proxies", Value::Null).await["events"].to_string();
    for t in ["echo started (ECHO_MODE=b ECHO_TAG=t1)", "echo died (killed by SIGKILL)", "dies died (exit 3)", "interactsh stopped", "ja4 stopped"] {
        assert!(ev.contains(t), "PRXY events: {t:?} missing");
    }
    let tape = ok("GET", "/api/tape", Value::Null).await.to_string();
    assert!(tape.contains("ja4 stopped") && tape.contains("\"t\":\"PRXY\""), "the ticker shows the newest PRXY events");
    println!("PRXY ok");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pipelines() {
    let r = root();
    println!("PIPELINES");
    let dir = r.join("30-automation/pipelines");
    let conf = dir.join("pipelines.conf");
    let orig = std::fs::read_to_string(&conf).expect("the scratch copy needs pipelines.conf");
    let g = ok("GET", "/api/pipelines", Value::Null).await;
    assert_eq!(g["errors"], json!([]), "the shipped pipelines.conf reads cleanly");
    assert!(g["pipelines"].as_array().unwrap().iter().all(|p| p["exists"] == true), "every shipped line has its script");
    let n0 = g["pipelines"].as_array().unwrap().len();

    // the human adds one, hides one, mistypes one and lists one with no script yet: no rebuild, no restart
    std::fs::write(dir.join("hello.sh"), "#!/usr/bin/env bash\necho \"hello $1 $*\"\n").unwrap();
    let text = orig.replace("\nmap ", "\n# map ")
        + "hello | T0 | hello test | --loud | prints hello, sends nothing\nghost | T1 | ghost | - | listed before its script\nBad | T9 | x\n";
    let a = ok("PUT", "/api/pipelines", json!({"text": text})).await;
    let names: Vec<&str> = a["pipelines"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert!(!names.contains(&"map") && names.contains(&"hello") && names.contains(&"ghost"), "{names:?}");
    assert_eq!(names.len(), n0 + 1, "map hidden, hello + ghost added");
    assert_eq!(a["errors"].as_array().unwrap().len(), 1, "the bad line is reported: {}", a["errors"]);
    assert!(a["errors"][0]["why"].as_str().unwrap().contains("5 fields"));
    let hist: Vec<_> = std::fs::read_dir(dir.join(".history")).unwrap().flatten().collect();
    assert!(!hist.is_empty(), "the old version is kept in .history/");

    refused("POST", "/api/sessions/acme/run", json!({"name": "map", "flags": [], "tunables": {}}), 400, "isn't listed").await;
    refused("POST", "/api/sessions/acme/run", json!({"name": "ghost", "flags": [], "tunables": {}}), 400, "doesn't exist").await;
    refused("POST", "/api/sessions/acme/run", json!({"name": "hello", "flags": ["--nope"], "tunables": {}}), 400, "flags not allowed").await;
    refused("POST", "/api/sessions/acme/run", json!({"name": "../x", "flags": [], "tunables": {}}), 400, "isn't listed").await;
    let j = ok("POST", "/api/sessions/acme/run", json!({"name": "hello", "flags": ["--loud"], "tunables": {}})).await;
    assert_eq!(j["label"], "hello --loud");
    let id = j["id"].as_str().unwrap().to_string();
    let t0 = std::time::Instant::now();
    let done = loop {
        let l = ok("GET", "/api/jobs?target=acme", Value::Null).await;
        let x = l.as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).cloned().unwrap();
        if x["running"] == false {
            break x;
        }
        assert!(t0.elapsed().as_secs() < 20, "hello.sh never ended");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(done["rc"], 0, "{done}");

    // the content pipeline's tunables: a list path and a host count pass, anything shell-like or too big doesn't
    for (k, v) in [("FUZZ_WORDLIST", "$(id)"), ("FUZZ_WORDLIST", "a b.txt"), ("FUZZ_MAX_HOSTS", "5000"), ("FUZZ_MAX_HOSTS", "x")] {
        refused("POST", "/api/sessions/acme/run", json!({"name": "hello", "flags": [], "tunables": {k: v}}), 400, "bad tunable").await;
    }
    let j = ok("POST", "/api/sessions/acme/run",
               json!({"name": "hello", "flags": [], "tunables": {"FUZZ_WORDLIST": "/usr/share/seclists/Discovery/Web-Content/common.txt", "FUZZ_MAX_HOSTS": "3"}})).await;
    let id = j["id"].as_str().unwrap().to_string();
    let t0 = std::time::Instant::now();
    while ok("GET", "/api/jobs?target=acme", Value::Null).await.as_array().unwrap().iter().any(|x| x["id"] == id.as_str() && x["running"] == true) {
        assert!(t0.elapsed().as_secs() < 20, "hello.sh never ended");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // RECN's wordlist picker: content.py lists SecLists / dirb / the workspace's and the session's lists
    let w = ok("GET", "/api/sessions/acme/wordlists", Value::Null).await;
    let lists = w["lists"].as_array().unwrap();
    let re = regex::Regex::new(r"^[A-Za-z0-9_./+-]{1,300}$").unwrap();
    assert!(lists.iter().all(|l| re.is_match(l["path"].as_str().unwrap()) && l["lines"].as_u64().is_some()), "every path passes the tunable check");
    if std::path::Path::new("/usr/share/seclists/Discovery/Web-Content/common.txt").exists() {
        assert_eq!(w["default"], "/usr/share/seclists/Discovery/Web-Content/common.txt");
        assert_eq!(lists[0]["default"], true, "the default comes first");
    }
    std::fs::create_dir_all(r.join("50-targets/acme/wordlists")).unwrap();
    std::fs::write(r.join("50-targets/acme/wordlists/v2-test.txt"), "admin\nbackup\n").unwrap();
    let w = ok("GET", "/api/sessions/acme/wordlists", Value::Null).await;
    let mine = w["lists"].as_array().unwrap().iter().find(|l| l["path"] == "50-targets/acme/wordlists/v2-test.txt").cloned();
    assert_eq!(mine.map(|l| l["lines"].clone()), Some(json!(2)), "the session's own lists are offered");
    let _ = std::fs::remove_file(r.join("50-targets/acme/wordlists/v2-test.txt"));
    refused("GET", "/api/sessions/nope/wordlists", Value::Null, 404, "no such session").await;
    refused("GET", "/api/sessions/Bad.Name/wordlists", Value::Null, 400, "bad session name").await;

    // a broken file never runs anything, and a missing one says so
    ok("PUT", "/api/pipelines", json!({"text": orig})).await;
    std::fs::rename(&conf, dir.join("pipelines.conf.away")).unwrap();
    let m = ok("GET", "/api/pipelines", Value::Null).await;
    assert!(m["errors"][0]["why"].as_str().unwrap().contains("missing"));
    refused("POST", "/api/sessions/acme/run", json!({"name": "recon-passive", "flags": [], "tunables": {}}), 400, "isn't listed").await;
    std::fs::rename(dir.join("pipelines.conf.away"), &conf).unwrap();
    assert_eq!(std::fs::read_to_string(&conf).unwrap(), orig);
    let _ = std::fs::remove_file(dir.join("hello.sh"));
    let _ = std::fs::remove_dir_all(dir.join(".history"));
    for f in std::fs::read_dir(r.join("50-targets/acme/logs")).unwrap().flatten() {
        let n = f.file_name().to_string_lossy().into_owned();
        if n.contains("_hello") {
            let _ = std::fs::remove_file(f.path());
        }
    }
    println!("PIPELINES ok");
}

/// The fake `claude` processes still alive (a stopped answer must not leave one behind).
fn fake_claudes() -> usize {
    std::fs::read_dir("/proc").map(|rd| rd.flatten().filter(|e| {
        // one argument IS the fake (python3 <scratch>/fakebin/claude …); a shell whose script mentions it doesn't count
        std::fs::read(e.path().join("cmdline")).map(|c| c.split(|b| *b == 0).any(|a| a.ends_with(b"/fakebin/claude"))).unwrap_or(false)
    }).count()).unwrap_or(0)
}

async fn ask_settled(secs: u64) -> Value {
    let t0 = std::time::Instant::now();
    loop {
        let t = ok("GET", "/api/ask", Value::Null).await;
        if t["running"] == false {
            return t;
        }
        assert!(t0.elapsed().as_secs() < secs, "the answer never finished: {t}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
#[ignore]
async fn ask() {
    let r = root();
    println!("ASK");
    let run = r.join("80-terminal/.run/ask");
    let _ = std::fs::remove_file(run.join("thread.json"));
    let i = ok("GET", "/api/ask/info", Value::Null).await;
    assert!(i["manual"]["sections"].as_u64().unwrap() > 20, "{i}");
    assert!(i["claude"].as_str().unwrap_or("").contains("fakebin"), "the fake claude must come first on PATH: {}", i["claude"]);

    // free: the manual search and one section
    let f = ok("GET", "/api/ask/find?q=kill%20switch", Value::Null).await;
    assert_eq!(f["hits"][0]["id"], "stop", "{f}");
    assert_eq!(ok("GET", "/api/ask/find?q=", Value::Null).await["hits"], json!([]));
    let s = ok("GET", "/api/ask/section?id=p-intel", Value::Null).await;
    assert!(s["text"].as_str().unwrap().contains("SecurityContext"), "{s}");
    refused("GET", "/api/ask/section?id=nope", Value::Null, 404, "no section").await;
    refused("GET", "/api/ask/section?id=..%2Fx", Value::Null, 400, "bad section id").await;
    refused("POST", "/api/ask", json!({"q": "  "}), 409, "question").await;
    refused("POST", "/api/ask", json!({"q": "x".repeat(4001)}), 409, "under 4000").await;

    // an answer streams in the background; a second question waits; Stop ends it and its claude
    ok("POST", "/api/ask", json!({"q": "SLOW one"})).await;
    refused("POST", "/api/ask", json!({"q": "two"}), 409, "still answering").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let t = ok("GET", "/api/ask", Value::Null).await;
    assert_eq!(t["running"], true, "{t}");
    assert!(!t["turns"][0]["a"].as_str().unwrap().is_empty(), "the answer streams in as it's written: {t}");
    refused("POST", "/api/ask/new", Value::Null, 409, "Stop first").await;
    ok("POST", "/api/ask/stop", Value::Null).await;
    let t = ok("GET", "/api/ask", Value::Null).await;
    assert_eq!((t["running"].clone(), t["turns"][0]["state"].clone()), (json!(false), json!("stopped")), "{t}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_claudes(), 0, "Stop left a claude running");

    // a whole answer, then a follow-up that carries it, then a failure
    ok("POST", "/api/ask", json!({"q": "How do I stop everything?"})).await;
    let t = ask_settled(15).await;
    let last = &t["turns"][1];
    assert_eq!(last["state"], "done", "{t}");
    assert!(last["a"].as_str().unwrap().contains("[§stop]") && last["a"].as_str().unwrap().contains("earlier turns: 0"), "{last}");
    assert_eq!((last["model"].clone(), last["cost"].clone()), (json!("claude-fake-1"), json!(0.0104)));
    ok("POST", "/api/ask", json!({"q": "And how do I release it?"})).await;
    let t = ask_settled(15).await;
    assert!(t["turns"][2]["a"].as_str().unwrap().contains("earlier turns: 1"), "the follow-up carries the done turn: {t}");
    ok("POST", "/api/ask", json!({"q": "FAIL please"})).await;
    let t = ask_settled(15).await;
    assert_eq!(t["turns"][3]["state"], "error");
    assert!(t["turns"][3]["err"].as_str().unwrap().contains("simulated failure"), "claude's own error is shown: {t}");

    // a new conversation keeps the old one in history/
    ok("POST", "/api/ask/new", Value::Null).await;
    assert_eq!(ok("GET", "/api/ask", Value::Null).await["turns"], json!([]));
    assert!(std::fs::read_dir(run.join("history")).unwrap().count() >= 1);
    println!("  ASK ok");
}

/// SCOP's Program form: program.md field by field (80-terminal/programmd.py), what req then reads, and HOME's alerts.
#[tokio::test]
#[ignore]
async fn program() {
    let r = root();
    println!("PROGRAM");
    let f = r.join("50-targets/acme/program.md");
    let orig = std::fs::read_to_string(&f).unwrap();
    let ids = |g: &Value| g["checks"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let g = ok("GET", "/api/sessions/acme/program", Value::Null).await;
    assert!(ids(&g).contains(&"program-url".into()), "{g}");
    let h = g["hash"].as_str().unwrap().to_string();

    // only the changed lines change, req reads the new values, and the change log says what changed
    let p = ok("PUT", "/api/sessions/acme/program", json!({"base": h, "values": {
        "program_url": "https://example.com/acme", "headers": ["X-Bug-Bounty: v2"], "rate_limit": "3", "status": "paused"}})).await;
    assert_eq!(p["changed"], json!(["Program URL", "Required headers", "Rate limit", "Status"]));
    let after = std::fs::read_to_string(&f).unwrap();
    let moved = orig.lines().zip(after.lines()).filter(|(a, b)| a != b).count();
    assert_eq!(moved, 4, "only the 4 field lines may change:\n{after}");
    assert!(after.trim_end().ends_with("changed in HUNT (SCOP): Program URL, Required headers, Rate limit, Status"), "{after}");
    let v = ok("GET", "/api/sessions/acme/verify", Value::Null).await;
    assert_eq!((v["status"].clone(), v["rate"].clone(), v["headers"].clone()), (json!("paused"), json!(3.0), json!({"X-Bug-Bounty": "v2"})), "{v}");

    // the checks follow the file, and HOME (abc.py) names exactly what's wrong
    let g = ok("GET", "/api/sessions/acme/program", Value::Null).await;
    assert!(ids(&g).contains(&"status".into()) && !ids(&g).contains(&"program-url".into()), "{g}");
    let s = ok("GET", "/api/sessions", Value::Null).await;
    let me = s["sessions"].as_array().unwrap().iter().find(|x| x["target"] == "acme").cloned().unwrap();
    assert!(me["suggestions"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("the Status in acme's program.md is 'paused'")), "{me}");

    // a stale form, bad values and unknown sessions are refused with a sentence; nothing is written
    refused("PUT", "/api/sessions/acme/program", json!({"base": h, "values": {"program_url": "https://x.example"}}), 409, "changed on disk").await;
    refused("PUT", "/api/sessions/acme/program", json!({"values": {"max_tier": "T2"}}), 400, "T0, T1").await;
    refused("PUT", "/api/sessions/acme/program", json!({"values": {"headers": ["nope"]}}), 400, "Name: value").await;
    refused("PUT", "/api/sessions/acme/program", json!({"values": {"nope": 1}}), 400, "unknown field").await;
    refused("PUT", "/api/sessions/acme/program", Value::Null, 400, "values").await;
    refused("GET", "/api/sessions/nope/program", Value::Null, 404, "no such session").await;
    assert_eq!(std::fs::read_to_string(&f).unwrap(), after, "a refused save must not touch program.md");

    // the same value again changes nothing (no history, no change-log line)
    let p = ok("PUT", "/api/sessions/acme/program", json!({"values": {"rate_limit": "3"}})).await;
    assert_eq!(p["changed"], json!([]));

    // nothing is forced: a Program URL that isn't a link, or test-account testing with no feature named yet, is saved
    // as typed, with a note
    let p = ok("PUT", "/api/sessions/acme/program", json!({"values": {"program_url": "private invite", "approve_accounts": true}})).await;
    assert_eq!(p["changed"], json!(["Program URL", "Standing approval: testing with test accounts"]));
    assert!(ids(&p).contains(&"program-url-format".into()) && ids(&p).contains(&"accounts-on".into()), "{p}");

    // "Ignore for now": the checks are flagged, HOME stops reminding, the guardrails stay; session.json keeps it
    let meta = r.join("50-targets/acme/session.json");
    let p = ok("PUT", "/api/sessions/acme/program", json!({"ignore": {"status": true}})).await;
    assert_eq!(p["events"], json!(["ignored for now in SCOP: Status"]));
    assert!(p["checks"].as_array().unwrap().iter().filter(|c| c["field"] == "status").all(|c| c["ignored"] == true), "{p}");
    let s = ok("GET", "/api/sessions", Value::Null).await;
    let me = s["sessions"].as_array().unwrap().iter().find(|x| x["target"] == "acme").cloned().unwrap();
    assert!(!me["suggestions"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("Status")), "{me}");
    assert_eq!(me["ignored"], json!(["status"]));
    assert_eq!(me["status"], "paused", "ignoring hides the reminder, never the guardrail");
    let m: Value = serde_json::from_str(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    assert!(m["ignored"]["status"].is_number() && m["events"].as_array().unwrap().iter().any(|e| e["text"] == "ignored for now in SCOP: Status"), "{m}");
    refused("PUT", "/api/sessions/acme/program", json!({"ignore": {"nope": true}}), 400, "can't ignore").await;
    let p = ok("PUT", "/api/sessions/acme/program", json!({"ignore": {"status": false}})).await;
    assert_eq!(p["events"], json!(["stopped ignoring in SCOP: Status"]));
    assert_eq!(p["ignored"], json!({}));

    // test accounts: written owner-only in the wizard's format, never returned, replaceable one part at a time
    let sec = r.join(".secrets/targets/acme.env");
    let had = std::fs::read(&sec).ok();
    let p = ok("PUT", "/api/sessions/acme/program", json!({"accounts": {"A": {"user": "v2-user", "password": "v2 pass;$x"}}})).await;
    assert_eq!(p["accounts_done"], json!(["Test account A (attacker): user and password replaced"]));
    assert_eq!(p["accounts"]["A"], json!({"user": true, "pass": true}));
    let g = ok("GET", "/api/sessions/acme/program", Value::Null).await;
    assert!(!g.to_string().contains("v2-user") && !g.to_string().contains("v2 pass"), "values must never come back");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&sec).unwrap().permissions().mode() & 0o777, 0o600);
    let p = ok("PUT", "/api/sessions/acme/program", json!({"accounts": {"A": {"password": "v2-other"}}})).await;
    assert_eq!(p["accounts_done"], json!(["Test account A (attacker): password replaced"]));
    let txt = std::fs::read_to_string(&sec).unwrap();
    assert!(txt.contains("ACCOUNT_A_USER=v2-user\n") && txt.contains("ACCOUNT_A_PASS=v2-other\n"), "user kept, password replaced");
    let m: Value = serde_json::from_str(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    assert!(!m.to_string().contains("v2-other"), "the change feed names what changed, never the value");
    refused("PUT", "/api/sessions/acme/program", json!({"accounts": {"Z": {"user": "x"}}}), 400, "only A and B").await;
    match had {
        Some(b) => std::fs::write(&sec, b).unwrap(),
        None => std::fs::remove_file(&sec).unwrap(),
    }
    std::fs::write(&f, orig).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn freeroam() {
    let r = root();
    println!("FREEROAM");
    // one click: name + optional targets, no wizard, no approvals
    let c = ok("POST", "/api/sessions/freeroam", json!({"name": "ctf1", "targets": ["127.0.0.1:1337", "10.10.10.5"]})).await;
    assert_eq!(c["freeroam"], json!(true), "{c}");
    let t = r.join("50-targets/ctf1");
    let prog = std::fs::read_to_string(t.join("program.md")).unwrap();
    assert!(prog.contains("| Mode | **freeroam** |"), "mode marker:\n{prog}");
    assert!(prog.contains("Max autonomous tier:** T2") && prog.contains("1000 req/s"), "tier/rate:\n{prog}");
    // scope: the typed targets come first, then the catch-alls that put every host in scope
    let scope = std::fs::read_to_string(t.join("scope/in-scope.txt")).unwrap();
    for line in ["127.0.0.1:1337", "10.10.10.5", "*", "0.0.0.0/0", "::/0"] {
        assert!(scope.lines().any(|l| l.trim() == line), "scope missing {line}:\n{scope}");
    }
    let pos = |x: &str| scope.lines().position(|l| l.trim() == x).unwrap();
    assert!(pos("10.10.10.5") < pos("*"), "typed targets must precede the catch-alls:\n{scope}");
    // req reads status active, tier T2, rate 1000, and verify finds nothing to fix
    let v = &c["check"];
    assert_eq!(
        (v["status"].clone(), v["max_tier"].clone(), v["rate"].clone()),
        (json!("active"), json!("T2"), json!(1000.0)),
        "{v}"
    );
    assert_eq!(v["problems"], json!([]), "freeroam has nothing to fix: {v}");
    // the secrets env is owner-only, like a normal session
    use std::os::unix::fs::PermissionsExt;
    let sec = r.join(".secrets/targets/ctf1.env");
    assert_eq!(std::fs::metadata(&sec).unwrap().permissions().mode() & 0o777, 0o600);
    // HOME lists it as freeroam, and SCOP's only note is the freeroam one (no scope/program nags)
    let s = ok("GET", "/api/sessions", Value::Null).await;
    let me = s["sessions"].as_array().unwrap().iter().find(|x| x["target"] == "ctf1").cloned().unwrap();
    assert_eq!(me["freeroam"], json!(true), "{me}");
    let g = ok("GET", "/api/sessions/ctf1/program", Value::Null).await;
    let ids: Vec<String> = g["checks"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, vec!["freeroam".to_string()], "only the freeroam note, no nags: {g}");
    // a clash → 409, a bad name → 400; a no-target freeroam still catches everything
    refused("POST", "/api/sessions/freeroam", json!({"name": "ctf1"}), 409, "already exists").await;
    refused("POST", "/api/sessions/freeroam", json!({"name": "BAD NAME"}), 400, "lowercase").await;
    let _ = ok("POST", "/api/sessions/freeroam", json!({"name": "ctf2"})).await;
    let scope2 = std::fs::read_to_string(r.join("50-targets/ctf2/scope/in-scope.txt")).unwrap();
    assert!(scope2.lines().any(|l| l.trim() == "*"), "a no-target freeroam still catches all:\n{scope2}");
    // SCOP: a freeroam session with no lab target says the pipelines have nothing to scan
    let g2 = ok("GET", "/api/sessions/ctf2/program", Value::Null).await;
    assert!(g2["checks"].as_array().unwrap().iter().any(|c| c["id"] == "lab-empty"), "no lab-empty note: {g2}");
    // AGNT: a freeroam run gets the §13 sentence (one clean sentence, no stray spaces) and the lab tool list
    let has_rule = |d: &Value, r: &str| d["argv"].as_array().unwrap().iter().any(|a| a == r);
    let d = ok("POST", "/api/sessions/ctf1/agents", json!({"agent": "recon", "dry_run": true})).await;
    let prompt = d["prompt"].as_str().unwrap();
    assert!(prompt.contains("FREEROAM session (AGENTS.md section 13)") && !prompt.contains("  "), "prompt: {prompt}");
    assert!(has_rule(&d, "Bash(sqlmap *)") && has_rule(&d, "Bash(nmap *)"), "lab tools missing: {}", d["argv"]);
    // … and a normal session gets neither (ctf2 turned into one: its Mode line removed)
    let p2 = r.join("50-targets/ctf2/program.md");
    let txt = std::fs::read_to_string(&p2).unwrap().replace("| Mode | **freeroam** |\n", "");
    std::fs::write(&p2, txt).unwrap();
    let d2 = ok("POST", "/api/sessions/ctf2/agents", json!({"agent": "recon", "dry_run": true})).await;
    assert!(!d2["prompt"].as_str().unwrap().contains("FREEROAM"), "{}", d2["prompt"]);
    assert!(!has_rule(&d2, "Bash(sqlmap *)"), "a normal session got the lab list: {}", d2["argv"]);
    // cleanup: remove both sessions (symlink + the real folder under Hunts + the secrets file)
    for n in ["ctf1", "ctf2"] {
        let link = r.join("50-targets").join(n);
        let real = std::fs::read_link(&link).unwrap_or_else(|_| link.clone());
        std::fs::remove_file(&link).ok();
        std::fs::remove_dir_all(&real).ok();
        std::fs::remove_file(r.join(".secrets/targets").join(format!("{n}.env"))).ok();
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn agnt() {
    // AGNT runs headless: the launch carries the allow list, the locks and the Hunts folder; refusals are recorded
    let r = root();
    let cfg = r.join("80-terminal/config.json");
    let saved = std::fs::read_to_string(&cfg).unwrap();
    let p = ok("GET", "/api/agents/permissions", Value::Null).await;
    assert_eq!(p["custom"], false, "{p}");
    assert!(p["allow"].as_array().unwrap().iter().any(|x| x == "req") && p["allow"].as_array().unwrap().iter().any(|x| x == "@pipelines"));
    assert!(p["locked"].as_array().unwrap().iter().any(|x| x == "00-hitl/approved/**"));

    let d = ok("POST", "/api/sessions/acme/agents", json!({"agent": "recon", "dry_run": true})).await;
    let argv: Vec<String> = d["argv"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    let pos = |a: &str| argv.iter().position(|x| x == a).unwrap_or_else(|| panic!("{a} missing in {argv:?}"));
    assert_eq!(argv[pos("--agent") + 1], "recon");
    assert_eq!(argv[pos("--add-dir") + 1], std::env::var("HUNTS_DIR").unwrap());
    assert!(argv[pos("--append-system-prompt") + 1].contains("goes to the human"));
    assert_eq!(argv[pos("--permission-prompt-tool") + 1], "mcp__hunt__approve");
    assert!(argv[pos("--mcp-config") + 1].contains("permbridge.py"));
    assert!(argv.iter().any(|x| x.starts_with("Read(//") && x.ends_with("80-terminal/.run/asks/**)")), "answers can't be read or forged");
    let (a, dn) = (pos("--allowedTools"), pos("--disallowedTools"));
    let allow = &argv[a + 1..dn];
    for want in ["Bash(req *)", "Bash(10-tools/bin/req *)", "Bash(fetcherandcleaner *)", "Bash(10-tools/bin/fetcherandcleaner *)",
                 "Bash(python3 30-automation/scripts/scope-check.py *)", "Bash(echo *)",
                 "Bash(date *)", "Bash(command grep *)", "Bash(command head *)"] {
        assert!(allow.iter().any(|x| x == want), "{want} not allowed: {allow:?}");
    }
    assert!(!allow.iter().any(|x| x.starts_with("Bash(curl")), "curl must not be allowed");
    assert!(!allow.iter().any(|x| x == "Bash(command *)" || x == "Bash(command)"), "bare `command` runs anything");
    assert!(argv[dn + 1..].iter().any(|x| x == &format!("Edit(/{}/00-hitl/approved/**)", r.display())), "approved/ must be locked");
    assert_eq!(&argv[argv.len() - 2..], ["--permission-mode", "acceptEdits"], "a flag must follow the variadic lists");
    assert_eq!(d["allow"], p["allow"]);

    refused("PUT", "/api/agents/permissions", json!({"allow": ["req", "rm -rf /"]}), 400, "no spaces, quotes").await;
    refused("PUT", "/api/agents/permissions", json!({"allow": ["x$(id)"]}), 400, "shell signs").await;
    refused("PUT", "/api/agents/permissions", json!({"allow": ["10-tools/../x"]}), 400, "no ..").await;
    refused("PUT", "/api/agents/permissions", json!({"allow": "req"}), 400, "send").await;
    refused("PUT", "/api/agents/permissions", json!({"allow": ["req", "command"]}), 400, "runs any other command").await;
    refused("PUT", "/api/agents/permissions", json!({"allow": ["req", "while"]}), 400, "shell word").await;
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), saved, "a refused save changes nothing");
    let s = ok("PUT", "/api/agents/permissions", json!({"allow": ["req", "# a note", "30-automation/scripts/scope-check.py", "req", ""]})).await;
    assert_eq!((s["custom"].clone(), s["allow"].clone()), (json!(true), json!(["req", "30-automation/scripts/scope-check.py"])));
    let c: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert!(c["claude_bin"].is_string() && c["agent_allow"].is_array(), "other keys kept: {c}");
    assert!(std::fs::read_dir(r.join("80-terminal/.config-history")).unwrap().count() >= 1, "the old config is kept");
    let d = ok("POST", "/api/sessions/acme/agents", json!({"agent": "recon", "dry_run": true})).await;
    let argv: Vec<String> = d["argv"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    assert!(argv.iter().any(|x| x == "Bash(python3 30-automation/scripts/scope-check.py *)") && !argv.iter().any(|x| x == "Bash(httpx *)"));
    let s = ok("PUT", "/api/agents/permissions", json!({"reset": true})).await;
    assert_eq!(s["custom"], false);

    // a real launch (the fake claude refuses two commands and a locked file): the job, the event and AGNT's last run say so
    let j = ok("POST", "/api/sessions/acme/agents", json!({"agent": "monitor", "confirm": true})).await;
    let id = j["job"]["id"].as_str().unwrap().to_string();
    let t0 = std::time::Instant::now();
    let done = loop {
        let l = ok("GET", "/api/jobs?target=acme", Value::Null).await;
        let x = l.as_array().unwrap().iter().find(|x| x["id"] == id.as_str()).cloned().unwrap();
        if x["running"] == false {
            break x;
        }
        assert!(t0.elapsed().as_secs() < 20, "the fake agent never ended");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(done["rc"], 0, "{done}");
    assert_eq!(done["meta"]["refused"].as_array().map(Vec::len), Some(3), "{done}");
    let o = ok("GET", "/api/sessions/acme/agents", Value::Null).await;
    assert_eq!(o["last_run"]["id"], id.as_str());
    assert_eq!(o["last_run"]["refused"][2]["what"], "/x/00-hitl/approved/forged.md");
    let m: Value = serde_json::from_str(&std::fs::read_to_string(r.join("50-targets/acme/session.json")).unwrap()).unwrap();
    assert!(m["events"].as_array().unwrap().iter().any(|e| e["text"].as_str().unwrap_or("").starts_with("agent monitor finished rc=0") && e["text"].as_str().unwrap().ends_with(" · 3 refused")), "{m}");
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), saved, "reset gives back the same file");

    // hunter classes: "auto" (it picks), "custom" (the human's words, one clean line), a real class, nothing else
    let a = "/api/sessions/acme/agents";
    let d = ok("POST", a, json!({"agent": "hunter", "cls": "auto", "dry_run": true})).await;
    assert!(d["prompt"].as_str().unwrap().contains("pick the most logical bug class for the top open item"), "{d}");
    let d = ok("POST", a, json!({"agent": "hunter", "cls": "custom", "text": "  look at\n the /export \u{7} endpoint ", "dry_run": true})).await;
    assert!(d["prompt"].as_str().unwrap().contains("class as the human wrote it: \"look at the /export endpoint\""), "{d}");
    refused("POST", a, json!({"agent": "hunter", "cls": "custom", "text": " \n ", "dry_run": true}), 400, "write what").await;
    refused("POST", a, json!({"agent": "hunter", "cls": "custom", "text": "x".repeat(601), "dry_run": true}), 400, "under 600").await;
    refused("POST", a, json!({"agent": "hunter", "cls": "nope", "dry_run": true}), 400, "pick a vuln class").await;

    // the hunt-list picker: every row by rank, even when an agent wrote free text in the Status column
    let hs = r.join("50-targets/acme/notes/attack-surface.md");
    let keep = std::fs::read_to_string(&hs).ok();
    std::fs::write(&hs, "# Attack surface\n\n| # | Asset / feature | Why it's interesting | Ideas to test | Status |\n|---|---|---|---|---|\n\
        | 1 | **app `/a?x=`** | why | ideas | T2 · **pending** `00-hitl/pending/x.md` |\n| 2 | api /b | why | ideas | done |\n\
        | 3 |  | only a why | | todo |\n| 4 | api /c | why | ideas | NEXT |\n").unwrap();
    let o = ok("GET", a, Value::Null).await;
    assert_eq!(o["hunt"], json!([{"n": 1, "asset": "**app `/a?x=`**", "status": "todo"}, {"n": 2, "asset": "api /b", "status": "done"},
                                 {"n": 4, "asset": "api /c", "status": "next"}]), "{o}");
    let d = ok("POST", a, json!({"agent": "hunter", "cls": "xss", "asset": "**app `/a?x=`**", "dry_run": true})).await;
    assert!(d["prompt"].as_str().unwrap().contains("focus on hunt-list item: **app `/a?x=`**"), "{d}");
    match keep {
        Some(k) => std::fs::write(&hs, k).unwrap(),
        None => std::fs::remove_file(&hs).unwrap(),
    }

    // hunters run side by side (max_hunters, default 3); nothing else runs next to them
    let h1 = ok("POST", a, json!({"agent": "hunter", "cls": "auto", "confirm": true})).await;
    assert_eq!(h1["job"]["group"], "hunter", "{h1}");
    ok("POST", a, json!({"agent": "hunter", "cls": "custom", "text": "idor on /export", "confirm": true})).await;
    refused("POST", a, json!({"agent": "monitor", "confirm": true}), 409, "only hunters run side by side").await;
    ok("POST", a, json!({"agent": "hunter", "cls": "auto", "confirm": true})).await;
    refused("POST", a, json!({"agent": "hunter", "cls": "auto", "confirm": true}), 409, "3 hunters are already running").await;
    let st = ok("GET", "/api/state", Value::Null).await;
    assert_eq!(st["running"].as_array().unwrap().iter().filter(|j| j["target"] == "acme" && j["group"] == "hunter").count(), 3, "{st}");
    let t0 = std::time::Instant::now();
    loop {
        let l = ok("GET", "/api/jobs?target=acme", Value::Null).await;
        if !l.as_array().unwrap().iter().any(|x| x["running"] == true) {
            break;
        }
        assert!(t0.elapsed().as_secs() < 30, "the fake hunters never ended");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // live asks: permbridge.py's questions, answered from AGNT (once / always / deny + a note)
    let asks_dir = r.join("80-terminal/.run/asks");
    std::fs::create_dir_all(&asks_dir).unwrap();
    let fake = |id: &str, what: &str, names: &[&str], plain: bool| {
        let rec = json!({"id": id, "pid": std::process::id(), "ppid": 1, "job": "", "target": "acme", "agent": "hunter-x",
                         "tool": "Bash", "what": what, "names": names, "plain": plain, "risky": {}, "missing": names,
                         "asked": 1.0, "wait": 900});
        std::fs::write(asks_dir.join(format!("{id}.json")), rec.to_string()).unwrap();
    };
    fake("aaaaaaaaaaaaaaaa", "for u in $(cat x); do req acme \"$u\"; done", &["cat", "req"], false);
    fake("bbbbbbbbbbbbbbbb", "sort -u notes/x.txt", &["sort"], true);
    let l = ok("GET", "/api/agents/asks", Value::Null).await;
    assert_eq!(l["asks"].as_array().unwrap().len(), 2, "{l}");
    refused("POST", "/api/agents/asks/aaaaaaaaaaaaaaaa", json!({"decision": "always"}), 400, "only Allow once").await;
    refused("POST", "/api/agents/asks/aaaaaaaaaaaaaaaa", json!({"decision": "maybe"}), 400, "once, always or deny").await;
    ok("POST", "/api/agents/asks/aaaaaaaaaaaaaaaa", json!({"decision": "once"})).await;
    let ans: Value = serde_json::from_str(&std::fs::read_to_string(asks_dir.join("aaaaaaaaaaaaaaaa.answer.json")).unwrap()).unwrap();
    assert_eq!(ans["decision"], "once");
    refused("POST", "/api/agents/asks/aaaaaaaaaaaaaaaa", json!({"decision": "once"}), 404, "isn't waiting").await;
    ok("POST", "/api/agents/asks/bbbbbbbbbbbbbbbb", json!({"decision": "always", "message": "fine"})).await;
    let p = ok("GET", "/api/agents/permissions", Value::Null).await;
    assert!(p["allow"].as_array().unwrap().iter().any(|x| x == "sort") && p["custom"] == true, "{p}");
    let m: Value = serde_json::from_str(&std::fs::read_to_string(r.join("50-targets/acme/session.json")).unwrap()).unwrap();
    assert!(m["events"].as_array().unwrap().iter().any(|e| e["text"].as_str().unwrap_or("").starts_with("allowed (always): hunter-x Bash `sort -u")), "{m}");
    for f in std::fs::read_dir(&asks_dir).unwrap().flatten() {
        let _ = std::fs::remove_file(f.path());
    }
    ok("PUT", "/api/agents/permissions", json!({"reset": true})).await;
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), saved, "back to the defaults");

    // the real bridge over stdio: Claude Code's side of an ask, answered through HUNT's API
    use std::io::{BufRead, Write};
    let mut br = std::process::Command::new("python3")
        .args(["-I", r.join("80-terminal/permbridge.py").to_str().unwrap()])
        .env("HUNT_TARGET", "acme").env("HUNT_JOB", "")
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut inp = br.stdin.take().unwrap();
    writeln!(inp, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})).unwrap();
    writeln!(inp, "{}", json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "approve",
        "arguments": {"tool_name": "Bash", "input": {"command": "curl -s https://x.test/"}}}})).unwrap();
    inp.flush().unwrap();
    let t0 = std::time::Instant::now();
    let id = loop {
        let l = ok("GET", "/api/agents/asks", Value::Null).await;
        if let Some(q) = l["asks"].as_array().unwrap().first() {
            assert_eq!(q["names"], json!(["curl"]));
            assert!(q["risky"]["curl"].is_string(), "{q}");
            break q["id"].as_str().unwrap().to_string();
        }
        assert!(t0.elapsed().as_secs() < 10, "the bridge never asked");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    ok("POST", &format!("/api/agents/asks/{id}"), json!({"decision": "deny", "message": "use req"})).await;
    let mut out = std::io::BufReader::new(br.stdout.take().unwrap());
    let mut got = String::new();
    while !got.contains("\"id\": 2") {
        got.clear();
        out.read_line(&mut got).unwrap();
        assert!(!got.is_empty(), "the bridge ended without answering");
    }
    assert!(got.contains("deny") && got.contains("use req"), "{got}");
    drop(inp);
    let _ = br.wait();
    println!("AGNT ok");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn hitl_redecide() {
    // approved while the agent was still writing it: the blank template can't be decided, and the filled-in version
    // that reappears in pending/ under the same name replaces the earlier decision (kept in .superseded/)
    let r = root();
    let h = r.join("00-hitl");
    let name = "20261206-144712_acme_action_redecide-test.md";
    let tpl = std::fs::read_to_string(h.join("templates/action.md")).unwrap();
    std::fs::write(h.join("pending").join(name), &tpl).unwrap();
    let l = ok("GET", "/api/hitl?target=acme", Value::Null).await;
    let it = l["pending"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap().clone();
    assert_eq!((it["blank"].clone(), it["decided"].clone()), (json!(true), json!([])), "{it}");
    let d = json!({"name": name, "decision": "approve"});
    refused("POST", "/api/hitl/decide", d.clone(), 409, "still the blank template").await;
    refused("POST", "/api/hitl/decide", json!({"name": name, "decision": "reject", "reason": "x"}), 409, "blank template").await;
    // the earlier, blank decision (made by an older HUNT) and the filled-in request under the same name
    std::fs::rename(h.join("pending").join(name), h.join("approved").join(name)).unwrap();
    let filled = tpl.replace("<one-line summary>", "3 GETs on /x").replace("<command exactly as it will run", "req acme https://acme.example/x");
    std::fs::write(h.join("pending").join(name), &filled).unwrap();
    let l = ok("GET", "/api/hitl?target=acme", Value::Null).await;
    let it = l["pending"].as_array().unwrap().iter().find(|i| i["name"] == name).unwrap().clone();
    assert_eq!((it["blank"].clone(), it["decided"].clone()), (json!(false), json!(["approved"])), "{it}");
    refused("POST", "/api/hitl/decide", d, 409, "replace it to decide this version").await;
    let res = ok("POST", "/api/hitl/decide", json!({"name": name, "decision": "approve", "replace": true})).await;
    assert_eq!(res["to"], format!("00-hitl/approved/{name}"));
    let now = std::fs::read_to_string(h.join("approved").join(name)).unwrap();
    assert!(now.contains("3 GETs on /x") && now.contains("- Decision: approved"), "{now}");
    let kept: Vec<_> = std::fs::read_dir(h.join(".superseded")).unwrap().flatten().map(|e| e.file_name().into_string().unwrap())
        .filter(|n| n.starts_with("20261206-144712_acme_action_redecide-test_approved_")).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(!h.join("pending").join(name).exists());
    for k in kept {
        std::fs::remove_file(h.join(".superseded").join(k)).unwrap();
    }
    std::fs::remove_file(h.join("approved").join(name)).unwrap();
}

/// Wait for a job to end; its public record.
async fn job_end(target: &str, id: &str, secs: u64) -> Value {
    let t0 = std::time::Instant::now();
    loop {
        let l = ok("GET", &format!("/api/jobs?target={target}"), Value::Null).await;
        let x = l.as_array().unwrap().iter().find(|x| x["id"] == id).cloned().unwrap();
        if x["running"] == false {
            return x;
        }
        assert!(t0.elapsed().as_secs() < secs, "job {id} never ended");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn agnt_continue() {
    // the human's usage limit stops a run; AGNT's Continue resumes that same conversation (claude -p … --resume <id>)
    let r = root();
    let cfg = r.join("../claude-cfg");
    let _ = std::fs::remove_dir_all(&cfg);
    std::env::set_var("CLAUDE_CONFIG_DIR", &cfg); // the fake claude keeps its "conversations" here; HUNT looks here
    let a = "/api/sessions/acme/agents";
    let j = ok("POST", a, json!({"agent": "hunter", "cls": "custom", "text": "LIMIT now", "confirm": true})).await;
    let id = j["job"]["id"].as_str().unwrap().to_string();
    let done = job_end("acme", &id, 20).await;
    let sid = "11111111-2222-4333-8444-555555555555";
    assert_eq!((done["rc"].clone(), done["meta"]["session_id"].clone()), (json!(1), json!(sid)), "{done}");
    assert_eq!(done["meta"]["limit"], "You've hit your 5-hour limit · resets 7:20pm (America/New_York)");
    assert_eq!((done["meta"]["agent"].clone(), done["meta"]["cls"].clone()), (json!("hunter"), json!("custom")));
    let m: Value = serde_json::from_str(&std::fs::read_to_string(r.join("50-targets/acme/session.json")).unwrap()).unwrap();
    assert!(m["events"].as_array().unwrap().iter().any(|e| e["text"].as_str().unwrap_or("").starts_with("agent hunter custom finished rc=1")
        && e["text"].as_str().unwrap().ends_with(" · usage limit")), "{m}");
    let o = ok("GET", a, Value::Null).await;
    assert_eq!((o["last_run"]["id"].as_str(), o["last_run"]["session_id"].as_str()), (Some(id.as_str()), Some(sid)), "{o}");
    assert!(o["last_run"]["limit"].as_str().unwrap().contains("5-hour limit"));

    // Continue: the dry run shows the resume and the "look first" prompt; the launch is the same agent, same conversation
    let d = ok("POST", a, json!({"resume": id, "dry_run": true})).await;
    let argv: Vec<String> = d["argv"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    assert_eq!(argv[argv.len() - 2..], ["--resume".to_string(), sid.to_string()], "{argv:?}");
    assert!(argv.windows(2).any(|w| w[0] == "--agent" && w[1] == "hunter"), "{argv:?}");
    let pr = d["prompt"].as_str().unwrap();
    assert!(pr.contains("usage limit ran out") && pr.contains("look at the current state first") && pr.contains("50-targets/acme/HELM.md"), "{pr}");
    let c = ok("POST", a, json!({"resume": id, "confirm": true})).await;
    assert_eq!((c["job"]["label"].clone(), c["job"]["group"].clone()), (json!("hunter custom (continued)"), json!("hunter")), "{c}");
    let cid = c["job"]["id"].as_str().unwrap().to_string();
    let cd = job_end("acme", &cid, 20).await;
    assert_eq!((cd["rc"].clone(), cd["meta"]["resumed_from"].clone(), cd["meta"]["session_id"].clone()), (json!(0), json!(id), json!(sid)), "{cd}");
    let logs = std::fs::read_dir(r.join("50-targets/acme/logs")).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("hunter-custom--continued-"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap()).collect::<String>();
    assert!(logs.contains(&format!("Resumed {sid}: Continue your previous run on acme")), "{logs}");
    // continuing a continued run keeps one " (continued)"
    let d = ok("POST", a, json!({"resume": cid, "dry_run": true})).await;
    assert!(d["prompt"].as_str().unwrap().contains("it ended, and the human asked you to keep going"), "{d}");
    assert_eq!(d["label"], "hunter custom (continued)");

    // refused: an unknown run, and one whose conversation Claude Code no longer keeps
    refused("POST", a, json!({"resume": "nope", "dry_run": true}), 404, "no finished agent run").await;
    std::fs::remove_dir_all(&cfg).unwrap();
    refused("POST", a, json!({"resume": id, "dry_run": true}), 409, "no longer keeps").await;
    let o = ok("GET", a, Value::Null).await;
    assert!(o["last_run"]["session_id"].is_null(), "{o}");
}

async fn teacher_settled(secs: u64) -> Value {
    let t0 = std::time::Instant::now();
    loop {
        let t = ok("GET", "/api/sessions/acme/teacher", Value::Null).await;
        if t["running"] == false {
            return t;
        }
        assert!(t0.elapsed().as_secs() < secs, "the teacher never finished: {t}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn teacher() {
    // AGNT's teacher: a read-only chat about the session. It reads the agents' conversations HUNT exports (masked),
    // follow-ups resume the same Claude conversation, and the other agents can't read those exports.
    let r = root();
    let cfg = r.join("../claude-cfg-teach");
    let _ = std::fs::remove_dir_all(&cfg);
    std::env::set_var("CLAUDE_CONFIG_DIR", &cfg);
    let tb = r.join("80-terminal/.run/teach/acme");
    let _ = std::fs::remove_dir_all(&tb);
    let t = "/api/sessions/acme/teacher";

    // an agent run whose conversation Claude Code keeps: a token in a tool output, and an output too long to keep whole
    let j = ok("POST", "/api/sessions/acme/agents", json!({"agent": "hunter", "cls": "custom", "text": "CLEAN teach me", "confirm": true})).await;
    let id = j["job"]["id"].as_str().unwrap().to_string();
    let done = job_end("acme", &id, 20).await;
    let sid = done["meta"]["session_id"].as_str().unwrap().to_string();
    let conv = cfg.join(format!("projects/-fake-workspace/{sid}.jsonl"));
    let big = format!("{}TAIL-MARKER", "A".repeat(9000));
    let lines = [
        json!({"type": "user", "message": {"content": "run hunter on acme"}, "timestamp": "2026-12-05T18:49:13Z"}),
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Probing /search."},
               {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "req acme 'https://acme.test/search?q=x'"}}]}}),
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1",
               "content": "HTTP 200\nAuthorization: Bearer abcdefgh12345678\nleak ghp_abcdefghijklmnopqrstuvwxyz0123"}]}}),
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t2", "content": big}]}}),
    ];
    std::fs::write(&conv, lines.iter().map(|l| l.to_string() + "\n").collect::<String>()).unwrap();

    let info = ok("GET", &format!("{t}/info"), Value::Null).await;
    assert!(info["runs"].as_array().unwrap().iter().any(|x| x["id"] == id.as_str() && x["conversation"] == true), "{info}");
    let st = ok("GET", t, Value::Null).await;
    assert_eq!((st["turns"].as_array().unwrap().len(), st["running"].clone()), (0, json!(false)), "{st}");

    // the first question: a fresh conversation that carries HUNT's briefing
    ok("POST", t, json!({"q": "What did the hunter find?"})).await;
    let st = teacher_settled(20).await;
    let turn = &st["turns"][0];
    let a = turn["a"].as_str().unwrap();
    assert_eq!(turn["state"], "done", "{st}");
    assert!(a.contains("Briefing: yes") && a.contains("Resumed: no") && a.contains("`50-targets/acme/notes/journal.md`"), "{a}");
    assert!(a.contains("api_key=***") && !a.contains("sk-abc"), "a secret in an answer is masked: {a}");
    assert!(!a.contains("Let me look"), "narration before a tool call isn't part of the answer: {a}");
    let steps: Vec<&str> = turn["steps"].as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect();
    assert!(steps.iter().any(|s| s.starts_with("Grep ")) && steps.iter().any(|s| s.contains("Let me look")), "{steps:?}");
    let tsid = st["session_id"].as_str().unwrap().to_string();
    assert_eq!((tsid.len(), turn["cost"].clone(), st["cost"].clone()), (36, json!(0.0123), json!(0.0123)), "{st}");

    // what it read: the export, masked and cut, 0600, and closed to the other agents
    let runs: Vec<_> = std::fs::read_dir(tb.join("runs")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".md")).collect();
    assert_eq!(runs.len(), 1);
    let ex = std::fs::read_to_string(runs[0].path()).unwrap();
    assert!(ex.contains("TOOL Bash: $ req acme 'https://acme.test/search?q=x'") && ex.contains("Bearer ***"), "{ex}");
    assert!(!ex.contains("ghp_abc") && !ex.contains("abcdefgh12345678"), "secrets masked in the export");
    // the 9,000-character output is cut (the file's header grows with every run that shares the session, so measure the As)
    let longest_a = ex.split(|c| c != 'A').map(str::len).max().unwrap_or(0);
    assert!(ex.contains("characters cut") && ex.contains("TAIL-MARKER") && longest_a < 6000, "long outputs cut to head + tail ({longest_a})");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(runs[0].metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let d = ok("POST", "/api/sessions/acme/agents", json!({"agent": "mapper", "dry_run": true})).await;
    let argv: Vec<&str> = d["argv"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert!(argv.iter().any(|x| x.starts_with("Read(//") && x.ends_with("80-terminal/.run/teach/**)")), "agents can't read the exports");
    assert!(argv.iter().any(|x| x.starts_with("Edit(//") && x.ends_with("80-terminal/.run/teach/**)")), "agents can't write them");

    // a follow-up resumes the same conversation, without the briefing (nothing changed)
    ok("POST", t, json!({"q": "How do I test it myself?"})).await;
    let st = teacher_settled(20).await;
    let a = st["turns"][1]["a"].as_str().unwrap();
    assert!(a.contains(&format!("Resumed: {tsid}")) && a.contains("Briefing: no") && a.contains("Changes: no"), "{a}");
    assert_eq!(st["cost"], json!(0.0246));
    // something changed since: the follow-up says so
    std::fs::write(r.join("50-targets/acme/findings/candidates/20261206_teach-test.md"), "# Candidate\n").unwrap();
    ok("POST", t, json!({"q": "Anything new?"})).await;
    let st = teacher_settled(20).await;
    assert!(st["turns"][2]["a"].as_str().unwrap().contains("Changes: yes"), "{st}");
    std::fs::remove_file(r.join("50-targets/acme/findings/candidates/20261206_teach-test.md")).unwrap();

    // the usage limit: an error that says so, and the conversation stays
    ok("POST", t, json!({"q": "LIMIT please"})).await;
    let st = teacher_settled(20).await;
    let e = st["turns"][3]["err"].as_str().unwrap();
    assert!(e.contains("usage limit ran out") && e.contains("5-hour limit"), "{e}");
    assert_eq!(st["session_id"], tsid.as_str());

    // busy, stop, refusals
    ok("POST", t, json!({"q": "SLOW one"})).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    refused("POST", t, json!({"q": "again"}), 409, "still answering").await;
    refused("POST", &format!("{t}/new"), Value::Null, 409, "press Stop first").await;
    ok("POST", &format!("{t}/stop"), Value::Null).await;
    let st = teacher_settled(5).await;
    assert_eq!(st["turns"][4]["state"], "stopped");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fake_claudes(), 0, "Stop ends the claude process too");
    refused("POST", t, json!({"q": "   "}), 409, "Type a question first").await;
    refused("GET", "/api/sessions/nosuch/teacher", Value::Null, 404, "no such session").await;
    refused("GET", "/api/sessions/bad%20name/teacher", Value::Null, 400, "bad session name").await;

    // Save to journal: the heading says it's the teacher's answer, saved by the human
    ok("POST", "/api/sessions/acme/journal", json!({"text": "Asked the teacher: x\nanswer line", "who": "teacher"})).await;
    let jr = std::fs::read_to_string(r.join("50-targets/acme/notes/journal.md")).unwrap();
    assert!(jr.contains("· teacher answer, saved by you\n- Asked the teacher: x\n- answer line"), "{jr}");

    // New conversation: archived, and the next question starts over with a briefing
    ok("POST", &format!("{t}/new"), Value::Null).await;
    assert_eq!(std::fs::read_dir(tb.join("history")).unwrap().count(), 1);
    let st = ok("GET", t, Value::Null).await;
    assert!(st["turns"].as_array().unwrap().is_empty() && st["session_id"].is_null(), "{st}");
    let _ = std::fs::remove_dir_all(&cfg);
    println!("TEACHER ok");
}
