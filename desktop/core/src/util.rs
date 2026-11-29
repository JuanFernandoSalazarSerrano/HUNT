//! Small helpers that reproduce Python behaviour the screens depend on (splitlines, str(), repr(), %g,
//! datetime.fromisoformat, glob, shutil.which, Path.resolve(strict=False)).

use serde_json::Value;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[macro_export]
macro_rules! re {
    ($pat:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($pat).unwrap());
        &*RE
    }};
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub fn mtime(md: &fs::Metadata) -> f64 {
    md.mtime() as f64 + md.mtime_nsec() as f64 / 1e9
}

pub fn ctime(md: &fs::Metadata) -> f64 {
    md.ctime() as f64 + md.ctime_nsec() as f64 / 1e9
}

pub fn mtime_of(p: &Path) -> f64 {
    fs::metadata(p).map(|m| mtime(&m)).unwrap_or(0.0)
}

/// Python str.splitlines(): \n, \r\n, \r and the other Unicode line breaks; no trailing empty line.
/// Scans bytes: every break is ASCII or starts with the lead byte 0xC2 (U+0085) / 0xE2 (U+2028, U+2029), so each
/// cut lands on a char boundary. (Megabyte lists are split on every refresh: this runs a lot.)
pub fn splitlines(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        let brk = match b[i] {
            b'\n' | 0x0b | 0x0c | 0x1c | 0x1d | 0x1e => 1,
            b'\r' => if b.get(i + 1) == Some(&b'\n') { 2 } else { 1 },
            0xC2 if b.get(i + 1) == Some(&0x85) => 2,
            0xE2 if b.get(i + 1) == Some(&0x80) && matches!(b.get(i + 2), Some(0xA8 | 0xA9)) => 3,
            _ => 0,
        };
        if brk > 0 {
            out.push(&s[start..i]);
            i += brk;
            start = i;
        } else {
            i += 1;
        }
    }
    if start < b.len() {
        out.push(&s[start..]);
    }
    out
}

pub fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn last_chars(s: &str, n: usize) -> String {
    let c = s.chars().count();
    s.chars().skip(c.saturating_sub(n)).collect()
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `a or b` on JSON values.
pub fn or<'a>(a: Option<&'a Value>, b: &'a Value) -> &'a Value {
    match a {
        Some(v) if truthy(v) => v,
        _ => b,
    }
}

pub fn py_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let a = x.abs();
    if !(1e-4..1e16).contains(&a) {
        let s = format!("{:e}", x);
        let (m, e) = s.split_once('e').unwrap();
        let e: i32 = e.parse().unwrap_or(0);
        format!("{}e{}{:02}", m, if e < 0 { '-' } else { '+' }, e.abs())
    } else {
        let s = format!("{}", x);
        if s.contains('.') { s } else { s + ".0" }
    }
}

/// Python `f"{x:g}"`.
pub fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    if !x.is_finite() {
        return py_float(x);
    }
    let s = format!("{:.5e}", x);
    let (m, e) = s.split_once('e').unwrap();
    let e: i32 = e.parse().unwrap_or(0);
    let trim = |s: &str| -> String {
        if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() }
    };
    if !(-4..6).contains(&e) {
        format!("{}e{}{:02}", trim(m), if e < 0 { '-' } else { '+' }, e.abs())
    } else {
        trim(&format!("{:.*}", (5 - e).max(0) as usize, x))
    }
}

/// Python repr() of a str.
pub fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// Python str() of a JSON value (None / True / 5 / 5.0 / text / [..] / {..}).
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr_value(other),
    }
}

pub fn py_repr_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        Value::Number(n) => {
            if n.is_f64() { py_float(n.as_f64().unwrap_or(0.0)) } else { n.to_string() }
        }
        Value::String(s) => py_repr(s),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr_value).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter().map(|(k, v)| format!("{}: {}", py_repr(k), py_repr_value(v))).collect::<Vec<_>>().join(", ")
        ),
    }
}

pub fn num(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        _ => None,
    }
}

