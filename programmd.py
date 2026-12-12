#!/usr/bin/env python3
"""program.md, field by field: what SCOP's Program form reads, checks and writes. Shared by the HUNT window,
`hunt --old` and your shell, so there is one implementation.

program.md stays a plain file you can edit by hand. A change made here rewrites only the lines of the fields
that changed, keeps everything else exactly as written, saves the previous version to scope/.history/ and adds
a line to the file's change log. The format written is the one the wizard writes, which req, scope-check,
program-env.py (the pipelines) and abc.py read.

  programmd.py show <target> [--json]       the fields and the checks (what's missing or will misbehave)
  programmd.py set <target> key=value ...   change fields from a shell. `programmd.py keys` lists the keys.
                                            headers: one `headers=Name: value` per header, `headers=` for none
  programmd.py ignore <target> <item> ...   "Ignore for now": no more reminders about it (SCOP's checks, HOME)
  programmd.py unignore <target> <item> ... bring the reminders back. The items: `programmd.py keys`
  programmd.py accounts <target>            replace test accounts A and B (asks; the password isn't shown)

Test accounts go to .secrets/targets/<target>.env, owner-only, in the wizard's format (ACCOUNT_A_USER=...). This never
prints or returns them, only whether each one is set. They're asked for, never taken as arguments: a password on a
command line would land in your shell history.
"Ignore for now" lives in the session's session.json (HUNT's file). It only hides reminders: the guardrails don't
change (an empty in-scope list or a status other than active still stops every run). Ignored checks are still
returned, flagged, so SCOP can show them on request.

HUNT calls `get <dir>` and `write <dir>`, JSON on stdin: {"base": <hash from get>, "values": {key: value},
"accounts": {"A": {"user", "password", "remove"}}, "ignore": {item: true|false}}, every part optional.
"""
import hashlib
import importlib.util
import ipaddress
import json
import os
import re
import shutil
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent            # 80-terminal/
ROOT = HERE.parent                                # the workspace (Tools/)

# key -> (label, kind). Labels are the ones in program.md, so a missing line can be written back in the same words.
FIELDS = {
    "platform": ("Platform", "row"),
    "program_url": ("Program URL", "row"),
    "type": ("Type", "row"),
    "status": ("Status", "row"),
    "safe_harbor": ("Safe harbor", "row"),
    "rewards": ("Rewards", "row"),
    "rules": ("Rules of engagement", "section"),
    "rate_limit": ("Rate limit", "bullet"),
    "headers": ("Required headers", "bullet"),
    "user_agent": ("User-Agent requirement", "bullet"),
    "banned": ("Banned tests / tools", "bullet"),
    "path_limits": ("Path-level scope limits", "bullet"),
    "evasion": ("WAF / anti-bot evasion allowed", "bullet"),
    "max_tier": ("Max autonomous tier", "bullet"),
    "approve_fuzz": ("content fuzzing (ffuf / feroxbuster)", "box"),
    "approve_parambf": ("parameter brute force (arjun / x8)", "box"),
    "approve_nuclei_full": ("full nuclei run (excluding `-tags dos,intrusive,fuzz`)", "box"),
    "approve_ports_full": ("full port range scan", "box"),
    "approve_accounts": ("testing with test accounts (IDOR / authz)", "box"),
    "accounts_on": ("Test-account testing approved on", "box"),
    "oos_types": ("Out-of-scope vulnerability types / known issues", "section"),
    "focus": ("Focus areas", "section"),
}
# what program-env.py matches to tell a ticked box (keep in step with it)
BOX_PREFIX = {"approve_fuzz": "content fuzzing", "approve_parambf": "parameter brute force", "approve_nuclei_full": "full nuclei run",
              "approve_ports_full": "full port range", "approve_accounts": "testing with test accounts"}
BOX_ORDER = ["approve_fuzz", "approve_parambf", "approve_nuclei_full", "approve_ports_full", "approve_accounts"]
TESTING = ["rate_limit", "headers", "user_agent", "banned", "path_limits", "evasion"]
ROW_ORDER = ["platform", "program_url", "type", "status", "safe_harbor", "rewards"]
SECTION_ORDER = ["rules", "oos_types", "focus"]

CHOICES = {"type": ["public", "private", "VDP"], "status": ["active", "paused", "archived"], "safe_harbor": ["yes", "no", "unknown"],
           "max_tier": ["T0", "T1"]}
REWARDS = [("crit", "Crit"), ("high", "High"), ("med", "Med"), ("low", "Low")]
RULES_PH = "<Paste the program rules verbatim, with the date you copied them.>"
FOCUS_PH = "<New features, high-reward assets, things the program says it cares about>"
EVASION_TAIL = '   (yes / no. Only "yes" if the program rules permit it. With "no", `req` uses one Chrome fingerprint and asks you when blocked)'
TIER_TAIL = "    (T0 = passive only · T1 = light active)"
NO_FEATURES = "none named yet"                    # a ticked test-account approval with no feature: approves nothing
ACCOUNTS = {"A": "attacker", "B": "victim"}
# what can be ignored for now: every item of SCOP's Program tab, and the two scope files. A check is about one of them
# (its "field"), so ignoring an item hides its checks.
IGNORABLE = ["platform", "program_url", "status", "type", "safe_harbor", "rewards", "rate_limit", "user_agent", "headers",
             "banned", "path_limits", "evasion", "max_tier", "approvals", "accounts_on", "accounts", "rules", "oos_types", "focus",
             "in", "out"]
