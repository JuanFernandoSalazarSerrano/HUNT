"""Hunting sessions: one per program. Lives in ~/Desktop/Hunts/<name>/, symlinked as 50-targets/<name>."""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import threading
import time
from datetime import datetime
from pathlib import Path

from fastapi import HTTPException

from . import programfile as pf
from .paths import (CHAOS, HUNTS, ROOT, SECRETS, TARGETS, abc_mod, json_lines, read_text, req_mod, scope_mod, tail_text,
                    tdir, valid_name)

# session.json is read-modify-written from request threads and from the job loop: serialize it
META_LOCK = threading.RLock()
# 00-hitl file names: <YYYYMMDD-HHMMSS>_<target>_<type>_<slug>.md (target names may contain '_')
HITL_FN_RE = re.compile(r"^(\d{8}-\d{6})_([a-z0-9][a-z0-9._-]*?)_(action|finding|question)_(.+)\.md$")


# ---------- session.json ----------
def meta_path(t: Path) -> Path:
    return t / "session.json"


def load_meta(t: Path) -> dict:
    try:
        return json.loads(meta_path(t).read_text())
    except (OSError, ValueError):
        return {"created": None, "sittings": [], "events": []}


def save_meta(t: Path, m: dict) -> None:
    tmp = meta_path(t).with_suffix(".tmp")
    tmp.write_text(json.dumps(m, indent=2))
    tmp.replace(meta_path(t))


def event(name: str, text: str) -> None:
    """Record a human action done through the terminal (shown in the sitting's journal entry)."""
    try:
        t = tdir(name)
    except HTTPException:
        return
    with META_LOCK:
        m = load_meta(t)
        m.setdefault("events", []).append({"ts": time.time(), "text": text})
        m["events"] = m["events"][-500:]
        save_meta(t, m)


# ---------- listing ----------
def location(name: str) -> dict:
    p = TARGETS / name
    real = p.resolve()
    return {"path": str(real), "symlinked": p.is_symlink(), "in_hunts": HUNTS.resolve() in real.parents}


def list_sessions() -> dict:
    abc = abc_mod()
    pend = abc.files(abc.PENDING)
    out = []
    if TARGETS.is_dir():
        for d in sorted(TARGETS.iterdir()):
            if not d.is_dir() or d.name == "_template" or not valid_name(d.name):
                continue
            info = abc.collect(d, pend)
            m = load_meta(d)
            open_s = next((s for s in reversed(m.get("sittings", [])) if not s.get("end")), None)
            info.update(today_deltas(d))
            info.update(location(d.name), created=m.get("created"),
                        last_opened=(m["sittings"][-1]["start"] if m.get("sittings") else None),
                        sitting_open=bool(open_s), sitting_start=open_s["start"] if open_s else None)
            out.append(info)
    return {"hunts_dir": str(HUNTS), "sessions": out}


def _count(p: Path) -> int:
    try:
        with open(p, "rb") as f:
            return sum(1 for l in f if l.strip())
    except OSError:
        return 0


def today_deltas(d: Path) -> dict:
    day = datetime.now().strftime("%Y%m%d")
    return {"new_subs": _count(d / f"recon/subdomains/new_{day}.txt"),
            "new_live": _count(d / f"recon/http/new-live_{day}.txt"),
            "new_endpoints": _count(d / f"recon/js/new-endpoints_{day}.txt")}