/// datetime.fromisoformat(s).timestamp(): naive times are local.
pub fn parse_iso_ts(s: &str) -> Option<f64> {
    use chrono::{FixedOffset, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
    let b = s.as_bytes();
    if s.len() < 10 || !s.is_char_boundary(10) {
        return None;
    }
    let date = NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d").ok()?;
    let rest = &s[10..];
    let (time, tz): (NaiveTime, Option<i32>) = if rest.is_empty() {
        (NaiveTime::MIN, None)
    } else {
        if !(b[10] == b'T' || b[10] == b' ') {
            return None;
        }
        let r = &rest[1..];
        let cut = r.find(['Z', '+', '-']).unwrap_or(r.len());
        let (tp, zp) = r.split_at(cut);
        let mut parts = tp.splitn(3, ':');
        let hh: u32 = digits(parts.next()?, 2)?;
        let mm: u32 = match parts.next() { Some(x) => digits(x, 2)?, None => 0 };
        let (ss, us): (u32, u32) = match parts.next() {
            Some(x) => {
                let (sec, frac) = x.split_once(['.', ',']).unwrap_or((x, ""));
                let sec = digits(sec, 2)?;
                let us = if frac.is_empty() {
                    if x.len() > 2 { return None; }
                    0
                } else {
                    if !frac.bytes().all(|c| c.is_ascii_digit()) { return None; }
                    let f6: String = format!("{:0<6}", &frac[..frac.len().min(6)]);
                    f6.parse().ok()?
                };
                (sec, us)
            }
            None => (0, 0),
        };
        let time = NaiveTime::from_hms_micro_opt(hh, mm, ss, us)?;
        let tz = if zp.is_empty() {
            None
        } else if zp == "Z" {
            Some(0)
        } else {
            let sign = if zp.starts_with('-') { -1 } else { 1 };
            let z = zp[1..].replace(':', "");
            if !z.bytes().all(|c| c.is_ascii_digit()) || !(z.len() == 2 || z.len() == 4 || z.len() == 6) {
                return None;
            }
            let h: i32 = z[0..2].parse().ok()?;
            let m: i32 = if z.len() >= 4 { z[2..4].parse().ok()? } else { 0 };
            let sec: i32 = if z.len() == 6 { z[4..6].parse().ok()? } else { 0 };
            Some(sign * (h * 3600 + m * 60 + sec))
        };
        (time, tz)
    };
    let ndt = NaiveDateTime::new(date, time);
    let ts = match tz {
        Some(off) => FixedOffset::east_opt(off)?.from_local_datetime(&ndt).single()?.timestamp_micros(),
        None => Local.from_local_datetime(&ndt).earliest()?.timestamp_micros(),
    };
    Some(ts as f64 / 1e6)
}

fn digits(s: &str, n: usize) -> Option<u32> {
    if s.len() == n && s.bytes().all(|c| c.is_ascii_digit()) { s.parse().ok() } else { None }
}

pub fn local_fmt(ts: f64, fmt: &str) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_opt(ts.floor() as i64, 0).single() {
        Some(d) => d.format(fmt).to_string(),
        None => String::new(),
    }
}

pub fn today(fmt: &str) -> String {
    chrono::Local::now().format(fmt).to_string()
}

/// fnmatch with only `*` (all our patterns): Path.glob(pattern) inside one directory.
fn wild(pat: &[u8], s: &[u8]) -> bool {
    match pat.split_first() {
        None => s.is_empty(),
        Some((b'*', rest)) => (0..=s.len()).any(|i| wild(rest, &s[i..])),
        Some((c, rest)) => s.first() == Some(c) && wild(rest, &s[1..]),
    }
}

/// `base.glob("dir/sub/prefix_*.ext")`: entries of one directory matching the last component, in readdir order.
pub fn glob(base: &Path, rel_pat: &str) -> Vec<PathBuf> {
    let (dir, pat) = match rel_pat.rsplit_once('/') {
        Some((d, p)) => (base.join(d), p),
        None => (base.to_path_buf(), rel_pat),
    };
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name();
            let nb = name.as_bytes();
            if nb.first() == Some(&b'.') && !pat.starts_with('.') {
                continue; // glob's * never matches a leading dot
            }
            if wild(pat.as_bytes(), nb) {
                out.push(dir.join(&name));
            }
        }
    }
    out
}