OTHER_LABELS = {"in": "in-scope.txt", "out": "out-of-scope.txt", "approvals": "Standing approvals", "accounts": "Test accounts"}
HDR = re.compile(r"^\s*([A-Za-z0-9-]+)\s*:\s*(\S.*?)\s*$")
PH = re.compile(r"<[^>]*>")                       # req.placeholder(): template text such as <req/s>


class Bad(Exception):
    def __init__(self, msg: str, code: int = 400):
        super().__init__(msg)
        self.code = code


def clean_line(s) -> str:                         # same as the wizard (programfile.rs clean_line)
    return str(s or "").replace("`", "'").replace("|", "/").replace("\r", " ").replace("\n", " ").strip()


def load(name: str, rel: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / rel)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def today() -> str:
    return time.strftime("%Y-%m-%d")


# ------------------------------------------------------------------ finding the lines
def row_re(label: str):
    return re.compile(r"^(\|[ \t]*" + re.escape(label) + r"[ \t]*\|)(.*?)(\|[ \t]*)$", re.M)


def bullet_re(label: str):
    return re.compile(r"^([ \t]*-[ \t]*\*\*" + re.escape(label) + r":\*\*)(.*)$", re.M)


def box_re(key: str):
    return re.compile(r"^([ \t]*-[ \t]*\[)([ xX])(\][ \t]*)(" + re.escape(BOX_PREFIX[key]) + r".*)$", re.M)


def section_span(text: str, label: str):
    """(start, end) of a section's body: after its `## label` line, up to the next `## ` heading or the end."""
    m = re.search(r"^##[ \t]+" + re.escape(label) + r"[ \t]*$", text, re.M)
    if not m:
        return None
    start = m.end() + 1 if m.end() < len(text) and text[m.end()] == "\n" else m.end()
    n = re.search(r"^##\s", text[start:], re.M)
    return start, (start + n.start() if n else len(text))


def spans(s: str) -> list:
    return re.findall(r"`([^`]+)`", s)


# ------------------------------------------------------------------ reading
def read(text: str) -> dict:
    """{values, found, raw}: the form's values, which fields have a line in the file, and the raw text of each."""
    v, found, raw = {}, [], {}
    for k in ROW_ORDER:
        m = row_re(FIELDS[k][0]).search(text)
        cell = m.group(2).strip() if m else ""
        if m:
            found.append(k)
        raw[k] = cell
        if k == "status":
            sm = re.match(r"\**\s*([A-Za-z]+)", cell)
            v[k] = sm.group(1).lower() if sm else ""
        elif k == "rewards":
            rw = {}
            for key, lab in REWARDS:
                rm = re.search(re.escape(lab) + r":\s*([^·]*)", cell)
                rw[key] = rm.group(1).strip() if rm else ""
            v[k] = rw
        elif k in ("type", "safe_harbor"):
            v[k] = "" if " / " in cell else cell          # the template's "public / private / VDP" is not a choice
        else:
            v[k] = "" if PH.search(cell) else cell
        if k == "platform" and v[k] == "unknown":
            v[k] = ""
    for k in TESTING + ["max_tier"]:
        m = bullet_re(FIELDS[k][0]).search(text)
        rest = m.group(2) if m else ""
        if m:
            found.append(k)
        raw[k] = rest.strip()
        if k == "rate_limit":
            rm = re.match(r"\s*([0-9]+(?:\.[0-9]+)?)", rest)
            v[k] = rm.group(1) if rm and float(rm.group(1)) > 0 else ""
        elif k == "headers":
            v[k] = [f"{h.group(1)}: {h.group(2)}" for h in (HDR.match(s) for s in spans(rest)) if h and not PH.search(h.group(2))]
        elif k == "user_agent":
            ua = [s for s in spans(rest) if not PH.search(s)]
            v[k] = ua[0] if ua else ""
        elif k == "banned":
            b = rest.strip()
            v[k] = "" if PH.search(b) or b.lower() in ("", "none", "none stated", "-") else b
        elif k == "path_limits":
            pl = re.sub(r"\.?\s*scope-check\.py checks hosts only\.?\s*$", "", rest.strip())
            v[k] = "" if PH.search(pl) or pl.lower() in ("", "none", "-") else pl
        elif k == "evasion":
            em = re.match(r"\s*(yes|no)\b", rest, re.I)
            v[k] = bool(em and em.group(1).lower() == "yes")
        elif k == "max_tier":
            tm = re.match(r"\s*(T[0-3])\b", rest)
            v[k] = tm.group(1) if tm else ""
    for k in BOX_ORDER:
        m = box_re(k).search(text)
        if m:
            found.append(k)
        v[k] = bool(m and m.group(2).lower() == "x")
        raw[k] = m.group(0).strip() if m else ""
        if k == "approve_accounts":
            on = re.search(r"\bon:\s*(.*)$", m.group(4)) if m else None
            feats = on.group(1).strip() if on else ""
            v["accounts_on"] = "" if not feats or PH.search(feats) or feats == NO_FEATURES else feats
            if m:
                found.append("accounts_on")
    v["rules_copied"] = ""
    for k in SECTION_ORDER:
        sp = section_span(text, FIELDS[k][0])
        body = text[sp[0]:sp[1]].strip() if sp else ""
        if sp:
            found.append(k)
        raw[k] = body
        if k == "rules":
            cm = re.match(r"_Copied ([^:]*):_\s*", body)
            if cm:
                v["rules_copied"] = cm.group(1).strip()
                body = body[cm.end():]
        v[k] = "" if re.fullmatch(r"<[^>]*>", body.strip()) or body.strip() in ("-", "") else body.strip()
    m = row_re("Started").search(text)
    v["started"] = m.group(2).strip() if m else ""
    return {"values": v, "found": found, "raw": raw}


