//! Render program.md from the wizard answers, in exactly the format req.parse_program / abc.py / program-env read
//! (port of backend/app/programfile.py).

use crate::util::fmt_g;
use serde::Deserialize;
use std::collections::HashMap;

fn d_label() -> String {
    "A".into()
}
fn d_platform() -> String {
    "unknown".into()
}
fn d_type() -> String {
    "public".into()
}
fn d_safe() -> String {
    "yes".into()
}
fn d_tier() -> String {
    "T1".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Account {
    #[serde(default = "d_label")]
    pub label: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Wizard {
    pub name: String,
    #[serde(default = "d_platform")]
    pub platform: String,
    #[serde(default)]
    pub program_url: String,
    #[serde(default = "d_type", rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub rewards: HashMap<String, String>,
    #[serde(default = "d_safe")]
    pub safe_harbor: String,
    #[serde(default)]
    pub rules: String,
    #[serde(default)]
    pub in_scope: Vec<String>,
    #[serde(default)]
    pub out_scope: Vec<String>,
    #[serde(default)]
    pub rate_limit: Option<f64>,
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub user_agent: String,
    #[serde(default)]
    pub banned: String,
    #[serde(default)]
    pub path_limits: String,
    #[serde(default)]
    pub evasion: bool,
    #[serde(default = "d_tier")]
    pub max_tier: String,
    #[serde(default)]
    pub approve_fuzz: bool,
    #[serde(default)]
    pub approve_parambf: bool,
    #[serde(default)]
    pub approve_nuclei_full: bool,
    #[serde(default)]
    pub approve_ports_full: bool,
    #[serde(default)]
    pub approve_accounts: String,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub oos_types: String,
    #[serde(default)]
    pub focus: String,
}

pub fn hdr_re() -> &'static regex::Regex {
    crate::re!(r"^\s*([A-Za-z0-9-]+)\s*:\s*(\S.*?)\s*$")
}

pub fn clean_line(s: &str) -> String {
    s.replace('`', "'").replace('|', "/").replace('\n', " ").trim().to_string()
}

pub fn errors(w: &Wizard) -> Vec<String> {
    let mut e = Vec::new();
    if w.max_tier != "T0" && w.max_tier != "T1" {
        e.push("max tier must be T0 or T1 (T2 work goes through approvals)".to_string());
    }
    if let Some(r) = w.rate_limit {
        if !(r > 0.0 && r <= 1000.0) {
            e.push("rate limit must be between 0 and 1000 req/s".into());
        }
    }
    for h in &w.headers {
        if !h.trim().is_empty() && !hdr_re().is_match(h) {
            e.push(format!("header must look like 'Name: value': {}", crate::util::py_repr(h)));
        }
    }
    let plat = if w.platform.is_empty() { "unknown" } else { &w.platform };
    if !crate::re!(r"^[A-Za-z0-9._-]+$").is_match(plat) {
        e.push("platform must be [A-Za-z0-9._-]".into());
    }
    // an empty in-scope list is allowed (add hosts later in SCOP): scope-check refuses everything until then
    e
}

pub fn render(w: &Wizard) -> String {
    let today = crate::util::today("%Y-%m-%d");
    let rw = |k: &str| clean_line(w.rewards.get(k).map(String::as_str).unwrap_or(""));
    let hdrs: Vec<String> = w.headers.iter().filter(|h| !h.trim().is_empty()).map(|h| format!("`{}`", clean_line(h))).collect();
    let hdrs = if hdrs.is_empty() { "none".to_string() } else { hdrs.join(" ") };
    let ua = if w.user_agent.trim().is_empty() { "none".to_string() } else { format!("`{}`", clean_line(&w.user_agent)) };
    let rate = match w.rate_limit {
        Some(r) if r != 0.0 => format!("{} req/s", fmt_g(r)),
        _ => "not stated. If empty, agents use 5 req/s.".to_string(),
    };
    let bx = |on: bool| if on { "x" } else { " " };
    let rules = if w.rules.trim().is_empty() {
        "<Paste the program rules verbatim, with the date you copied them.>".to_string()
    } else {
        w.rules.trim().to_string()
    };
    let or = |s: String, d: &str| if s.is_empty() { d.to_string() } else { s };
    let name = &w.name;
    format!(
        "# {name}

> **Human-owned file.** Agents read it and never edit it. Created with the HUNT terminal wizard.

| Field | Value |
|---|---|
| Platform | {platform} |
| Program URL | {url} |
| Type | {kind} |
| Status | **active** (active / paused / archived) |
| Started | {today} |
| Rewards | Crit: {crit} · High: {high} · Med: {med} · Low: {low} |
| Safe harbor | {safe} |

## Rules of engagement
_Copied {today}:_

{rules}

## Testing requirements
- **Rate limit:** {rate}
- **Required headers:** {hdrs}
- **User-Agent requirement:** {ua}
- **Test accounts:** in `.secrets/targets/{name}.env` (never paste credentials here)
- **Banned tests / tools:** {banned}
- **Path-level scope limits:** {paths}. scope-check.py checks hosts only
- **WAF / anti-bot evasion allowed:** {evasion}   (yes / no. Only \"yes\" if the program rules permit it. With \"no\", `req` uses one Chrome fingerprint and asks you when blocked)

## Agent autonomy for this program
- **Max autonomous tier:** {tier}    (T0 = passive only · T1 = light active)
- **Standing approvals** (T2 action types pre-approved, within the rate limit):
  - [{b1}] content fuzzing (ffuf / feroxbuster)
  - [{b2}] parameter brute force (arjun / x8)
  - [{b3}] full nuclei run (excluding `-tags dos,intrusive,fuzz`)
  - [{b4}] full port range scan
  - [{b5}] testing with test accounts (IDOR / authz) on: {accounts}

## Out-of-scope vulnerability types / known issues
{oos}

## Focus areas
{focus}

## Change log
- {today}: workspace created with the HUNT terminal wizard
",
        platform = clean_line(&w.platform),
        url = clean_line(&w.program_url),
        kind = clean_line(&w.kind),
        crit = rw("crit"),
        high = rw("high"),
        med = rw("med"),
        low = rw("low"),
        safe = clean_line(&w.safe_harbor),
        banned = or(clean_line(&w.banned), "none stated"),
        paths = or(clean_line(&w.path_limits), "none"),
        evasion = if w.evasion { "yes" } else { "no" },
        tier = w.max_tier,
        b1 = bx(w.approve_fuzz),
        b2 = bx(w.approve_parambf),
        b3 = bx(w.approve_nuclei_full),
        b4 = bx(w.approve_ports_full),
        b5 = bx(!w.approve_accounts.trim().is_empty()),
        accounts = or(clean_line(&w.approve_accounts), "<features>"),
        oos = or(w.oos_types.trim().to_string(), "-"),
        focus = or(w.focus.trim().to_string(), "<New features, high-reward assets, things the program says it cares about>"),
    )
}

/// program.md for a freeroam session (AGENTS.md §13): the human's lab or CTF, made with HUNT's FREE key.
/// Status active, max tier T2, every standing approval on, evasion yes, no rate cap. One marker line
/// (`| Mode | **freeroam** |`) is what req, program-env, abc.py and programmd.py key off.
pub fn render_freeroam(name: &str) -> String {
    let today = crate::util::today("%Y-%m-%d");
    format!(
        "# {name}

> **Freeroam session (AGENTS.md §13).** Your lab or CTF: no scope check, no approvals, no rate limit.
> Human-owned: agents read it and never edit it. Made with the HUNT terminal's FREE key.

| Field | Value |
|---|---|
| Mode | **freeroam** |
| Platform | freeroam |
| Status | **active** |
| Started | {today} |

## Rules of engagement
Freeroam: a lab, CTF or quick test you set up. Every host is in scope, T2 needs no approval, and there is no HITL
queue. STOP still halts everything, `req` still logs every request and detects blocks, and real people's data, money
and third parties stay off-limits (AGENTS.md §13).

## Testing requirements
- **Rate limit:** 1000 req/s (freeroam: no limit)
- **WAF / anti-bot evasion allowed:** yes

## Agent autonomy for this program
- **Max autonomous tier:** T2
- **Standing approvals** (all pre-approved in freeroam):
  - [x] content fuzzing (ffuf / feroxbuster)
  - [x] parameter brute force (arjun / x8)
  - [x] full nuclei run (excluding `-tags dos,intrusive,fuzz`)
  - [x] full port range scan
  - [x] testing with test accounts (IDOR / authz)

## Change log
- {today}: freeroam session created with the HUNT terminal
"
    )
}

/// in-scope.txt for a freeroam session: the hosts the human typed, then the catch-alls that put every host
/// in scope. scope-check.py matches `*` (any name) and `0.0.0.0/0` + `::/0` (any IP); out-of-scope.txt still wins.
pub fn freeroam_scope_in(name: &str, targets: &[String]) -> String {
    let head = format!(
        "# In-scope for freeroam session {name} (AGENTS.md §13). HUMAN-owned.\n\
         # Your lab/CTF targets are first; the catch-alls below put EVERY host in scope.\n\
         # Add or remove targets in SCOP. To fence a host off, add it to out-of-scope.txt (it still wins).\n"
    );
    let mut body: Vec<String> = targets.iter().map(|e| e.trim().to_string()).filter(|e| !e.is_empty()).collect();
    for c in ["*", "0.0.0.0/0", "::/0"] {
        if !body.iter().any(|e| e == c) {
            body.push(c.to_string());
        }
    }
    format!("{head}\n{}\n", body.join("\n"))
}

pub fn scope_file(kind: &str, name: &str, entries: &[String]) -> String {
    let head = if kind == "in" {
        format!(
            "# In-scope assets for {name}. HUMAN-owned. Copied from the program page.\n\
             # One per line:  example.com | *.example.com | 192.0.2.10 | 198.51.100.0/24\n\
             # '*.example.com' does NOT include example.com itself. List the apex separately.\n"
        )
    } else {
        format!(
            "# Out-of-scope assets for {name}. HUMAN-owned. These ALWAYS win over in-scope.txt.\n\
             # Also list third-party hosts you find (CDNs, SaaS, status pages) unless the program includes them.\n"
        )
    };
    let body: Vec<&str> = entries.iter().map(|e| e.trim()).filter(|e| !e.is_empty()).collect();
    let body = body.join("\n");
    let nl = if body.is_empty() { "" } else { "\n" };
    format!("{head}\n{body}{nl}")
}

/// shlex.quote()
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.bytes().all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c)) {
        return s.into();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// Agents load this with `set -a; . file`, so it is shell code: every value is shell-quoted
/// (a password with a space, ';', '$' or a quote must stay data, never run as a command).
pub fn secrets_env(name: &str, accounts: &[Account]) -> String {
    let q = |v: &str| shell_quote(&v.replace(['\r', '\n'], ""));
    let mut out = vec![format!("# Test accounts for {name}. Never paste these anywhere else.")];
    for a in accounts {
        let lab: String = a.label.to_uppercase().chars().filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).collect();
        let lab = if lab.is_empty() { "A".to_string() } else { lab };
        if !a.user.is_empty() || !a.password.is_empty() {
            out.push(format!("ACCOUNT_{lab}_USER={}", q(&a.user)));
            out.push(format!("ACCOUNT_{lab}_PASS={}", q(&a.password)));
        }
    }
    if out.len() == 1 {
        out.extend(["# ACCOUNT_A_USER=", "# ACCOUNT_A_PASS=", "# ACCOUNT_B_USER=", "# ACCOUNT_B_PASS="].map(String::from));
    }
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_matches_shlex() {
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("abc.DEF-1/2"), "abc.DEF-1/2");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's; $(x)"), "'it'\"'\"'s; $(x)'");
    }

    #[test]
    fn env_file() {
        let a = vec![Account { label: "a!".into(), user: "u".into(), password: "p w\n".into() }];
        assert_eq!(secrets_env("x", &a), "# Test accounts for x. Never paste these anywhere else.\nACCOUNT_A_USER=u\nACCOUNT_A_PASS='p w'\n");
    }

    #[test]
    fn nothing_forced() {
        // an empty in-scope list doesn't stop the wizard: hosts can be added later in SCOP
        let w: Wizard = serde_json::from_value(serde_json::json!({"name": "x", "in_scope": []})).unwrap();
        assert!(errors(&w).is_empty(), "{:?}", errors(&w));
        let w: Wizard = serde_json::from_value(serde_json::json!({"name": "x", "headers": ["nope"]})).unwrap();
        assert_eq!(errors(&w).len(), 1, "a value req can't read is still refused");
    }
}
