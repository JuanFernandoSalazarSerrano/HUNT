//! 00-hitl queue: list requests, approve / reject them (the human's job; the terminal is the human's hand)
//! (port of backend/app/hitl.py).

use crate::paths::{inside, p, read_text, TEXT_LIMIT};
use crate::sessions::{event, hitl_fn_re};
use crate::util::{self, now};
use crate::{err, Or500, R};
use regex::NoExpand;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

pub const BOXES: &[&str] = &["pending", "approved", "rejected"];

/// Still the untouched template (the agent created it with hitl-request.sh and is filling it in): there is nothing to
/// decide yet. Same rule as req's, which refuses such a file as an approval.
pub fn blank(txt: &str) -> bool {
    crate::re!(r"(?m)^# (?:Action request|Finding review|Question): <[^>\n]*>\s*$|<command exactly as it will run").is_match(txt)
}

/// The boxes that already hold a decided file with this name (an earlier version of the same request).
fn decided_as(name: &str) -> Vec<&'static str> {
    ["approved", "rejected"].into_iter().filter(|b| p().hitl.join(b).join(name).is_file()).collect()
}

pub fn item(bx: &str, f: &Path) -> Map<String, Value> {
    let name = util::file_name(f);
    let m = hitl_fn_re().captures(&name);
    let md = fs::metadata(f).ok();
    let txt = read_text(f, 100_000);
    let title = crate::re!(r"(?m)^# (.+)$").captures(&txt).map(|c| c[1].to_string());
    let hours: u64 = crate::re!(r"(?m)^- Expires:\s*([0-9]+)\s*h")
        .captures(&txt)
        .map(|c| c[1].parse().unwrap_or(u64::MAX / 7200))
        .unwrap_or(24);
    let ctime = md.as_ref().map(util::ctime).unwrap_or(0.0);
    let g = |i: usize, d: &str| m.as_ref().map(|c| c[i].to_string()).unwrap_or_else(|| d.to_string());
    let mut o = Map::new();
    o.insert("box".into(), json!(bx));
    o.insert("name".into(), json!(name));
    o.insert("ts".into(), json!(g(1, "")));
    o.insert("target".into(), json!(g(2, "?")));
    o.insert("type".into(), json!(g(3, "?")));
    o.insert("slug".into(), json!(m.as_ref().map(|c| c[4].to_string()).unwrap_or_else(|| util::stem(f))));
    o.insert("title".into(), json!(title.unwrap_or_else(|| util::stem(f))));
    o.insert("mtime".into(), json!(md.as_ref().map(util::mtime).unwrap_or(0.0)));
    o.insert("ctime".into(), json!(ctime));
    o.insert("expired".into(), json!(bx == "approved" && now() - ctime > hours as f64 * 3600.0));
    o.insert("expires_h".into(), json!(hours));
    if bx == "pending" {
        o.insert("blank".into(), json!(blank(&txt)));
        o.insert("decided".into(), json!(decided_as(&name)));
    }
    o
}

/// The target a request file belongs to, from its name alone (the same rule `item` uses).
fn target_of(f: &Path) -> String {
    hitl_fn_re().captures(&util::file_name(f)).map(|c| c[2].to_string()).unwrap_or_else(|| "?".into())
}

pub fn list_all(target: Option<&str>) -> Value {
    let mut out = Map::new();
    let target = target.filter(|t| !t.is_empty());
    for b in BOXES {
        let d = p().hitl.join(b);
        let mut fs_: Vec<_> = util::glob(&d, "*.md")
            .into_iter()
            .filter(|f| f.is_file() && target.is_none_or(|t| target_of(f) == t))
            .map(|f| (util::mtime_of(&f), f))
            .collect();
        fs_.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        // newest 300 only, and only those are opened: approved/ and rejected/ grow forever
        let items: Vec<Value> = fs_.iter().take(300).map(|(_, f)| Value::Object(item(b, f))).collect();
        out.insert(b.to_string(), Value::Array(items));
    }
    Value::Object(out)
}