# ------------------------------------------------------------------ checking the new values
def normalize(key: str, val):
    """Validate one value from the form or the shell. Returns it cleaned; raises Bad with a sentence."""
    if key not in FIELDS:
        raise Bad(f"unknown field {key!r}: programmd.py keys lists them")
    label = FIELDS[key][0]
    if key in ("evasion",) or key.startswith("approve_"):
        if isinstance(val, bool):
            return val
        s = str(val).strip().lower()
        if s in ("yes", "true", "1", "x", "on"):
            return True
        if s in ("no", "false", "0", "", "off"):
            return False
        raise Bad(f"{label}: use yes or no")
    if key == "headers":
        items = val if isinstance(val, list) else [x for x in str(val or "").split("\n")]
        out = []
        for h in items:
            h = clean_line(h)
            if not h:
                continue
            if not HDR.match(h) or PH.search(h):
                raise Bad(f"Required headers: each one must look like 'Name: value', not {h!r}")
            out.append(h)
        if len(out) > 20:
            raise Bad("Required headers: 20 at most")
        return out
    if key == "rewards":
        if not isinstance(val, dict):
            raise Bad("Rewards: expected crit, high, med and low")
        out = {}
        for k, lab in REWARDS:
            s = clean_line(val.get(k, "")).replace("·", "-")
            if len(s) > 40:
                raise Bad(f"Rewards {lab}: 40 characters at most")
            out[k] = s
        return out
    if key in ("rules", "oos_types", "focus"):
        s = str(val or "").replace("\r\n", "\n").replace("\r", "\n").strip()
        if len(s) > (100_000 if key == "rules" else 20_000):
            raise Bad(f"{label}: too long")
        # a pasted '## heading' would end the section early: keep it, one level down
        return re.sub(r"^##(?=\s)", "###", s, flags=re.M)
    s = clean_line(val)
    if key in CHOICES:
        if s not in CHOICES[key]:
            raise Bad(f"{label}: must be one of {', '.join(CHOICES[key])}"
                      + (" (T2 work goes through approvals)" if key == "max_tier" else ""))
        return s
    if key == "platform" and s and not re.fullmatch(r"[A-Za-z0-9._-]{1,40}", s):
        raise Bad("Platform: letters, digits and . _ - only (like hackerone)")
    if key == "rate_limit":
        if not s:
            return ""
        try:
            r = float(s)
        except ValueError:
            raise Bad("Rate limit: a number of requests per second, like 5 or 0.5") from None
        if not 0 < r <= 1000:
            raise Bad("Rate limit: between 0 and 1000 requests per second")
        return f"{r:g}"
    if PH.search(s):
        raise Bad(f"{label}: remove the <…> template text")
    if len(s) > 500:
        raise Bad(f"{label}: 500 characters at most")
    return s


# ------------------------------------------------------------------ writing
def insert_after_last(text: str, pattern: str, line: str, fallback_section: str | None = None) -> str:
    ms = list(re.finditer(pattern.replace("\\s*$", "[ \\t]*$"), text, re.M))
    if ms:
        end = ms[-1].end()
        return text[:end] + "\n" + line + text[end:]
    if fallback_section:
        sp = section_span(text, fallback_section)
        if sp:
            body = text[sp[0]:sp[1]].rstrip("\n")
            return text[:sp[0]] + (body + "\n" if body else "") + line + "\n\n" + text[sp[1]:]
        return add_section(text, fallback_section, line)
    return text.rstrip("\n") + "\n" + line + "\n"


def add_row(text: str, key: str, line: str) -> str:
    """A table row that isn't in the file: after the row of the field before it, or at the end of the first table."""
    lines = text.split("\n")
    first = next((i for i, l in enumerate(lines) if l.lstrip().startswith("|")), None)
    if first is None:
        return insert_after_last(text, r"^#[ \t].*$", "\n| Field | Value |\n|---|---|\n" + line)
    last = first
    while last + 1 < len(lines) and lines[last + 1].lstrip().startswith("|"):
        last += 1
    at = last
    for prev in reversed(ROW_ORDER[:ROW_ORDER.index(key)]):
        rx = row_re(FIELDS[prev][0])
        hit = next((i for i in range(first, last + 1) if rx.match(lines[i])), None)
        if hit is not None:
            at = hit
            break
    lines.insert(at + 1, line)
    return "\n".join(lines)


def add_section(text: str, label: str, body: str) -> str:
    """A section that isn't in the file: before the change log, or at the end."""
    block = f"## {label}\n{body}\n\n"
    m = re.search(r"^##[ \t]+Change log[ \t]*$", text, re.M)
    if m:
        return text[:m.start()] + block + text[m.start():]
    return text.rstrip("\n") + "\n\n" + block.rstrip("\n") + "\n"


def set_section(text: str, label: str, body: str) -> str:
    sp = section_span(text, label)
    if not sp:
        return add_section(text, label, body)
    rest = text[sp[1]:].lstrip("\n")
    return text[:sp[0]] + body + ("\n\n" + rest if rest else "\n")


def bullet_value(key: str, v, rest: str) -> str:
    if key == "rate_limit":
        return f" {v} req/s" if v else " not stated. If empty, agents use 5 req/s."
    if key == "headers":
        return " " + (" ".join(f"`{h}`" for h in v) if v else "none")
    if key == "user_agent":
        return f" `{v}`" if v else " none"
    if key == "banned":
        return f" {v or 'none stated'}"
    if key == "path_limits":
        return f" {v or 'none'}. scope-check.py checks hosts only"
    if key == "evasion":
        word = "yes" if v else "no"
        return re.sub(r"^\s*(yes|no)\b", " " + word, rest, flags=re.I) if re.match(r"\s*(yes|no)\b", rest, re.I) else " " + word + EVASION_TAIL
    if key == "max_tier":
        return re.sub(r"^\s*T[0-3]\b", " " + v, rest) if re.match(r"\s*T[0-3]\b", rest) else " " + v + TIER_TAIL
    raise KeyError(key)


