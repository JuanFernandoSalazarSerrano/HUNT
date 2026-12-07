//! The pipeline registry: `30-automation/pipelines/pipelines.conf`, a plain file the human owns.
//! One line per pipeline HUNT may start: `name | tier | label | options | what`. HUNT reads it on every use, so adding,
//! hiding or re-describing a pipeline needs no rebuild. A pipeline still runs only if its line is valid AND its script
//! `30-automation/pipelines/<name>.sh` exists; flags must be listed on its line. Lines that can't be read are reported
//! (RECN shows them), never guessed at. Same rules as backend/app/pipes.py, 30-automation/scripts/abc.py and lib.sh.

use crate::paths::p;
use crate::{err, Or500, R};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;

pub const REL: &str = "30-automation/pipelines/pipelines.conf";
const LIMIT: usize = 100_000;
const HIST: &str = ".history";

#[derive(Clone, Debug)]
pub struct Pipe {
    pub name: String,
    pub tier: String,
    pub label: String,
    pub flags: Vec<String>,
    pub what: String,
    pub exists: bool,
}

pub fn path() -> PathBuf {
    p().root.join(REL)
}

pub fn script(name: &str) -> PathBuf {
    p().root.join(format!("30-automation/pipelines/{name}.sh"))
}

/// Parse the registry text. Returns the valid pipelines in file order and one error per unreadable line.
pub fn parse(text: &str) -> (Vec<Pipe>, Vec<Value>) {
    let (mut out, mut errs): (Vec<Pipe>, Vec<Value>) = (Vec::new(), Vec::new());
    for (i, raw) in text.split('\n').enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut bad = |why: &str| errs.push(json!({"line": i + 1, "text": line, "why": why}));
        let f: Vec<&str> = line.splitn(5, '|').map(str::trim).collect();
        if f.len() != 5 {
            bad("needs 5 fields: name | tier | label | options | what");
            continue;
        }
        let (name, tier, label, opts, what) = (f[0], f[1], f[2], f[3], f[4]);
        if !crate::re!(r"^[a-z0-9][a-z0-9-]{0,40}$").is_match(name) {
            bad("name: lowercase letters, digits and dashes only");
            continue;
        }
        if !["T0", "T1", "T2"].contains(&tier) {
            bad("tier must be T0, T1 or T2");
            continue;
        }
        if label.is_empty() || label.chars().count() > 40 {
            bad("label: 1 to 40 characters");
            continue;
        }
        let flags: Vec<String> = if opts == "-" { Vec::new() } else { opts.split_whitespace().map(str::to_string).collect() };
        if let Some(x) = flags.iter().find(|x| !crate::re!(r"^--[a-z0-9][a-z0-9-]{0,30}$").is_match(x)) {
            bad(&format!("option {x}: options look like --name (or - for none)"));
            continue;
        }
        if out.iter().any(|q| q.name == name) {
            bad("this name is already listed above");
            continue;
        }
        out.push(Pipe { name: name.into(), tier: tier.into(), label: label.into(), flags, what: what.into(), exists: script(name).is_file() });
    }
    (out, errs)
}