pub fn get(bx: &str, name: &str) -> R<Value> {
    if !BOXES.contains(&bx) {
        return err(400, "bad box");
    }
    let f = inside(&p().hitl.join(bx), name)?;
    if !f.is_file() {
        return err(404, "no such request");
    }
    let mut o = item(bx, &f);
    o.insert("text".into(), json!(read_text(&f, TEXT_LIMIT)));
    Ok(Value::Object(o))
}

pub fn decide(name: &str, decision: &str, conditions: &str, expires_h: i64, reason: &str, replace: bool) -> R<Value> {
    if decision != "approve" && decision != "reject" {
        return err(400, "decision must be approve / reject");
    }
    let src = inside(&p().hitl.join("pending"), name)?;
    if !src.is_file() {
        return err(404, "not in pending/ (already decided?)");
    }
    if decision == "reject" && reason.trim().is_empty() {
        return err(422, "say why it's rejected, so the agent can propose something else");
    }
    let expires_h = (if expires_h == 0 { 24 } else { expires_h }).clamp(1, 24 * 14);
    let mut txt = read_text(&src, 2_000_000);
    if blank(&txt) {
        return err(409, "this request is still the blank template: the agent is writing it. Wait until it's filled in, then decide");
    }
    let fname = util::file_name(&src);
    let earlier = decided_as(&fname);
    if !earlier.is_empty() && !replace {
        return err(409, format!("an earlier decision with this name is in 00-hitl/{}/: replace it to decide this version", earlier.join("/ and 00-hitl/")));
    }
    let label = if decision == "approve" {
        if conditions.trim().is_empty() { "approved" } else { "approved with changes" }
    } else {
        "rejected"
    };
    let cond = if decision == "approve" { conditions.trim().to_string() } else { format!("Reason: {}", reason.trim()) };
    let by = format!("human via HUNT terminal, {}", util::today("%Y-%m-%d %H:%M"));
    let fields = [
        ("Decision", label.to_string()),
        ("Conditions / changes", cond.replace('\n', " ")),
        ("Expires", format!("{expires_h}h")),
        ("By", by),
    ];
    if crate::re!(r"(?m)^- Decision:").is_match(&txt) {
        for (k, v) in &fields {
            let re = regex::Regex::new(&format!(r"(?m)^- {}:.*$", regex::escape(k))).or500()?;
            txt = re.replacen(&txt, 1, NoExpand(&format!("- {k}: {v}"))).into_owned();
        }
    } else {
        txt = txt.trim_end_matches('\n').to_string()
            + "\n\n---\n## Decision\n"
            + &fields.iter().map(|(k, v)| format!("- {k}: {v}\n")).collect::<String>();
    }
    let dst_dir = p().hitl.join(if decision == "approve" { "approved" } else { "rejected" });
    if !dst_dir.is_dir() {
        fs::create_dir(&dst_dir).or500()?;
    }
    let dst = dst_dir.join(&fname);
    // the earlier decision leaves approved/ and rejected/ (req and agents only trust those), kept in .superseded/
    let old: Vec<String> = earlier.iter().map(|b| format!("{b}/")).collect();
    for b in &earlier {
        let keep = p().hitl.join(".superseded");
        fs::create_dir_all(&keep).or500()?;
        let to = keep.join(format!("{}_{}_{}.md", util::stem(&src), b, util::today("%Y%m%d-%H%M%S")));
        fs::rename(p().hitl.join(b).join(&fname), to).or500()?;
    }
    fs::write(&src, &txt).or500()?;
    fs::rename(&src, &dst).or500()?; // rename sets ctime = now → the 24h approval clock starts here
    if let Some(m) = hitl_fn_re().captures(name) {
        let tail = if cond.is_empty() { String::new() } else { format!(": {}", util::take_chars(&cond, 80)) };
        let sup = if old.is_empty() { String::new() } else { format!(" (replaced the earlier decision in {})", old.join(", ")) };
        event(&m[2], &format!("{label} HITL {} '{}'{tail}{sup}", &m[3], &m[4]));
    }
    Ok(json!({"ok": true, "to": format!("00-hitl/{}/{fname}", util::file_name(&dst_dir))}))
}