def row_value(key: str, v) -> str:
    if key == "status":
        return f"**{v}** (active / paused / archived)"
    if key == "rewards":
        return " · ".join(f"{lab}: {v.get(k, '')}".rstrip() for k, lab in REWARDS)
    if key == "platform":
        return v or "unknown"
    return v


def patch(text: str, changes: dict, cur: dict) -> str:
    """Apply already-normalized changes to program.md's text."""
    for k, v in changes.items():
        label, kind = FIELDS[k]
        if kind == "row":
            val = row_value(k, v)
            rx = row_re(label)
            if rx.search(text):
                text = rx.sub(lambda m: f"{m.group(1)} {val} {m.group(3)}", text, count=1)
            else:
                text = add_row(text, k, f"| {label} | {val} |")
        elif kind == "bullet":
            rx = bullet_re(label)
            m = rx.search(text)
            if m:
                text = text[:m.start(2)] + bullet_value(k, v, m.group(2)) + text[m.end(2):]
            else:
                sec = "Agent autonomy for this program" if k == "max_tier" else "Testing requirements"
                line = f"- **{label}:**{bullet_value(k, v, '')}"
                sp = section_span(text, sec)
                if not sp:
                    text = add_section(text, sec, line)
                else:
                    ms = list(re.finditer(r"^[ \t]*-[ \t]*\*\*.*$", text[sp[0]:sp[1]], re.M))
                    if ms and k != "max_tier":                 # after the section's last bullet
                        at = sp[0] + ms[-1].end()
                        text = text[:at] + "\n" + line + text[at:]
                    else:                                       # the tier goes first, before Standing approvals
                        at = sp[0] + (ms[0].start() if ms else 0)
                        text = text[:at] + line + "\n" + text[at:]
        elif kind == "box":
            if k == "accounts_on" or k == "approve_accounts":
                continue                                    # written together below
            rx = box_re(k)
            if rx.search(text):
                text = rx.sub(lambda m: m.group(1) + ("x" if v else " ") + m.group(3) + m.group(4), text, count=1)
            else:
                text = add_box(text, k, v, "")
        elif kind == "section":
            if k == "rules":
                body = f"_Copied {today()}:_\n\n{v}" if v else RULES_PH
            elif k == "oos_types":
                body = v or "-"
            else:
                body = v or FOCUS_PH
            text = set_section(text, label, body)
    if "approve_accounts" in changes or "accounts_on" in changes:
        on = changes.get("approve_accounts", cur.get("approve_accounts"))
        feats = changes.get("accounts_on", cur.get("accounts_on")) or (NO_FEATURES if on else "<features>")
        rx = box_re("approve_accounts")
        m = rx.search(text)
        line = f"[{'x' if on else ' '}] testing with test accounts (IDOR / authz) on: {feats}"
        if m:
            text = text[:m.start()] + m.group(0)[:len(m.group(0)) - len(m.group(0).lstrip())] + "- " + line + text[m.end():]
        else:
            text = add_box(text, "approve_accounts", on, feats)
    return text


def add_box(text: str, key: str, on: bool, feats: str) -> str:
    label = FIELDS[key][0] + (f" on: {feats or '<features>'}" if key == "approve_accounts" else "")
    line = f"  - [{'x' if on else ' '}] {label}"
    if re.search(r"^\s*-\s*\[[ xX]\]", text, re.M):
        return insert_after_last(text, r"^\s*-\s*\[[ xX]\].*$", line)
    if re.search(r"\*\*Standing approvals\*\*", text):
        return insert_after_last(text, r"^.*\*\*Standing approvals\*\*.*$", line)
    return insert_after_last(text, r"^\s*-\s*\*\*Max autonomous tier:\*\*.*$",
                             "- **Standing approvals** (T2 action types pre-approved, within the rate limit):\n" + line,
                             "Agent autonomy for this program")


def changelog(text: str, labels: list) -> str:
    line = f"- {today()}: changed in HUNT (SCOP): {', '.join(labels)}"
    sp = section_span(text, "Change log")
    if not sp:
        return text.rstrip("\n") + "\n\n## Change log\n" + line + "\n"
    body = text[sp[0]:sp[1]].rstrip("\n")
    return text[:sp[0]] + (body + "\n" if body else "") + line + "\n" + ("\n" + text[sp[1]:] if sp[1] < len(text) else "")


# ------------------------------------------------------------------ checks: everything SCOP can fix
def scope_lines(path: Path):
    """(typed, bad): the non-comment lines of a scope file, and those scope-check can't read (they match nothing)."""
    sc = load("scope_check_mod", "30-automation/scripts/scope-check.py")
    typed, bad = [], []
    if path.exists():
        for raw in path.read_text(encoding="utf-8", errors="replace").splitlines():
            line = raw.split("#", 1)[0].strip()
            if not line:
                continue
            typed.append(line)
            try:
                ipaddress.ip_network(line, strict=False)
                continue
            except ValueError:
                pass
            if not sc.host_of(line):
                bad.append(line)
    return typed, bad