/// glob() sorted by path name (Python `sorted(t.glob(...))`).
pub fn glob_sorted(base: &Path, rel_pat: &str) -> Vec<PathBuf> {
    let mut v = glob(base, rel_pat);
    v.sort();
    v
}

/// glob() sorted by mtime, oldest first (stable, like Python's sort).
pub fn glob_by_mtime(base: &Path, rel_pat: &str) -> Vec<PathBuf> {
    let mut v: Vec<(f64, PathBuf)> = glob(base, rel_pat).into_iter().map(|p| (mtime_of(&p), p)).collect();
    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    v.into_iter().map(|x| x.1).collect()
}

pub fn newest(base: &Path, rel_pat: &str) -> Option<PathBuf> {
    glob_by_mtime(base, rel_pat).pop()
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// shutil.which()
pub fn which(cmd: &str) -> Option<PathBuf> {
    let exe = |p: &Path| fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false);
    if cmd.contains('/') {
        let p = PathBuf::from(cmd);
        return if exe(&p) { Some(p) } else { None };
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(cmd)).find(|p| exe(p))
}

pub fn rand_hex(n: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; n.div_ceil(2)];
    if fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)).is_err() {
        let t = now().to_bits() ^ (std::process::id() as u64).rotate_left(32);
        for (i, b) in buf.iter_mut().enumerate() {
            *b = (t >> ((i % 8) * 8)) as u8;
        }
    }
    buf.iter().map(|b| format!("{b:02x}")).collect::<String>()[..n].to_string()
}

/// Path.resolve(strict=False) / os.path.realpath: follow symlinks of the parts that exist, keep the rest.
pub fn resolve(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")).join(p)
    };
    let split = |p: &Path| -> Vec<OsString> {
        p.as_os_str().as_bytes().split(|c| *c == b'/').map(|s| OsString::from_vec(s.to_vec())).collect()
    };
    let mut todo: Vec<OsString> = split(&abs);
    todo.reverse();
    let mut out = PathBuf::from("/");
    let mut links = 0;
    while let Some(c) = todo.pop() {
        let cb = c.as_bytes();
        if cb.is_empty() || cb == b"." {
            continue;
        }
        if cb == b".." {
            out.pop();
            continue;
        }
        let next = out.join(&c);
        match fs::symlink_metadata(&next) {
            Ok(md) if md.file_type().is_symlink() && links < 40 => {
                links += 1;
                match fs::read_link(&next) {
                    Ok(target) => {
                        if target.is_absolute() {
                            out = PathBuf::from("/");
                        }
                        let mut parts = split(&target);
                        parts.reverse();
                        todo.extend(parts);
                    }
                    Err(_) => out = next,
                }
            }
            _ => out = next,
        }
    }
    out
}

/// The records of a JSON Lines file: split on \n only (a trailing \r is dropped). Not `splitlines`: a JSON string
/// may hold a raw U+0085 / U+2028 / U+2029 (Go escapes only the last two; a Windows-1252 "…" read as Latin-1 is
/// U+0085), and cutting there drops the record.
pub fn jsonl_lines(s: &str) -> impl Iterator<Item = &str> {
    s.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !l.is_empty())
}

