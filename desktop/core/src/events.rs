//! Change feed: every 2 s, a fingerprint of the files that matter. The screens refetch whatever changed
//! (port of the /api/events loop in backend/app/main.py).
//!
//! Keys: "global", "proxies", and one "<target>/<area>" per area of each session (see [`AREAS`]). Splitting a
//! session into areas matters while a pipeline runs: it appends to logs/ every second, and that alone must not
//! make every screen of the session (and the session list, which runs abc.py) reload. The old Python server
//! sends one plain "<target>" key instead; the screens treat that as "everything in that session".

use crate::data::FIND_DIRS;
use crate::jobs;
use crate::paths::p;
use crate::sessions::all_target_dirs;
use crate::util;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf29ce484222325)
    }
    fn up(&mut self, b: &[u8]) {
        for c in b {
            self.0 ^= *c as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}

fn sig(paths: &[PathBuf]) -> String {
    let mut h = Fnv::new();
    let stamp = |h: &mut Fnv, label: &[u8], md: &fs::Metadata| {
        h.up(label);
        h.up(format!("{}{}{}", md.mtime(), md.mtime_nsec(), md.len()).as_bytes());
    };
    for pth in paths {
        if pth.is_dir() {
            let mut kids: Vec<PathBuf> = fs::read_dir(pth).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
            kids.sort();
            for c in kids {
                match fs::metadata(&c) {
                    Ok(md) => stamp(&mut h, util::file_name(&c).as_bytes(), &md),
                    Err(_) => h.up(b"-"),
                }
            }
        } else {
            match fs::metadata(pth) {
                Ok(md) => stamp(&mut h, pth.as_os_str().as_encoded_bytes(), &md),
                Err(_) => h.up(b"-"),
            }
        }
    }
    format!("{:016x}", h.0)[..10].to_string()
}

/// The areas of a session and the folders each one watches (direct children only, by name, size and mtime).
/// "meta" = the files at the session root (program.md, SUMMARY.md, HELM.md, session.json);
/// "runs" = the low-churn records in logs/ (blocks, terminal jobs, pipeline summaries); "logs" = all of logs/.
/// The screens map each of their queries to the areas it reads (frontend/src/ui.tsx, AREAS_OF).
pub const AREAS: &[(&str, &[&str])] = &[
    ("recon", &["recon/http", "recon/subdomains", "recon/js", "recon/dns", "recon/urls", "recon/params", "recon/waf"]),
    ("scans", &["scans"]),
    ("notes", &["notes"]),
    ("scope", &["scope"]),
    ("logs", &["logs"]),
];

/// Regular files directly in `dir` (not sub-folders: their mtime changes whenever a file appears in them).
fn sig_root_files(dir: &std::path::Path) -> String {
    let files: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false)).map(|e| e.path()).collect())
        .unwrap_or_default();
    let mut files = files;
    files.sort();
    sig(&files)
}

pub fn fingerprint() -> BTreeMap<String, String> {
    let hitl = &p().hitl;
    let mut out = BTreeMap::new();
    let g = sig(&[hitl.join("pending"), hitl.join("approved"), hitl.join("rejected"), p().stop.clone(), p().targets.clone(),
                  hitl.join("HELM.md"), crate::pipes::path()]);
    out.insert("global".to_string(), g + &jobs::running_count().to_string());
    out.insert("proxies".to_string(), crate::proxies::signature());
    // ASK's conversation (a question asked from a shell or the old version shows up too) and the manual it answers from.
    // '@' can't start a session name, so these never clash with the old server's plain "<session>" keys.
    out.insert("@ask".to_string(), sig(&[p().term.join(".run/ask/thread.json")]));
    out.insert("@manual".to_string(), sig(&[p().term.join("docs/manual/index.html")]));
    for d in all_target_dirs() {
        let t = util::file_name(&d);
        for (area, rels) in AREAS {
            let ps: Vec<PathBuf> = rels.iter().map(|r| d.join(r)).collect();
            out.insert(format!("{t}/{area}"), sig(&ps));
        }
        let find: Vec<PathBuf> = FIND_DIRS.iter().map(|(_, rel)| d.join(rel)).collect();
        out.insert(format!("{t}/find"), sig(&find));
        out.insert(format!("{t}/meta"), sig_root_files(&d));
        let mut runs = vec![d.join("logs/blocks.jsonl"), d.join("logs/terminal-jobs.jsonl")];
        runs.extend(util::glob_sorted(&d, "logs/summary_*.md"));
        out.insert(format!("{t}/runs"), sig(&runs));
    }
    out
}

/// Keys whose fingerprint changed (or appeared / disappeared) since `last`.
pub fn changed(last: &BTreeMap<String, String>, cur: &BTreeMap<String, String>) -> Vec<String> {
    let mut v: Vec<String> = cur.iter().filter(|(k, s)| last.get(*k) != Some(*s)).map(|(k, _)| k.clone()).collect();
    v.extend(last.keys().filter(|k| !cur.contains_key(*k)).cloned());
    v
}

/// Runs until `sink` returns false (or the future is dropped). The first call sends every key.
pub async fn feed(mut sink: impl FnMut(Vec<String>) -> bool) {
    let mut last = BTreeMap::new();
    loop {
        let cur = tokio::task::spawn_blocking(fingerprint).await.unwrap_or_default();
        let ch = changed(&last, &cur);
        if !ch.is_empty() {
            if !sink(ch) {
                return;
            }
            last = cur;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}