def checks(tdir: Path, text: str, r: dict) -> list:
    v, found, raw = r["values"], set(r["found"]), r["raw"]
    out = []

    def add(level, field, msg, cid):
        out.append({"id": cid, "level": level, "field": field, "text": msg})

    if re.search(r"^\|\s*Mode\s*\|\s*\**\s*freeroam\b", text or "", re.M | re.I):
        # freeroam (AGENTS.md section 13): every host in scope, no approvals, no rate limit — no program paperwork to nag about
        add("info", "status", "Freeroam session: every host in scope, no approvals, no rate limit. STOP, request logging "
            "and the out-of-scope fence still apply (AGENTS.md \u00a713).", "freeroam")
        typed, _ = scope_lines(tdir / "scope" / "in-scope.txt")
        if not [x for x in typed if x not in ("*", "0.0.0.0/0", "::/0")]:
            # the catch-alls let anything through, but the pipelines start from what you name: they'd scan nothing
            add("yellow", "in", "No lab targets yet: the pipelines (ports, recon-active…) start from the hosts you list, so "
                "they have nothing to scan. Add your box's IPs, hosts, host:port or URLs above the catch-alls.", "lab-empty")
        _, obad = scope_lines(tdir / "scope" / "out-of-scope.txt")
        if obad:                                       # a broken fence line is still worth flagging
            add("red", "out", f"{len(obad)} line(s) in out-of-scope.txt aren't a host, *.wildcard, IP or CIDR: {', '.join(obad[:5])}", "out-bad")
        return out

    typed, bad = scope_lines(tdir / "scope" / "in-scope.txt")
    if not typed:
        add("red", "in", "scope/in-scope.txt lists no host. scope-check refuses everything until it does, so no pipeline or agent can run.", "scope-empty")
    if bad:
        add("red", "in", f"{len(bad)} line(s) in in-scope.txt aren't a host, *.wildcard, IP or CIDR, so they match nothing: {', '.join(bad[:5])}", "scope-bad")
    _, obad = scope_lines(tdir / "scope" / "out-of-scope.txt")
    if obad:
        add("red", "out", f"{len(obad)} line(s) in out-of-scope.txt aren't a host, *.wildcard, IP or CIDR, so they exclude nothing: {', '.join(obad[:5])}", "out-bad")
    if not text:
        add("red", "status", "program.md is missing or empty. Fill in the form and save to write it.", "no-program")
    elif v["status"] != "active":
        why = f"Status is '{v['status']}'" if v["status"] else "program.md has no Status row (| Status | **active** |)"
        add("red", "status", f"{why}, so pipelines and agents refuse to run. Set it to active to work on this program.", "status")
    if text and not v["program_url"]:
        add("yellow", "program_url", "Program URL is empty: add the link to the program's page.", "program-url")
    elif v["program_url"] and not re.fullmatch(r"https?://\S+", v["program_url"]):
        add("info", "program_url", "Program URL doesn't look like a link (https://…), so nobody can open it from here.", "program-url-format")
    if text and not v["rules"]:
        add("yellow", "rules", "Rules of engagement are empty (still the template text). Agents read them before every active step: paste the program's rules.", "rules")
    if v["approve_accounts"] and not v["accounts_on"]:
        add("yellow", "accounts_on", "Test-account testing is ticked but names no feature yet, so no agent can use it until you name some.", "accounts-on")
    acc = accounts_state(tdir)
    if not acc["accounts_mode_ok"]:
        add("red", "accounts", f"{acc['accounts_file']} can be read by other users of this machine: save the accounts here to make it owner-only, or chmod 600 it.", "accounts-mode")
    if v["approve_accounts"] and not any(a["user"] for a in acc["accounts"].values()):
        add("yellow", "accounts", f"Test-account testing is approved, but {acc['accounts_file']} has no account yet: add them under Test accounts.", "accounts-none")
    for k in ("headers", "user_agent"):
        rest = raw.get(k, "")
        if rest and not spans(rest) and rest.lower() not in ("none", "-") and not PH.search(rest):
            add("red", k, f"The {FIELDS[k][0]} line has text but nothing in `backticks`, so req and the pipelines send nothing. Re-enter it here.", f"{k}-format")
    if "headers" in found and PH.search(raw.get("headers", "")):
        add("info", "headers", "Required headers still has the template example, so none are sent.", "headers-template")
    for k in ("banned", "path_limits"):
        if PH.search(raw.get(k, "")):
            add("info", k, f"{FIELDS[k][0]} still has the template example.", f"{k}-template")
    if text and not v["rate_limit"]:
        add("info", "rate_limit", "No rate limit stated: agents and pipelines use 5 req/s.", "rate")
    if text and not v["platform"]:
        add("info", "platform", "Platform is unknown.", "platform")
    if text and not v["type"]:
        add("info", "type", "Type isn't set (public, private or VDP).", "type")
    if text and not v["safe_harbor"]:
        add("info", "safe_harbor", "Safe harbor isn't set.", "safe-harbor")
    if v["max_tier"] == "T0":
        add("info", "max_tier", "Max tier is T0 (passive only): the T1 pipelines, like active recon and safe scans, refuse to run.", "tier-t0")
    elif text and not v["max_tier"]:
        add("yellow", "max_tier", "No Max autonomous tier line: agents assume T1.", "tier-missing")
    # round trip: what req (and through it the pipelines) really reads
    if text:
        try:
            cfg = load("req_mod", "10-tools/09-utils/req/req.py").parse_program(tdir)
        except Exception as e:                         # noqa: BLE001  (req missing or broken: say so, don't fail SCOP)
            add("red", None, f"req couldn't read program.md: {e}", "req-error")
            cfg = None
        if cfg:
            want = {h.split(":", 1)[0].strip(): h.split(":", 1)[1].strip() for h in v["headers"]}
            if cfg["headers"] != want:
                add("red", "headers", f"req reads the headers as {cfg['headers'] or 'none'}, not {want or 'none'}: re-enter them here.", "rt-headers")
            if v["rate_limit"] and abs(cfg["rate"] - float(v["rate_limit"])) > 1e-9:
                add("red", "rate_limit", f"req reads the rate limit as {cfg['rate']:g} req/s, not {v['rate_limit']}: an earlier line in program.md says otherwise.", "rt-rate")
            if v["status"] and cfg["status"] != v["status"]:
                add("red", "status", f"req reads the status as '{cfg['status']}', not '{v['status']}': an earlier line in program.md says otherwise.", "rt-status")
            if v["max_tier"] and cfg["max_tier"] != v["max_tier"]:
                add("red", "max_tier", f"req reads the max tier as {cfg['max_tier']}, not {v['max_tier']}.", "rt-tier")
            if (cfg["user_agent"] or "") != v["user_agent"]:
                add("red", "user_agent", f"req reads the User-Agent as {cfg['user_agent'] or 'none'}, not {v['user_agent'] or 'none'}.", "rt-ua")
            if cfg["evasion"] != v["evasion"]:
                add("red", "evasion", f"req reads evasion as {'yes' if cfg['evasion'] else 'no'}, not {'yes' if v['evasion'] else 'no'}.", "rt-evasion")
    order = {"red": 0, "yellow": 1, "info": 2}
    return sorted(out, key=lambda c: order[c["level"]])


