//! Workspace paths and safe path resolution (port of backend/app/paths.py).

use crate::util::{self, resolve};
use crate::{err, R};
use serde_json::{Map, Value};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub struct Paths {
    pub root: PathBuf,
    pub term: PathBuf,
    pub targets: PathBuf,
    pub hitl: PathBuf,
    pub stop: PathBuf,
    pub secrets: PathBuf,
    pub hunts: PathBuf,
    pub chaos: PathBuf,
}

fn expanduser(s: &std::ffi::OsStr) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    let st = s.to_string_lossy();
    if st == "~" {
        home
    } else if let Some(rest) = st.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(s)
    }
}

impl Paths {
    fn from_env() -> Paths {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        // default: the workspace this crate was built in (core/ → desktop/ → 80-terminal/ → Tools/)
        let root = std::env::var_os("HUNT_ROOT")
            .map(|s| expanduser(&s))
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."));
        let root = resolve(&root);
        let hitl = root.join("00-hitl");
        Paths {
            term: root.join("80-terminal"),
            targets: root.join("50-targets"),
            stop: hitl.join("STOP"),
            secrets: root.join(".secrets"),
            hunts: std::env::var_os("HUNTS_DIR").map(|s| expanduser(&s)).unwrap_or_else(|| home.join("Desktop/Hunts")),
            chaos: std::env::var_os("CHAOS_LIST")
                .map(|s| expanduser(&s))
                .unwrap_or_else(|| home.join("Desktop/chaos-bugbounty-list.json")),
            hitl,
            root,
        }
    }
}

pub fn p() -> &'static Paths {
    static P: OnceLock<Paths> = OnceLock::new();
    P.get_or_init(Paths::from_env)
}

pub fn valid_name(name: &str) -> bool {
    crate::re!(r"^[a-z0-9][a-z0-9._-]{0,62}$").is_match(name) && name != "_template" && !name.contains("..")
}

/// The target workspace (50-targets/<name>, usually a symlink into ~/Desktop/Hunts).
pub fn tdir(name: &str) -> R<PathBuf> {
    if !valid_name(name) {
        return err(400, format!("bad session name: {}", util::py_repr(name)));
    }
    let t = p().targets.join(name);
    if !t.is_dir() {
        return err(404, format!("no such session: {name}"));
    }
    Ok(t)
}

/// Resolve rel under base; refuse traversal and anything secret.
pub fn inside(base: &Path, rel: &str) -> R<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\0') {
        return err(400, "bad path");
    }
    let b = resolve(base);
    let pth = resolve(&b.join(rel));
    if pth != b && !pth.starts_with(&b) {
        return err(403, "path escapes the session");
    }
    let name = util::file_name(&pth);
    if pth.components().any(|c| c.as_os_str() == ".secrets") || name.ends_with(".env") || name.contains("cookies") {
        return err(403, "secrets are never served");
    }
    Ok(pth)
}

/// Path relative to Tools/ the way agents see it (50-targets/<t>/..., not the Desktop location).
pub fn rel_root(pth: &Path) -> String {
    match pth.strip_prefix(&p().root) {
        Ok(r) => r.to_string_lossy().into_owned(),
        Err(_) => pth.to_string_lossy().into_owned(),
    }
}

pub fn read_text(pth: &Path, limit: usize) -> String {
    let Ok(f) = fs::File::open(pth) else { return String::new() };
    let mut data = Vec::new();
    if f.take(limit as u64 + 1).read_to_end(&mut data).is_err() {
        return String::new();
    }
    let over = data.len() > limit;
    data.truncate(limit);
    let mut s = String::from_utf8_lossy(&data).into_owned();
    if over {
        s.push_str("\n… [truncated]");
    }
    s
}

pub const TEXT_LIMIT: usize = 512_000;

/// The END of a file (logs grow at the bottom: the newest lines are what matter). Drops a cut first line.
pub fn tail_text(pth: &Path, limit: usize) -> String {
    let Ok(mut f) = fs::File::open(pth) else { return String::new() };
    let Ok(size) = f.seek(SeekFrom::End(0)) else { return String::new() };
    if f.seek(SeekFrom::Start(size.saturating_sub(limit as u64))).is_err() {
        return String::new();
    }
    let mut data = Vec::new();
    if f.read_to_end(&mut data).is_err() {
        return String::new();
    }
    if size > limit as u64 {
        data = match data.iter().position(|c| *c == b'\n') {
            Some(i) => data[i + 1..].to_vec(),
            None => Vec::new(),
        };
    }
    String::from_utf8_lossy(&data).into_owned()
}

/// JSONL rows from the end of a file. Skips broken lines and anything that isn't an object.
pub fn json_lines(pth: &Path, limit: usize) -> Vec<Map<String, Value>> {
    util::jsonl_lines(&tail_text(pth, limit))
        .filter_map(|l| match serde_json::from_str::<Value>(l) {
            Ok(Value::Object(o)) => Some(o),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("acme"));
        assert!(valid_name("zz_two"));
        assert!(!valid_name("_template"));
        assert!(!valid_name("a..b"));
        assert!(!valid_name("Acme"));
        assert!(!valid_name("acme\n"));
    }

    #[test]
    fn tail_drops_cut_line() {
        let d = std::env::temp_dir().join(format!("hunt-core-test-{}", util::rand_hex(8)));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("x.log");
        fs::write(&f, "first line\nsecond\nthird\n").unwrap();
        assert_eq!(tail_text(&f, 13), "third\n");
        assert_eq!(tail_text(&f, 1000), "first line\nsecond\nthird\n");
        fs::write(&f, "{\"a\":1}\nnot json\n[1,2]\n{\"b\":2}\n").unwrap();
        let rows = json_lines(&f, 1000);
        assert_eq!(rows.len(), 2);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn inside_guards() {
        let d = std::env::temp_dir().join(format!("hunt-core-test-{}", util::rand_hex(8)));
        fs::create_dir_all(d.join("notes")).unwrap();
        assert!(inside(&d, "notes/x.md").is_ok());
        assert_eq!(inside(&d, "../etc/passwd").unwrap_err().status, 403);
        assert_eq!(inside(&d, "/etc/passwd").unwrap_err().status, 400);
        assert_eq!(inside(&d, "a.env").unwrap_err().status, 403);
        assert_eq!(inside(&d, "x/.secrets/k").unwrap_err().status, 403);
        assert_eq!(inside(&d, "cookies.json").unwrap_err().status, 403);
        std::os::unix::fs::symlink("/etc", d.join("out")).unwrap();
        assert_eq!(inside(&d, "out/passwd").unwrap_err().status, 403);
        fs::remove_dir_all(&d).unwrap();
    }
}
