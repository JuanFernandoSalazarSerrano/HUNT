//! HELM tab: the human's steering text (00-hitl/HELM.md, 50-targets/<t>/HELM.md). Port of backend/app/helmio.py.
//! The approval rules come from 30-automation/scripts/helm.py through bridge.py (the one HELM parser); this module
//! only reads the files and saves them with history. Saving is a human action: agents never call the terminal.

use crate::paths::{p, rel_root, tdir};
use crate::sessions::{bridge, event};
use crate::{err, Or500, R};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const LIMIT: usize = 200_000;
const HIST: &str = ".helm-history";

fn hist_ok(name: &str) -> bool {
    crate::re!(r"^HELM\.md\.\d{8}-\d{6}(_\d+)?$").is_match(name)
}

fn file(scope: &str, target: Option<&str>) -> R<PathBuf> {
    match scope {
        "global" => Ok(p().hitl.join("HELM.md")),
        "session" => match target.filter(|t| !t.is_empty()) {
            Some(t) => Ok(tdir(t)?.join("HELM.md")),
            None => err(400, "a session HELM needs a target"),
        },
        _ => err(400, "scope must be global or session"),
    }
}

fn one(f: &Path, label: &str, approvals: Value) -> Value {
    let mut hist: Vec<(f64, String)> = fs::read_dir(f.with_file_name(HIST))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|x| x.is_file() && hist_ok(&crate::util::file_name(x)))
                .map(|x| (crate::util::mtime_of(&x), crate::util::file_name(&x)))
                .collect()
        })
        .unwrap_or_default();
    hist.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let text = if f.is_file() { String::from_utf8_lossy(&fs::read(f).unwrap_or_default()).into_owned() } else { String::new() };
    json!({
        "label": label, "path": rel_root(f), "empty": text.trim().is_empty(), "text": text,
        "mtime": if f.is_file() { json!(crate::util::mtime_of(f)) } else { Value::Null },
        "approvals": approvals,
        "history": hist.into_iter().take(30).map(|(m, n)| json!({"name": n, "mtime": m})).collect::<Vec<_>>(),
    })
}

pub fn get(target: Option<&str>) -> R<Value> {
    let target = target.filter(|t| !t.is_empty());
    let td = match target {
        Some(t) => Some(tdir(t)?),
        None => None,
    };
    let rep = bridge(&["helm", target.unwrap_or("")], None)?;
    let ap = |k: &str| rep.get(k).and_then(|x| x.get("approvals")).cloned().unwrap_or(json!([]));
    Ok(json!({
        "stop": p().stop.exists(),
        "global": one(&p().hitl.join("HELM.md"), "global", ap("global")),
        "session": match (target, td) {
            (Some(t), Some(d)) => one(&d.join("HELM.md"), t, ap("session")),
            _ => Value::Null,
        },
    }))
}

pub fn history(scope: &str, target: Option<&str>, name: &str) -> R<Value> {
    if !hist_ok(name) {
        return err(400, "bad history name");
    }
    let f = file(scope, target)?.with_file_name(HIST).join(name);
    if !f.is_file() {
        return err(404, "no such version");
    }
    Ok(json!({"text": String::from_utf8_lossy(&fs::read(&f).or500()?), "mtime": crate::util::mtime_of(&f)}))
}

pub fn put(scope: &str, target: Option<&str>, text: &str) -> R<Value> {
    if text.chars().count() > LIMIT {
        return err(413, format!("HELM is limited to {LIMIT} characters"));
    }
    let f = file(scope, target)?;
    let text = if !text.trim().is_empty() && !text.ends_with('\n') { format!("{text}\n") } else { text.to_string() };
    let old = if f.is_file() { Some(String::from_utf8_lossy(&fs::read(&f).or500()?).into_owned()) } else { None };
    if old.as_deref() != Some(text.as_str()) {
        if old.is_some() {
            let h = f.with_file_name(HIST);
            if !h.is_dir() {
                fs::create_dir(&h).or500()?;
            }
            let stamp = crate::util::today("%Y%m%d-%H%M%S");
            let mut dst = h.join(format!("HELM.md.{stamp}"));
            let mut n = 1;
            while dst.exists() {
                dst = h.join(format!("HELM.md.{stamp}_{n}"));
                n += 1;
            }
            fs::copy(&f, &dst).or500()?;
            if let Ok(m) = fs::metadata(&f).and_then(|md| md.modified()) {
                // the old version keeps its time: helm.py reads it to say how long an approval line has been there
                let _ = fs::File::options().write(true).open(&dst).and_then(|x| x.set_modified(m));
            }
        }
        let tmp = f.with_file_name(format!(".HELM.md.{}.tmp", std::process::id()));
        fs::write(&tmp, &text).or500()?;
        fs::rename(&tmp, &f).or500()?;
        if scope == "session" {
            event(target.unwrap_or(""), "edited HELM.md in the terminal");
        }
    }
    get(if scope == "session" { target } else { None })
}