# ------------------------------------------------------------------ test accounts (.secrets, never shown)
ACC_LINE = re.compile(r"^(#\s*)?ACCOUNT_([A-Z0-9]+)_(USER|PASS)=(.*)$")


def secrets_file(tdir: Path) -> Path:
    return ROOT / ".secrets" / "targets" / f"{tdir.name}.env"


def accounts_state(tdir: Path) -> dict:
    """Which accounts are set: {"A": {"user": bool, "pass": bool}, ...}, plus whether the file is owner-only.
    Values never leave this function."""
    f = secrets_file(tdir)
    st = {k: {"user": False, "pass": False} for k in ACCOUNTS}
    mode_ok = True
    if f.exists():
        mode_ok = (f.stat().st_mode & 0o077) == 0
        for line in f.read_text(encoding="utf-8", errors="replace").splitlines():
            m = ACC_LINE.match(line.strip())
            if m and not m.group(1) and m.group(4).strip() not in ("", "''", '""'):
                st.setdefault(m.group(2), {"user": False, "pass": False})[m.group(3).lower()] = True
    return {"accounts": st, "accounts_file": f".secrets/targets/{tdir.name}.env", "accounts_file_exists": f.exists(),
            "accounts_mode_ok": mode_ok}


def account_plan(acc) -> dict:
    """Validate {"A": {"user", "password", "remove"}, ...}. Empty fields keep what's stored."""
    if not acc:
        return {}
    if not isinstance(acc, dict):
        raise Bad("accounts: expected {\"A\": {\"user\": …, \"password\": …}}")
    plan = {}
    for lab, a in acc.items():
        if lab not in ACCOUNTS or not isinstance(a, dict):
            raise Bad(f"accounts: only A and B, not {lab!r}")
        user = str(a.get("user") or "").replace("\r", "").replace("\n", "")
        pw = str(a.get("password") or "").replace("\r", "").replace("\n", "")
        if len(user) > 500 or len(pw) > 500:
            raise Bad(f"Test account {lab}: 500 characters at most")
        if a.get("remove"):
            plan[lab] = {"remove": True}
        elif user or pw:
            plan[lab] = {"USER": user, "PASS": pw}
    return plan


def write_accounts(tdir: Path, plan: dict) -> list:
    """Change only the ACCOUNT_<A|B>_* lines; the rest of the file stays. Owner-only, written atomically."""
    import shlex
    f = secrets_file(tdir)
    if not f.parent.is_dir():
        f.parent.mkdir(parents=True, exist_ok=True)
        os.chmod(f.parent, 0o700)
    lines = f.read_text(encoding="utf-8", errors="replace").splitlines() if f.exists() else \
        [f"# Test accounts for {tdir.name}. Never paste these anywhere else."]
    done = []
    for lab, what in plan.items():
        keys = ["USER", "PASS"] if what.get("remove") else [k for k in ("USER", "PASS") if what.get(k)]
        for k in keys:
            new = f"# ACCOUNT_{lab}_{k}=" if what.get("remove") else f"ACCOUNT_{lab}_{k}={shlex.quote(what[k])}"
            at = [i for i, l in enumerate(lines) if (m := ACC_LINE.match(l.strip())) and m.group(2) == lab and m.group(3) == k]
            if at:
                lines[at[0]] = new
                for i in reversed(at[1:]):            # an older duplicate would win when the file is sourced
                    del lines[i]
            else:
                lines.append(new)
        name = f"Test account {lab} ({ACCOUNTS[lab]})"
        done.append(f"{name}: removed" if what.get("remove") else
                    f"{name}: {' and '.join({'USER': 'user', 'PASS': 'password'}[k] for k in keys)} replaced")
    tmp = f.with_name(f".{f.name}.part")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as h:
        h.write("\n".join(lines) + "\n")
    os.replace(tmp, f)
    os.chmod(f, 0o600)
    return done


def ignored(tdir: Path) -> dict:
    """SCOP's "Ignore for now" choices: {item: since (unix time)}, from session.json (HUNT writes it)."""
    try:
        m = json.loads((tdir / "session.json").read_text(encoding="utf-8"))
        ig = m.get("ignored") if isinstance(m, dict) else None
        return {k: v for k, v in ig.items() if k in IGNORABLE} if isinstance(ig, dict) else {}
    except (OSError, ValueError):
        return {}


def ignore_label(k: str) -> str:
    return OTHER_LABELS.get(k) or FIELDS[k][0]