def tape(limit: int = 40) -> list[dict]:
    """Recent events across all sessions, newest first: what the ticker tape shows."""
    from .paths import HITL
    ev: list[dict] = []
    day = datetime.now().strftime("%Y%m%d")
    for d in sorted(TARGETS.iterdir()) if TARGETS.is_dir() else []:
        if not d.is_dir() or d.name == "_template" or not valid_name(d.name):
            continue
        t = d.name
        for rel, what in ((f"recon/subdomains/new_{day}.txt", "subdomains"), (f"recon/http/new-live_{day}.txt", "live hosts"),
                          (f"recon/js/new-endpoints_{day}.txt", "JS endpoints")):
            f = d / rel
            n = _count(f)
            if n:
                ev.append({"ts": f.stat().st_mtime, "t": t, "kind": "new", "text": f"+{n} {what if n > 1 else what.replace('hosts', 'host').rstrip('s')}"})
        for b in json_lines(d / "logs/blocks.jsonl", 200_000)[-8:]:
            host = re.sub(r"^https?://([^/:]+).*", r"\1", str(b.get("url") or ""))
            ts = b.get("ts") or b.get("time")
            try:
                ts = float(ts) if isinstance(ts, (int, float)) else datetime.fromisoformat(str(ts)).timestamp()
            except ValueError:
                ts = (d / "logs/blocks.jsonl").stat().st_mtime
            ev.append({"ts": ts, "t": t, "kind": "block", "text": f"blocked by {b.get('vendor', '?')} on {host}"})
        for j in json_lines(d / "logs/terminal-jobs.jsonl", 200_000)[-8:]:
            ok = j.get("rc") == 0
            cost = (j.get("meta") or {}).get("cost_usd")
            refused = len((j.get("meta") or {}).get("refused") or [])     # an agent run that hit refusals is incomplete
            ts = j.get("ended") or j.get("started") or 0
            ev.append({"ts": ts if isinstance(ts, (int, float)) else 0, "t": t, "kind": "done" if ok and not refused else "fail",
                       "text": f"{j.get('label')} {'finished' if ok else 'failed rc=' + str(j.get('rc'))}"
                               + (f" ${cost:.2f}" if isinstance(cost, (int, float)) and cost else "")
                               + (f" · {refused} refused" if refused else "")})
        for f in (d / "findings/candidates").glob("*.md"):
            if not re.search(r"^- Verdict:\s*(REFUTED|INCONCLUSIVE|SURVIVED)\s*$", read_text(f, 200_000), re.M):
                ev.append({"ts": f.stat().st_mtime, "t": t, "kind": "cand", "text": f"candidate needs a validator: {f.stem}"})
        hf = d / "HELM.md"
        if hf.is_file() and read_text(hf, 200_000).strip():
            ev.append({"ts": hf.stat().st_mtime, "t": t, "kind": "helm", "text": "HELM updated"})
    for f in (HITL / "pending").glob("*.md"):
        m = HITL_FN_RE.match(f.name)
        if m:
            ev.append({"ts": f.stat().st_mtime, "t": m.group(2), "kind": "wait", "text": f"waiting on you: {m.group(3)} {m.group(4)}"})
    hf = HITL / "HELM.md"
    if hf.is_file() and read_text(hf, 200_000).strip():
        ev.append({"ts": hf.stat().st_mtime, "t": "HELM", "kind": "helm", "text": "global steering updated"})
    ev.sort(key=lambda e: e["ts"], reverse=True)
    return ev[:limit]


# ---------- program picker (Chaos list) ----------
_chaos: list | None = None


def programs(q: str) -> list[dict]:
    global _chaos
    if _chaos is None:
        try:
            _chaos = json.loads(CHAOS.read_text()).get("programs", [])
        except (OSError, ValueError):
            _chaos = []
    q = q.strip().lower()
    if not q:
        return []
    hits = [p for p in _chaos if q in p.get("name", "").lower()]
    hits.sort(key=lambda p: (not p["name"].lower().startswith(q), len(p["name"])))
    res = []
    for p in hits[:12]:
        url = p.get("url", "")
        plat = next((k for k in ("hackerone", "bugcrowd", "intigriti", "yeswehack", "hackenproof", "immunefi", "federacy")
                     if k in url), "")
        res.append({"name": p["name"], "url": url, "platform": plat, "bounty": p.get("bounty"),
                    "domains": p.get("domains", [])[:200], "slug": re.sub(r"[^a-z0-9._-]+", "-", p["name"].lower()).strip("-")})
    return res


# ---------- create / adopt ----------
def _move_to_hunts(name: str) -> None:
    src = TARGETS / name
    if src.is_symlink():
        return
    HUNTS.mkdir(parents=True, exist_ok=True)
    dst = HUNTS / name
    if dst.exists():
        raise HTTPException(409, f"{dst} already exists")
    shutil.move(str(src), str(dst))
    os.symlink(dst, src)


