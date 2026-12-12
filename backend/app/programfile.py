"""Render program.md from the wizard answers, in exactly the format req.parse_program / abc.py / program-env read."""
from __future__ import annotations

import re
import shlex
from datetime import date

from pydantic import BaseModel, Field


class Account(BaseModel):
    label: str = "A"
    user: str = ""
    password: str = ""


class Wizard(BaseModel):
    name: str
    platform: str = "unknown"
    program_url: str = ""
    type: str = "public"                 # public / private / VDP
    rewards: dict[str, str] = Field(default_factory=dict)   # crit, high, med, low
    safe_harbor: str = "yes"
    rules: str = ""
    in_scope: list[str] = Field(default_factory=list)
    out_scope: list[str] = Field(default_factory=list)
    rate_limit: float | None = None
    headers: list[str] = Field(default_factory=list)       # "Name: value"
    user_agent: str = ""
    banned: str = ""
    path_limits: str = ""
    evasion: bool = False
    max_tier: str = "T1"
    approve_fuzz: bool = False
    approve_parambf: bool = False
    approve_nuclei_full: bool = False
    approve_ports_full: bool = False
    approve_accounts: str = ""           # features, empty = not ticked
    accounts: list[Account] = Field(default_factory=list)
    oos_types: str = ""
    focus: str = ""


HDR_RE = re.compile(r"^\s*([A-Za-z0-9-]+)\s*:\s*(\S.*?)\s*$")


def clean_line(s: str) -> str:
    return s.replace("`", "'").replace("|", "/").replace("\n", " ").strip()


def errors(w: Wizard) -> list[str]:
    e = []
    if w.max_tier not in ("T0", "T1"):
        e.append("max tier must be T0 or T1 (T2 work goes through approvals)")
    if w.rate_limit is not None and not (0 < w.rate_limit <= 1000):
        e.append("rate limit must be between 0 and 1000 req/s")
    for h in w.headers:
        if h.strip() and not HDR_RE.match(h):
            e.append(f"header must look like 'Name: value': {h!r}")
    if not re.fullmatch(r"[A-Za-z0-9._-]+", w.platform or "unknown"):
        e.append("platform must be [A-Za-z0-9._-]")
    # an empty in-scope list is allowed (add hosts later in SCOP): scope-check refuses everything until then
    return e


def render(w: Wizard) -> str:
    today = date.today().isoformat()
    r = {k: clean_line(w.rewards.get(k, "")) for k in ("crit", "high", "med", "low")}
    hdrs = " ".join(f"`{clean_line(h)}`" for h in w.headers if h.strip()) or "none"
    ua = f"`{clean_line(w.user_agent)}`" if w.user_agent.strip() else "none"
    rate = (f"{w.rate_limit:g} req/s" if w.rate_limit else "not stated. If empty, agents use 5 req/s.")
    box = lambda on: "x" if on else " "
    rules = w.rules.strip() or "<Paste the program rules verbatim, with the date you copied them.>"
    return f"""# {w.name}

> **Human-owned file.** Agents read it and never edit it. Created with the HUNT terminal wizard.

| Field | Value |
|---|---|
| Platform | {clean_line(w.platform)} |
| Program URL | {clean_line(w.program_url)} |
| Type | {clean_line(w.type)} |
| Status | **active** (active / paused / archived) |
| Started | {today} |
| Rewards | Crit: {r['crit']} · High: {r['high']} · Med: {r['med']} · Low: {r['low']} |
| Safe harbor | {clean_line(w.safe_harbor)} |

## Rules of engagement
_Copied {today}:_

{rules}

## Testing requirements
- **Rate limit:** {rate}
- **Required headers:** {hdrs}
- **User-Agent requirement:** {ua}
- **Test accounts:** in `.secrets/targets/{w.name}.env` (never paste credentials here)
- **Banned tests / tools:** {clean_line(w.banned) or 'none stated'}
- **Path-level scope limits:** {clean_line(w.path_limits) or 'none'}. scope-check.py checks hosts only
- **WAF / anti-bot evasion allowed:** {'yes' if w.evasion else 'no'}   (yes / no. Only "yes" if the program rules permit it. With "no", `req` uses one Chrome fingerprint and asks you when blocked)

## Agent autonomy for this program
- **Max autonomous tier:** {w.max_tier}    (T0 = passive only · T1 = light active)
- **Standing approvals** (T2 action types pre-approved, within the rate limit):
  - [{box(w.approve_fuzz)}] content fuzzing (ffuf / feroxbuster)
  - [{box(w.approve_parambf)}] parameter brute force (arjun / x8)
  - [{box(w.approve_nuclei_full)}] full nuclei run (excluding `-tags dos,intrusive,fuzz`)
  - [{box(w.approve_ports_full)}] full port range scan
  - [{box(bool(w.approve_accounts.strip()))}] testing with test accounts (IDOR / authz) on: {clean_line(w.approve_accounts) or '<features>'}

## Out-of-scope vulnerability types / known issues
{w.oos_types.strip() or '-'}

## Focus areas
{w.focus.strip() or '<New features, high-reward assets, things the program says it cares about>'}

## Change log
- {today}: workspace created with the HUNT terminal wizard
"""