def check_ignore(want) -> dict:
    if not want:
        return {}
    if not isinstance(want, dict):
        raise Bad("ignore: send {item: true|false}")
    bad = [k for k in want if k not in IGNORABLE]
    if bad:
        raise Bad(f"can't ignore {', '.join(map(repr, bad))}: the items are {', '.join(IGNORABLE)}")
    return {k: bool(v) for k, v in want.items()}


def set_ignored(tdir: Path, want: dict) -> list:
    """Tick (True) or untick (False) "Ignore for now" items in session.json. Returns the change-feed texts."""
    p = tdir / "session.json"
    m = None
    if p.exists():
        try:
            m = json.loads(p.read_text(encoding="utf-8"))
        except ValueError:
            raise Bad("session.json isn't valid JSON, so nothing was ignored: fix that file first.", 500) from None
    if not isinstance(m, dict):
        m = {"created": None, "sittings": [], "events": []}
    ig = m.get("ignored") if isinstance(m.get("ignored"), dict) else {}
    on = [k for k, v in want.items() if v and k not in ig]
    off = [k for k, v in want.items() if not v and k in ig]
    if not on and not off:
        return []
    for k in on:
        ig[k] = time.time()
    for k in off:
        del ig[k]
    m["ignored"] = ig
    tmp = p.with_name(".session.json.part")
    tmp.write_text(json.dumps(m, indent=2), encoding="utf-8")
    os.replace(tmp, p)
    return ([f"ignored for now in SCOP: {', '.join(map(ignore_label, on))}"] if on else []) + \
           ([f"stopped ignoring in SCOP: {', '.join(map(ignore_label, off))}"] if off else [])


def flag(tdir: Path, cs: list) -> list:
    ig = ignored(tdir)
    for c in cs:
        c["ignored"] = c["field"] in ig
    return cs


# ------------------------------------------------------------------ the two calls HUNT makes
def file_text(tdir: Path) -> str:
    p = tdir / "program.md"
    return p.read_text(encoding="utf-8", errors="replace") if p.exists() else ""


def digest(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:16]


def get(tdir: Path) -> dict:
    text = file_text(tdir)
    r = read(text)
    labels = {k: FIELDS[k][0] for k in FIELDS}
    return {"values": r["values"], "found": r["found"], "hash": digest(text), "exists": bool(text),
            "labels": labels, "choices": CHOICES, "checks": flag(tdir, checks(tdir, text, r)), "ignored": ignored(tdir),
            "ignorable": IGNORABLE, "ignore_labels": {k: ignore_label(k) for k in IGNORABLE}, **accounts_state(tdir)}


def write(tdir: Path, payload: dict) -> dict:
    """Change the given fields, test accounts and "Ignore for now" items. Everything is checked before anything is
    written. Returns {ok, changed: [labels], accounts_done: [what was done to the accounts], events: [texts for the
    change feed], hash, checks, ...} or raises Bad."""
    if not isinstance(payload, dict) or not isinstance(payload.get("values") or {}, dict):
        raise Bad("send {\"base\": <hash>, \"values\": {field: value}}")
    vals = payload.get("values") or {}
    text = file_text(tdir)
    base = payload.get("base")
    if base is not None and vals and base != digest(text):
        raise Bad("program.md changed on disk since SCOP read it (an editor, the program.md tab or a shell). "
                  "Your edits are still in the form: check the file, then save again.", 409)
    acc_plan = account_plan(payload.get("accounts"))
    want_ig = check_ignore(payload.get("ignore"))
    cur = read(text)["values"]
    changes = {}
    for k, val in vals.items():
        if k in cur and val == cur[k]:                # untouched in the form (and maybe template text): leave it
            continue
        nv = normalize(k, val)
        if nv != cur.get(k):
            changes[k] = nv
    labels, events = [], []
    if changes:
        text = save_program(tdir, text, changes, cur)
        labels = [("Standing approval: " + BOX_PREFIX[k]) if k in BOX_PREFIX else FIELDS[k][0] for k in changes]
        events.append(f"changed {', '.join(labels)} in program.md (SCOP)")
    acc_done = []
    if acc_plan:
        try:
            acc_done = write_accounts(tdir, acc_plan)
        except OSError as e:
            raise Bad(("program.md was saved, but " if changes else "") + f"the test accounts couldn't be written: {e.strerror or e}", 500) from None
        events += [f"{x} (SCOP)" for x in acc_done]
    if want_ig:
        events += set_ignored(tdir, want_ig)
    return {"ok": True, "changed": labels, "accounts_done": acc_done, "events": events, "hash": digest(text),
            "checks": flag(tdir, checks(tdir, text, read(text))), "ignored": ignored(tdir), **accounts_state(tdir)}


def save_program(tdir: Path, text: str, changes: dict, cur: dict) -> str:
    """Patch, add the change-log line, keep the old file in scope/.history/, write atomically, read it back."""
    if not text:
        text = f"# {tdir.name}\n\n> **Human-owned file.** Agents read it and never edit it.\n\n| Field | Value |\n|---|---|\n"
    new = patch(text, changes, cur)
    new = changelog(new, [("Standing approval: " + BOX_PREFIX[k]) if k in BOX_PREFIX else FIELDS[k][0] for k in changes])
    p = tdir / "program.md"
    hist = tdir / "scope" / ".history"
    hist.mkdir(parents=True, exist_ok=True)
    dst = None
    if p.exists():
        dst = hist / f"program.md.{time.strftime('%Y%m%d-%H%M%S')}"
        n = 1
        while dst.exists():                           # two saves in the same second keep both versions
            dst, n = hist / f"program.md.{time.strftime('%Y%m%d-%H%M%S')}.{n}", n + 1
        shutil.copy2(p, dst)
    tmp = p.with_name(".program.md.part")
    tmp.write_text(new, encoding="utf-8")
    os.replace(tmp, p)
    after = read(new)
    lost = [FIELDS[k][0] for k, nv in changes.items() if after["values"].get(k) != nv]
    if lost:                                          # never expected: the file is back as it was, say what failed
        if dst:
            shutil.copy2(dst, p)
        else:
            p.unlink()
        raise Bad(f"program.md didn't read back the same for: {', '.join(lost)}. Nothing was changed.", 500)
    return new