def create(w: pf.Wizard) -> dict:
    name = w.name.strip()
    if not valid_name(name):
        raise HTTPException(400, "name must be lowercase [a-z0-9._-], max 63 chars")
    if (TARGETS / name).exists() or (TARGETS / name).is_symlink() or (HUNTS / name).exists():
        raise HTTPException(409, f"a session named {name} already exists")
    errs = pf.errors(w)
    if errs:
        raise HTTPException(422, "; ".join(errs))
    r = subprocess.run([str(ROOT / "30-automation/scripts/new-target.sh"), name, w.platform or "unknown"],
                       capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    if r.returncode != 0:
        raise HTTPException(500, f"new-target.sh failed: {r.stderr.strip() or r.stdout.strip()}")
    _move_to_hunts(name)
    t = TARGETS / name
    (t / "program.md").write_text(pf.render(w))
    (t / "scope/in-scope.txt").write_text(pf.scope_file("in", name, w.in_scope))
    (t / "scope/out-of-scope.txt").write_text(pf.scope_file("out", name, w.out_scope))
    (SECRETS / "targets").mkdir(parents=True, exist_ok=True, mode=0o700)
    sec = SECRETS / "targets" / f"{name}.env"
    fd = os.open(sec, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(pf.secrets_env(name, w.accounts))
    os.chmod(sec, 0o600)
    save_meta(t, {"created": time.time(), "wizard_version": 1, "sittings": [], "events": []})
    _journal_insert(t, f"## {datetime.now():%Y-%m-%d} · terminal\n- Did: session created with the wizard "
                       f"({len([x for x in w.in_scope if x.strip()])} in-scope, {len([x for x in w.out_scope if x.strip()])} out-of-scope entries, max tier {w.max_tier})\n"
                       f"- Next: passive recon (T0) → `recon-passive.sh {name}`\n")
    return {"name": name, "check": verify(name, w), **location(name)}


def create_freeroam(name: str, targets: list[str]) -> dict:
    """Create a freeroam session (AGENTS.md §13): one click, name + optional targets, no wizard.
    Same folder and move as create(), but program.md / scope come from the freeroam renderers."""
    name = name.strip()
    if not valid_name(name):
        raise HTTPException(400, "name must be lowercase [a-z0-9._-], max 63 chars")
    if (TARGETS / name).exists() or (TARGETS / name).is_symlink() or (HUNTS / name).exists():
        raise HTTPException(409, f"a session named {name} already exists")
    r = subprocess.run([str(ROOT / "30-automation/scripts/new-target.sh"), name, "freeroam"],
                       capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    if r.returncode != 0:
        raise HTTPException(500, f"new-target.sh failed: {r.stderr.strip() or r.stdout.strip()}")
    _move_to_hunts(name)
    t = TARGETS / name
    (t / "program.md").write_text(pf.render_freeroam(name))
    (t / "scope/in-scope.txt").write_text(pf.freeroam_scope_in(name, targets))
    (t / "scope/out-of-scope.txt").write_text(pf.scope_file("out", name, []))
    (SECRETS / "targets").mkdir(parents=True, exist_ok=True, mode=0o700)
    sec = SECRETS / "targets" / f"{name}.env"
    fd = os.open(sec, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(pf.secrets_env(name, []))
    os.chmod(sec, 0o600)
    save_meta(t, {"created": time.time(), "wizard_version": 1, "freeroam": True, "sittings": [], "events": []})
    n = len([x for x in targets if x.strip()])
    _journal_insert(t, f"## {datetime.now():%Y-%m-%d} · terminal\n- Did: freeroam session created "
                       f"({n} target{'' if n == 1 else 's'} named; every host in scope, no approvals, AGENTS.md §13)\n"
                       f"- Next: go — e.g. `recon-active.sh {name}`, a hunter, or req/fetcherandcleaner straight at a box\n")
    return {"name": name, "freeroam": True, "check": verify(name, None), **location(name)}


def verify(name: str, w: pf.Wizard | None = None) -> dict:
    """Round-trip: does what req / scope-check read match what the human typed?"""
    t = tdir(name)
    cfg = req_mod().parse_program(t)
    sc = scope_mod()
    ins = sc.load_rules(t / "scope/in-scope.txt")
    outs = sc.load_rules(t / "scope/out-of-scope.txt")
    res = {"status": cfg["status"], "max_tier": cfg["max_tier"], "rate": cfg["rate"], "rate_source": cfg["rate_source"],
           "headers": cfg["headers"], "user_agent": cfg["user_agent"], "evasion": cfg["evasion"],
           "in_rules": len(ins), "out_rules": len(outs), "problems": []}
    if w is not None:
        want_h = {m.group(1): m.group(2) for h in w.headers if (m := pf.HDR_RE.match(pf.clean_line(h)))}
        if cfg["headers"] != want_h:
            res["problems"].append(f"headers parsed as {cfg['headers']}, expected {want_h}")
        if w.rate_limit and abs(cfg["rate"] - w.rate_limit) > 1e-9:
            res["problems"].append(f"rate parsed as {cfg['rate']}")
        if cfg["max_tier"] != w.max_tier or cfg["evasion"] != w.evasion or cfg["status"] != "active":
            res["problems"].append("tier / evasion / status mismatch")
        typed = [x for x in w.in_scope if x.split("#", 1)[0].strip()]
        if len(ins) != len(typed):
            res["problems"].append(f"{len(typed) - len(ins)} in-scope line(s) could not be parsed")
        if not typed:
            res["problems"].append("in-scope.txt lists no host yet: add them in SCOP when you have them (until then scope-check refuses every request)")
    return res


def adopt(name: str) -> dict:
    tdir(name)
    _move_to_hunts(name)
    t = TARGETS / name
    with META_LOCK:
        if not meta_path(t).exists():
            save_meta(t, {"created": t.stat().st_mtime, "sittings": [], "events": []})
    return location(name)


# ---------- sittings ----------
def open_sitting(name: str) -> dict:
    t = tdir(name)
    with META_LOCK:
        m = load_meta(t)
        s = m.setdefault("sittings", [])
        if not s or s[-1].get("end"):
            s.append({"start": time.time()})
            save_meta(t, m)
        return s[-1]


def close_sitting(name: str) -> dict:
    t = tdir(name)
    with META_LOCK:
        return _close_sitting(t)


def _close_sitting(t: Path) -> dict:
    m = load_meta(t)
    s = m.get("sittings", [])
    if not s or s[-1].get("end"):
        raise HTTPException(409, "no open sitting")
    cur = s[-1]
    cur["end"] = time.time()
    start = cur["start"]
    agents: dict[str, int] = {}
    for line in tail_text(t / "logs/agent-actions.log", 8_000_000).splitlines():   # newest lines: this sitting's
        ts = line.split(" | ", 1)[0].strip()
        try:
            when = datetime.fromisoformat(ts).timestamp()
        except ValueError:
            continue
        if when >= start:
            a = re.search(r"agent=([^ |]+)", line)
            k = a.group(1) if a else "?"
            agents[k] = agents.get(k, 0) + 1
    evs = [e["text"] for e in m.get("events", []) if e["ts"] >= start]
    dur = int((cur["end"] - start) / 60)
    did = ", ".join(f"{k} {v} cmd" for k, v in sorted(agents.items())) or "no target traffic"
    cur["summary"] = {"minutes": dur, "commands": agents, "events": evs[-30:]}
    save_meta(t, m)
    a, b = datetime.fromtimestamp(start), datetime.fromtimestamp(cur["end"])
    entry = (f"## {a:%Y-%m-%d} · sitting {a:%H:%M}–{b:%H:%M} ({dur} min, terminal)\n- Traffic: {did}\n"
             + "".join(f"- {e}\n" for e in evs[-15:]))
    _journal_insert(t, entry)
    return cur


def _journal_insert(t: Path, entry: str) -> None:
    j = t / "notes/journal.md"
    txt = j.read_text(errors="replace") if j.exists() else f"# {t.name} journal\n"
    i = txt.find("\n## ")
    entry = entry.rstrip("\n") + "\n"
    j.write_text(txt.rstrip("\n") + "\n\n" + entry if i < 0 else txt[: i + 1] + entry + "\n" + txt[i + 1 :])


def journal_add(name: str, text: str, who: str = "human") -> None:
    t = tdir(name)
    body = "\n".join(l if l.startswith("- ") else f"- {l}" for l in text.strip().splitlines() if l.strip())
    _journal_insert(t, f"## {datetime.now():%Y-%m-%d %H:%M} · {who}\n{body}\n")