def render_freeroam(name: str) -> str:
    """program.md for a freeroam session (AGENTS.md §13): the human's lab or CTF, made with HUNT's FREE key.
    Status active, max tier T2, every standing approval on, evasion yes, no rate cap. The marker line
    `| Mode | **freeroam** |` is what req, program-env, abc.py and programmd.py key off."""
    today = date.today().isoformat()
    return f"""# {name}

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
"""


def freeroam_scope_in(name: str, targets: list[str]) -> str:
    """in-scope.txt for a freeroam session: the hosts the human typed, then the catch-alls that put every host
    in scope. scope-check matches `*` (any name) and 0.0.0.0/0 + ::/0 (any IP); out-of-scope.txt still wins."""
    head = (f"# In-scope for freeroam session {name} (AGENTS.md §13). HUMAN-owned.\n"
            "# Your lab/CTF targets are first; the catch-alls below put EVERY host in scope.\n"
            "# Add or remove targets in SCOP. To fence a host off, add it to out-of-scope.txt (it still wins).\n")
    body = [e.strip() for e in targets if e.strip()]
    for c in ("*", "0.0.0.0/0", "::/0"):
        if c not in body:
            body.append(c)
    return head + "\n" + "\n".join(body) + "\n"


def scope_file(kind: str, name: str, entries: list[str]) -> str:
    head = {
        "in": f"# In-scope assets for {name}. HUMAN-owned. Copied from the program page.\n"
              "# One per line:  example.com | *.example.com | 192.0.2.10 | 198.51.100.0/24\n"
              "# '*.example.com' does NOT include example.com itself. List the apex separately.\n",
        "out": f"# Out-of-scope assets for {name}. HUMAN-owned. These ALWAYS win over in-scope.txt.\n"
               "# Also list third-party hosts you find (CDNs, SaaS, status pages) unless the program includes them.\n",
    }[kind]
    body = "\n".join(e.strip() for e in entries if e.strip())
    return head + "\n" + body + ("\n" if body else "")


def secrets_env(name: str, accounts: list[Account]) -> str:
    """Agents load this with `set -a; . file`, so it is shell code: every value is shell-quoted
    (a password with a space, ';', '$' or a quote must stay data, never run as a command)."""
    q = lambda v: shlex.quote(v.replace("\r", "").replace("\n", ""))
    out = [f"# Test accounts for {name}. Never paste these anywhere else."]
    for a in accounts:
        lab = re.sub(r"[^A-Z0-9]", "", a.label.upper()) or "A"
        if a.user or a.password:
            out += [f"ACCOUNT_{lab}_USER={q(a.user)}", f"ACCOUNT_{lab}_PASS={q(a.password)}"]
    if len(out) == 1:
        out += ["# ACCOUNT_A_USER=", "# ACCOUNT_A_PASS=", "# ACCOUNT_B_USER=", "# ACCOUNT_B_PASS="]
    return "\n".join(out) + "\n"