# ------------------------------------------------------------------ shell
def tdir_of(arg: str) -> Path:
    p = Path(arg)
    if "/" in arg and p.is_dir():
        return p
    if not re.fullmatch(r"[a-z0-9][a-z0-9._-]{0,62}", arg) or arg == "_template":
        raise SystemExit(f"bad target name: {arg!r}")
    d = ROOT / "50-targets" / arg
    if not d.is_dir():
        raise SystemExit(f"no such target: {d}")
    return d


def main(argv: list) -> int:
    cmd = argv[1] if len(argv) > 1 else ""
    try:
        if cmd == "get" and len(argv) == 3:
            print(json.dumps(get(Path(argv[2]))))
            return 0
        if cmd == "write" and len(argv) == 3:
            try:
                payload = json.loads(sys.stdin.read() or "{}")
            except ValueError:
                raise Bad("stdin isn't JSON") from None
            print(json.dumps(write(Path(argv[2]), payload)))
            return 0
        if cmd == "keys":
            for k, (label, _) in FIELDS.items():
                ch = CHOICES.get(k)
                print(f"{k:20} {label}" + (f"  ({' / '.join(ch)})" if ch else ""))
            print("rewards.crit / rewards.high / rewards.med / rewards.low   Rewards")
            print("\nItems for ignore / unignore: " + ", ".join(IGNORABLE))
            return 0
        if cmd in ("ignore", "unignore") and len(argv) >= 4:
            t = tdir_of(argv[2])
            r = write(t, {"ignore": {k: cmd == "ignore" for k in argv[3:]}})
            print("\n".join(r["events"]) or "nothing changed")
            if cmd == "ignore":
                print("Only the reminders stop. The guardrails don't change.")
            return 0
        if cmd == "accounts" and len(argv) == 3:
            import getpass
            t = tdir_of(argv[2])
            if not sys.stdin.isatty():
                raise Bad("accounts asks for them on a terminal: run it in a terminal (values are never taken from arguments)")
            st = accounts_state(t)["accounts"]
            plan = {}
            for lab, role in ACCOUNTS.items():
                have = st.get(lab, {})
                print(f"Account {lab} ({role}): user {'set' if have.get('user') else 'not set'}, password {'set' if have.get('pass') else 'not set'}")
                user = input("  new user (empty keeps it, '-' removes the account): ").strip()
                if user == "-":
                    plan[lab] = {"remove": True}
                    continue
                pw = getpass.getpass("  new password (not shown; empty keeps it): ")
                if user or pw:
                    plan[lab] = {"user": user, "password": pw}
            r = write(t, {"accounts": plan})
            print("\n".join(r["accounts_done"]) or "nothing changed")
            return 0
        if cmd == "show" and len(argv) >= 3:
            g = get(tdir_of(argv[2]))
            if "--json" in argv:
                print(json.dumps(g, indent=1))
                return 0
            for k, val in g["values"].items():
                if k in FIELDS and FIELDS[k][1] != "section":
                    print(f"{k:20} {val}")
            for k in SECTION_ORDER:
                n = len(g["values"][k].splitlines())
                print(f"{k:20} {n} line(s)" if n else f"{k:20} (empty)")
            if g["ignored"]:
                print("ignored for now      " + ", ".join(ignore_label(k) for k in g["ignored"]))
            for lab, st in g["accounts"].items():
                print(f"account {lab:12} user {'set' if st['user'] else 'not set'}, password {'set' if st['pass'] else 'not set'}"
                      f"  ({g['accounts_file']}, values never shown)")
            print()
            for c in g["checks"]:
                print(f"[{c['level']}]{' (ignored for now)' if c['ignored'] else ''} {c['text']}" + (f"  → {c['field']}" if c["field"] else ""))
            if not [c for c in g["checks"] if not c["ignored"]]:
                print("No problems found." if not g["checks"] else "Nothing else: the rest is ignored for now (SCOP).")
            return 0
        if cmd == "set" and len(argv) >= 4:
            t = tdir_of(argv[2])
            cur = read(file_text(t))["values"]
            vals: dict = {}
            for a in argv[3:]:
                if "=" not in a:
                    raise Bad(f"expected key=value, got {a!r}")
                k, val = a.split("=", 1)
                if k.startswith("rewards."):
                    vals.setdefault("rewards", dict(cur["rewards"]))[k.split(".", 1)[1]] = val
                elif k == "headers":
                    vals.setdefault("headers", [])
                    if val.strip():
                        vals["headers"].append(val)
                else:
                    vals[k] = val
            r = write(t, {"values": vals})
            print(f"changed: {', '.join(r['changed'])}. The old version is in scope/.history/." if r["changed"] else "nothing changed")
            for c in r["checks"]:
                print(f"[{c['level']}] {c['text']}")
            return 0
    except Bad as e:
        if cmd in ("get", "write"):
            print(json.dumps({"ok": False, "code": e.code, "error": str(e)}))
            return 0
        print(f"programmd.py: {e}", file=sys.stderr)
        return 2
    print(__doc__.strip(), file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