/// Number of non-blank lines (Python: `sum(1 for l in open(p, "rb") if l.strip())`). Streams the file in 64 KB
/// chunks: the status bar counts every program's blocks.jsonl, and lists can be hundreds of MB.
pub fn count_lines(p: &Path) -> usize {
    use std::io::Read;
    let Ok(mut f) = fs::File::open(p) else { return 0 };
    let mut buf = [0u8; 64 * 1024];
    let (mut n, mut has) = (0usize, false);
    loop {
        let k = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let b = &buf[..k];
        let mut i = 0;
        while i < k {
            if has {
                // the line already counts: jump to its end (as fast as the old whole-file split)
                match b[i..].iter().position(|&c| c == b'\n') {
                    Some(j) => {
                        n += 1;
                        has = false;
                        i += j + 1;
                    }
                    None => break, // continues in the next chunk
                }
            } else {
                let c = b[i];
                has = c != b'\n' && !c.is_ascii_whitespace() && c != 0x0b; // bytes.strip() drops b" \t\n\r\x0b\x0c"
                i += 1;
            }
        }
    }
    n + has as usize
}

/// A cheap fingerprint of some files: path, size, mtime (ns) and inode of each, or "missing".
pub fn files_sig(paths: &[PathBuf]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut up = |b: &[u8]| {
        for c in b {
            h ^= *c as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    for pth in paths {
        up(pth.as_os_str().as_bytes());
        match fs::metadata(pth) {
            Ok(md) => up(format!("|{}|{}|{}|{}", md.len(), md.mtime(), md.mtime_nsec(), md.ino()).as_bytes()),
            Err(_) => up(b"|-"),
        }
    }
    h
}

/// Results the screens ask for again and again (every change-feed tick refetches the open screens) are
/// recomputed only when one of their input files changed. Small: cleared when it grows past 64 entries.
pub fn memo(key: &str, inputs: &[PathBuf], f: impl FnOnce() -> crate::R<Value>) -> crate::R<Value> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    static CACHE: LazyLock<Mutex<HashMap<String, (u64, Value)>>> = LazyLock::new(Default::default);
    let sig = files_sig(inputs);
    if let Some((s, v)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(key) {
        if *s == sig {
            return Ok(v.clone());
        }
    }
    let v = f()?; // computed outside the lock; if an input changed meanwhile, the next call recomputes
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if c.len() >= 64 {
        c.clear();
    }
    c.insert(key.to_string(), (sig, v.clone()));
    Ok(v)
}

/// Run a program with a timeout; returns (rc, stdout, stderr). rc is None on timeout (the process is killed).
pub fn run_cmd(argv: &[String], cwd: &Path, stdin: Option<&str>, timeout_s: u64) -> std::io::Result<(Option<i32>, String, String)> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).current_dir(cwd).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd.spawn()?;
    if let (Some(s), Some(mut w)) = (stdin, child.stdin.take()) {
        let s = s.to_string();
        std::thread::spawn(move || {
            let _ = w.write_all(s.as_bytes());
        });
    }
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let to = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let te = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_s);
    let rc = loop {
        if let Some(st) = child.try_wait()? {
            break st.code().or(Some(-1));
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let out = String::from_utf8_lossy(&to.join().unwrap_or_default()).into_owned();
    let er = String::from_utf8_lossy(&te.join().unwrap_or_default()).into_owned();
    Ok((rc, out, er))
}

/// Python `json.dumps(v)` / `json.dumps(v, indent=n)`: same separators and ASCII escaping as the old server's files.
pub fn py_dumps(v: &Value, indent: Option<usize>) -> String {
    let mut out = String::new();
    dump(v, indent, 0, &mut out);
    out
}

fn dump_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut b = [0u16; 2];
                for u in c.encode_utf16(&mut b) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn dump(v: &Value, indent: Option<usize>, lvl: usize, out: &mut String) {
    let nl = |out: &mut String, l: usize| {
        if let Some(n) = indent {
            out.push('\n');
            out.push_str(&" ".repeat(n * l));
        }
    };
    let sep = if indent.is_some() { "," } else { ", " };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if n.is_f64() {
                let f = n.as_f64().unwrap_or(0.0);
                out.push_str(&if f.is_nan() { "NaN".into() } else if f.is_infinite() { if f > 0.0 { "Infinity".into() } else { "-Infinity".into() } } else { py_float(f) });
            } else {
                out.push_str(&n.to_string());
            }
        }
        Value::String(s) => dump_str(s, out),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(sep);
                }
                nl(out, lvl + 1);
                dump(x, indent, lvl + 1, out);
            }
            nl(out, lvl);
            out.push(']');
        }
        Value::Object(o) => {
            if o.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(sep);
                }
                nl(out, lvl + 1);
                dump_str(k, out);
                out.push_str(": ");
                dump(x, indent, lvl + 1, out);
            }
            nl(out, lvl);
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitlines_like_python() {
        assert_eq!(splitlines("a\nb\r\nc\rd\n"), vec!["a", "b", "c", "d"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("\n\nx"), vec!["", "", "x"]);
        assert_eq!(splitlines("é\u{85}ü\u{2028}x\u{2029}y\x0bz\x1c"), vec!["é", "ü", "x", "y", "z"]);
        assert_eq!(splitlines("a\r"), vec!["a"]);
        assert_eq!(splitlines("\u{2027}\u{a0}"), vec!["\u{2027}\u{a0}"]); // look-alike bytes, not breaks
    }

    #[test]
    fn jsonl_keeps_records_whole() {
        let s = "{\"t\":\"a\u{85}b\u{2028}c\"}\r\n\n{\"t\":2}\n";
        let v: Vec<&str> = jsonl_lines(s).collect();
        assert_eq!(v, vec!["{\"t\":\"a\u{85}b\u{2028}c\"}", "{\"t\":2}"]);
        assert!(serde_json::from_str::<Value>(v[0]).is_ok());
    }

    #[test]
    fn counts_non_blank_lines() {
        let d = std::env::temp_dir().join(format!("hunt-core-test-{}", rand_hex(8)));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("x.txt");
        fs::write(&f, "a\n\n  \n\x0b\nb\r\n c").unwrap();
        assert_eq!(count_lines(&f), 3);
        let big: String = (0..300_000).map(|i| if i % 3 == 0 { "\n".to_string() } else { format!("line {i}\n") }).collect();
        fs::write(&f, &big).unwrap();
        assert_eq!(count_lines(&f), 200_000);
        assert_eq!(count_lines(&d.join("missing")), 0);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn g_format() {
        for (x, want) in [(5.0, "5"), (0.5, "0.5"), (2.25, "2.25"), (1000.0, "1000"), (1234567.0, "1.23457e+06"),
                          (0.00001, "1e-05"), (0.0001, "0.0001"), (123456.0, "123456"), (1.0 / 3.0, "0.333333")] {
            assert_eq!(fmt_g(x), want, "{x}");
        }
    }

    #[test]
    fn float_repr() {
        assert_eq!(py_float(5.0), "5.0");
        assert_eq!(py_float(0.1), "0.1");
        assert_eq!(py_float(1e16), "1e+16");
        assert_eq!(py_float(1e-5), "1e-05");
    }

    #[test]
    fn iso() {
        assert_eq!(parse_iso_ts("2026-11-26T15:40:00-05:00"), Some(1795725600.0));
        assert_eq!(parse_iso_ts("2026-11-26T20:40:00Z"), Some(1795725600.0));
        assert_eq!(parse_iso_ts("2026-11-26T20:40:00.5+00:00"), Some(1795725600.5));
        assert!(parse_iso_ts("garbage").is_none());
        assert!(parse_iso_ts("2026-11-26T20:40:00 junk").is_none());
    }

    #[test]
    fn repr() {
        assert_eq!(py_repr("ab"), "'ab'");
        assert_eq!(py_repr("it's"), "\"it's\"");
        assert_eq!(py_repr_value(&serde_json::json!({"X": "1"})), "{'X': '1'}");
        let v = serde_json::json!({"a": [1, 2.5, "é\"x"], "b": {}, "c": null});
        assert_eq!(py_dumps(&v, None), r#"{"a": [1, 2.5, "\u00e9\"x"], "b": {}, "c": null}"#);
        assert_eq!(py_dumps(&serde_json::json!({"a": [1], "b": []}), Some(2)), "{\n  \"a\": [\n    1\n  ],\n  \"b\": []\n}");
    }
}