fn read() -> Option<String> {
    fs::read(path()).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn load() -> (Vec<Pipe>, Vec<Value>) {
    match read() {
        Some(t) => parse(&t),
        None => (Vec::new(), vec![json!({"line": 0, "text": "", "why": format!("{REL} is missing: HUNT can't start any pipeline")})]),
    }
}

/// A pipeline HUNT may start right now: listed, valid, and its script exists.
pub fn runnable(name: &str) -> R<Pipe> {
    let Some(pipe) = load().0.into_iter().find(|q| q.name == name) else {
        return err(400, format!("unknown pipeline {name}: it isn't listed in {REL}"));
    };
    if !pipe.exists {
        return err(400, format!("pipeline {name} is listed, but 30-automation/pipelines/{name}.sh doesn't exist"));
    }
    Ok(pipe)
}

pub fn listing() -> Value {
    let text = read();
    let (pipes, errors) = load();
    json!({
        "file": REL,
        "text": text.unwrap_or_default(),
        "pipelines": pipes.iter().map(|q| json!({"name": q.name, "tier": q.tier, "label": q.label, "flags": q.flags, "what": q.what, "exists": q.exists})).collect::<Vec<_>>(),
        "errors": errors,
    })
}

/// Save the registry from RECN's editor. The previous version goes to 30-automation/pipelines/.history/.
pub fn put(text: &str) -> R<Value> {
    if text.chars().count() > LIMIT {
        return err(413, format!("pipelines.conf is limited to {LIMIT} characters"));
    }
    let f = path();
    let text = if !text.ends_with('\n') { format!("{text}\n") } else { text.to_string() };
    let old = read();
    if old.as_deref() != Some(text.as_str()) {
        if old.is_some() {
            let h = f.with_file_name(HIST);
            if !h.is_dir() {
                fs::create_dir(&h).or500()?;
            }
            let stamp = crate::util::today("%Y%m%d-%H%M%S");
            let mut dst = h.join(format!("pipelines.conf.{stamp}"));
            let mut n = 1;
            while dst.exists() {
                dst = h.join(format!("pipelines.conf.{stamp}_{n}"));
                n += 1;
            }
            fs::copy(&f, &dst).or500()?;
        }
        let tmp = f.with_file_name(format!(".pipelines.conf.{}.tmp", std::process::id()));
        fs::write(&tmp, &text).or500()?;
        fs::rename(&tmp, &f).or500()?;
    }
    Ok(listing())
}

/// INTEL <what>: one SecurityContext lookup as Markdown, for the command line and SURF's tech chips. All the logic
/// (CVE / product / package / repo / technology name through the human's vuln-intel-map.txt) is in
/// 30-automation/pipelines/vulnintel.py, a plain script; this only runs it. Nothing reaches a target.
pub fn intel(q: &str) -> R<Value> {
    let q = q.trim();
    if q.is_empty() || q.chars().count() > 200 {
        return err(400, "INTEL needs what to look up: a CVE id, vendor:product@version, eco/package@version, owner/repo or a technology name");
    }
    let script = p().root.join("30-automation/pipelines/vulnintel.py");
    let mut argv = vec!["/usr/bin/python3".to_string(), script.to_string_lossy().into_owned(), "intel".into()];
    argv.extend(q.split_whitespace().map(str::to_string));
    let (rc, out, er) = crate::util::run_cmd(&argv, &p().root, None, 150).or500()?;
    let tail: Vec<&str> = er.lines().rev().take(4).collect();
    Ok(json!({"query": q, "rc": rc, "text": out, "err": tail.into_iter().rev().collect::<Vec<_>>().join("\n")}))
}

/// RECN's list of wordlists for FUZZ_WORDLIST (the content pipeline): SecLists Web-Content and its api/ folder, dirb,
/// 20-resources/wordlists/{content,api,custom} and the session's wordlists/ (where --learn and --ai save theirs).
/// 30-automation/pipelines/content.py builds it, the same code that checks the list when the pipeline runs.
pub fn wordlists(target: &str) -> R<Value> {
    let t = crate::paths::tdir(target)?;
    let name = t.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let script = p().root.join("30-automation/pipelines/content.py");
    let argv = vec!["/usr/bin/python3".to_string(), "-I".into(), script.to_string_lossy().into_owned(), name, "wordlists".into()];
    let (rc, out, er) = crate::util::run_cmd(&argv, &p().root, None, 60).or500()?;
    match serde_json::from_str::<Value>(out.trim()) {
        Ok(v) => Ok(v),
        Err(_) => {
            let tail: Vec<&str> = er.lines().rev().take(3).collect();
            let code = rc.map(|c| c.to_string()).unwrap_or_else(|| "timeout".into());
            err(500, format!("content.py wordlists failed (exit {code}): {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn reads_good_lines_and_reports_bad_ones() {
        let t = "# c\n\nrecon-passive | T0 | passive recon | - | a → b\nbypass-403|T2|403 bypass|--helm --methods|x | y\n\
                 Bad Name | T1 | x | - | y\nscan | T3 | x | - | y\nmap | T1 | m | -permute | y\nonly | three | fields\n\
                 recon-passive | T1 | dup | - | y\n";
        let (ok, errs) = parse(t);
        assert_eq!(ok.iter().map(|q| q.name.as_str()).collect::<Vec<_>>(), ["recon-passive", "bypass-403"]);
        assert_eq!(ok[1].flags, ["--helm", "--methods"]);
        assert_eq!(ok[1].what, "x | y", "the last field keeps any further |");
        assert!(ok[0].flags.is_empty());
        let lines: Vec<u64> = errs.iter().map(|e| e["line"].as_u64().unwrap()).collect();
        assert_eq!(lines, [5, 6, 7, 8, 9]);
    }
}
