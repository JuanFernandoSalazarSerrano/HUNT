"""Launch Claude Code subagents headless from fixed prompt templates. The human's confirmed click is the explicit request."""
from __future__ import annotations

import json
import os
import re
import shutil
import time
import unicodedata
from pathlib import Path

from fastapi import HTTPException

from . import jobs, sessions
from .data import hunt_get
from .paths import HUNTS, ROOT, TERM, abc_mod, agentperms_mod, rel_root, tdir

CONFIG = TERM / "config.json"
DEFAULTS = {
    "claude_bin": "claude",
    "max_turns": 60,
    # headless runs can't answer permission prompts. acceptEdits lets agents write notes/candidates; which shell
    # commands they may run, and which files stay locked, comes from agentperms.py (AGNT → Permissions).
    "agent_extra_args": ["--permission-mode", "acceptEdits"],
    "model": "",
    # run the role itself (`claude --agent <role>`), not a session that then launches it
    "agent_direct": True,
    # hunters may run side by side (req's rate limit is shared across processes); everything else runs alone
    "max_hunters": 3,
}
AGENTS = ["recon", "mapper", "scanner", "hunter", "validator", "reporter", "monitor"]
CLASSES = sorted(p.name for p in (ROOT / "10-tools/05-vuln-classes").iterdir() if p.is_dir())


def config() -> dict:
    try:
        return {**DEFAULTS, **json.loads(CONFIG.read_text())}
    except (OSError, ValueError):
        return dict(DEFAULTS)


def options(target: str) -> dict:
    t = tdir(target)
    cands = sorted(rel_root(f) for f in (t / "findings/candidates").glob("*.md"))
    valid = sorted(rel_root(f) for f in (t / "findings/validated").glob("*.md"))
    return {"agents": AGENTS,
            "cost": abc_mod().COST, "classes": CLASSES, "candidates": cands, "validated": valid,
            "hunt": hunt_items(target),
            "claude_found": bool(shutil.which(config()["claude_bin"])), "config": config(), "last_run": last_run(t)}


def hunt_items(target: str) -> list[dict]:
    """Every row, by rank (the HUNT tab's numbering). The Status column is free text when an agent wrote it (the HUNT
    tab shows such rows as "todo"), so only the human's own words close a row: done, dropped."""
    out = []
    for i, r in enumerate(hunt_get(target)["rows"]):
        if r["asset"]:
            st = r["status"].strip().lower()
            out.append({"n": i + 1, "asset": r["asset"], "status": st if st in ("next", "doing", "done", "dropped") else "todo"})
    return out[:100]


def last_run(t) -> dict | None:
    """The latest agent run on this target, with the commands Claude Code refused in it (AGNT and HOME show them)."""
    try:
        lines = (t / "logs/terminal-jobs.jsonl").read_text(errors="replace").splitlines()
    except OSError:
        return None
    for line in reversed(lines):
        try:
            j = json.loads(line)
        except ValueError:
            continue
        if not isinstance(j, dict) or j.get("kind") != "agent":
            continue
        meta = j.get("meta") if isinstance(j.get("meta"), dict) else {}
        return {"id": j.get("id"), "label": j.get("label"), "ended": j.get("ended"), "rc": j.get("rc"),
                "cost_usd": meta.get("cost_usd"), "refused": meta.get("refused") or [],
                "limit": limit_of(t, j), "session_id": session_of(t, j)}
    return None


SID_RE = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")


def run_record(t, rid: str) -> dict | None:
    """A finished agent run on this target (logs/terminal-jobs.jsonl), by job id."""
    try:
        lines = (t / "logs/terminal-jobs.jsonl").read_text(errors="replace").splitlines()
    except OSError:
        return None
    for line in reversed(lines):
        try:
            j = json.loads(line)
        except ValueError:
            continue
        if isinstance(j, dict) and j.get("id") == rid and j.get("kind") == "agent":
            return j
    return None


def claude_projects() -> Path:
    """Where Claude Code keeps its conversations (one folder per working directory)."""
    d = os.environ.get("CLAUDE_CONFIG_DIR")
    return Path(d) / "projects" if d else Path.home() / ".claude/projects"


def sessions_like(prefix: str) -> list[str]:
    """The conversation files Claude Code still keeps whose id starts with `prefix`."""
    base = claude_projects()
    found = {f.stem for d in (base.iterdir() if base.is_dir() else []) if d.is_dir() for f in d.glob(f"{prefix}*.jsonl")}
    return sorted(s for s in found if SID_RE.match(s))


def run_log(t, j: dict) -> str | None:
    """The run's saved log (logs/terminal-job_<started>_<label>.log), named the way jobs.py names it."""
    if not isinstance(j.get("started"), (int, float)):
        return None
    slug = re.sub(r"[^a-z0-9-]", "-", str(j.get("label") or "").lower())[:40]
    try:
        return (t / f"logs/terminal-job_{time.strftime('%Y%m%d-%H%M%S', time.localtime(j['started']))}_{slug}.log").read_text(errors="replace")
    except OSError:
        return None


def limit_of(t, j: dict) -> str | None:
    """The usage-limit message that stopped the run, if one did (meta.limit; older runs: their saved log)."""
    meta = j.get("meta") if isinstance(j.get("meta"), dict) else {}
    if isinstance(meta.get("limit"), str):
        return meta["limit"]
    log = run_log(t, j)
    return jobs.limit_line(log) if log else None


def session_of(t, j: dict) -> str | None:
    """The run's Claude conversation, if Claude Code still keeps it: meta.session_id, or for runs from before HUNT saved
    it, the 8-character prefix its saved log shows ("■ claude session 1a2b3c4d"), when exactly one conversation matches."""
    meta = j.get("meta") if isinstance(j.get("meta"), dict) else {}
    sid = meta.get("session_id") if isinstance(meta.get("session_id"), str) else None
    if not sid and (log := run_log(t, j)):
        m = re.search(r"■ claude session ([0-9a-f]{8}) ", log)
        if m and len(all_ := sessions_like(m.group(1))) == 1:
            sid = all_[0]
    return sid if sid and SID_RE.match(sid) and sid in sessions_like(sid) else None


def continue_prompt(target: str, why: str) -> str:
    """What a continued run is told: the task is already in the conversation; time has passed, so look before acting."""
    return (f"Continue your previous run on {target}: {why}. Time has passed and the human may have acted since, so look at "
            f"the current state first: 00-hitl/STOP, 00-hitl/HELM.md and 50-targets/{target}/HELM.md, your requests in "
            f"00-hitl/pending/, approved/ and rejected/, the files you were writing, and 50-targets/{target}/logs/agent-actions.log "
            "for what you already sent. Don't redo finished steps or resend logged requests. Then carry on exactly where you "
            "left off, and end with the final report you were going to write.")


def resume(target: str, rid: str, confirm: bool, dry_run: bool) -> dict:
    """AGNT → Continue: resume a finished agent run's own conversation (`claude -p … --resume <session>`), with the same
    role, the current permissions and a prompt that makes it re-check the state first."""
    t = tdir(target)
    rec = run_record(t, rid)
    if not rec:
        raise HTTPException(404, "no finished agent run with that id on this target")
    label = str(rec.get("label") or "")
    meta = rec.get("meta") if isinstance(rec.get("meta"), dict) else {}
    base = label.removesuffix(" (continued)")
    if isinstance(meta.get("agent"), str):
        agent, cls = meta["agent"], str(meta.get("cls") or "")
    else:
        agent, _, cls = base.partition(" ")
    if agent not in AGENTS:
        raise HTTPException(400, f"can't tell which agent run {rid} was")
    sid = session_of(t, rec)
    if not sid:
        raise HTTPException(409, "Claude Code no longer keeps that run's conversation (or HUNT never saw its id): launch a new run instead")
    if lim := limit_of(t, rec):
        why = f"it stopped because the human's usage limit ran out (\"{lim}\")"
    elif rec.get("rc") == 0:
        why = "it ended, and the human asked you to keep going"
    else:
        why = f"it stopped before the end (rc={rec.get('rc', '?')})"
    prompt = continue_prompt(target, why)
    argv = argv_for(target, agent, prompt) + ["--resume", sid]
    cost = abc_mod().COST.get(agent, "?")
    if dry_run or not confirm:
        perms = permissions()
        return {"dry_run": True, "prompt": prompt, "argv": argv, "cost": cost, "cwd": str(ROOT),
                "allow": perms["allow"], "rules": perms["rules"], "session_id": sid, "label": label}
    if not shutil.which(argv[0]):
        raise HTTPException(500, f"{argv[0]} not found on PATH")
    j = jobs.start(target, "agent", f"{base} (continued)", argv,
                   env={"REQ_AGENT": f"hunter-{cls}" if agent == "hunter" and cls else agent},
                   meta={"prompt": prompt, "cost_class": cost, "agent": agent, "cls": cls, "resumed_from": rid,
                         "session_id": sid, **({"group": "hunter", "parallel": _max_hunters()} if agent == "hunter" else {})})
    return {"job": j.public(), "prompt": prompt}


def _hunts():
    return agentperms_mod().hunts_dir(HUNTS)


def permissions() -> dict:
    """AGNT → Permissions: the list agents may run without asking, each entry checked, and what's always locked."""
    return agentperms_mod().show(_hunts())


def permissions_put(body: dict) -> dict:
    r = agentperms_mod().save(body, _hunts())
    if r.get("ok") is False:
        raise HTTPException(r.get("code", 400), r.get("error"))
    return r


def asks() -> dict:
    """What agents are waiting on right now (permbridge.py's questions), with the job's label when HUNT knows it."""
    out = agentperms_mod().asks()
    byid = {j["id"]: j for j in jobs.listing()}
    for q in out:
        if (j := byid.get(q.get("job") or "")):
            q["label"] = j["label"]
            q["target"] = q.get("target") or j["target"]
    return {"ok": True, "asks": out}


def answer(rid: str, body: dict) -> dict:
    """The human's answer to one ask (once | always | deny, + a note for the agent). Recorded in the session's events."""
    r = agentperms_mod().answer({**(body or {}), "id": rid}, _hunts())
    if r.get("ok") is False:
        raise HTTPException(r.get("code", 400), r.get("error"))
    if r.get("target"):
        try:
            tdir(r["target"])
            sessions.event(r["target"], r["event"])
        except HTTPException:
            pass
    return r


def clean_text(text: str) -> str:
    """The human's own words for a custom hunt: one line, no control characters, at most 600 characters."""
    t = " ".join("".join(" " if unicodedata.category(c) == "Cc" else c for c in text or "").split())
    if not t:
        raise HTTPException(400, "write what the hunter should look for")
    if len(t) > 600:
        raise HTTPException(400, "keep what you write under 600 characters")
    return t


def prompt_for(target: str, agent: str, cls: str = "", file: str = "", asset: str = "", text: str = "") -> str:
    """The fixed prompt, plus the HELM sentence every run gets (the steering is in the files, never in the prompt).
    cls: a class folder, "auto" (the hunter picks the most logical class) or "custom" (text = the human's own words)."""
    base = _base_prompt(target, agent, cls, file, asset, text)
    helm = f"{base}. HELM first: read 00-hitl/HELM.md and 50-targets/{target}/HELM.md (missing or empty = skip)"
    return f"{helm}. {FREEROAM_NOTE}" if agentperms_mod().is_freeroam(target) else helm


# What every agent run on a freeroam session is told (AGENTS.md section 13). The same sentence as agents.rs.
FREEROAM_NOTE = ("FREEROAM session (AGENTS.md section 13): the human's lab or CTF. Every host is in scope and T2 "
                 "needs no approval: run payload tools and `req --tier T2` directly, with no HITL request. Still pipe hosts through "
                 "scope-check.py (it passes everything except what out-of-scope.txt fences off), keep STOP, req and the action log, and "
                 "stay on the lab: no real users' data, money or third parties")


def _base_prompt(target: str, agent: str, cls: str = "", file: str = "", asset: str = "", text: str = "") -> str:
    t = tdir(target)
    if agent in ("recon", "mapper", "scanner", "monitor"):
        return f"run {agent} on {target}"
    if agent == "hunter":
        if cls == "auto":
            what = "this hunt-list item" if asset else "the top open item of the ranked hunt list"
            p = (f"run hunter on {target}, class: pick the most logical bug class for {what} yourself (a folder of "
                 "10-tools/05-vuln-classes/ or any other class). One class only: name it and say why before you start")
        elif cls == "custom":
            p = f'run hunter on {target}, class as the human wrote it: "{clean_text(text)}"'
        elif cls in CLASSES:
            p = f"run hunter on {target}, class {cls}"
        else:
            raise HTTPException(400, "pick a vuln class")
        if asset:
            if asset not in [r["asset"] for r in hunt_get(target)["rows"]]:
                raise HTTPException(400, "asset must be a row of the hunt list")
            p += f", focus on hunt-list item: {asset}"
        return p
    if agent in ("validator", "reporter"):
        sub = "findings/candidates" if agent == "validator" else "findings/validated"
        f = (ROOT / file).resolve() if file else None
        base = (t / sub).resolve()
        if not f or f.parent != base or not f.is_file():
            raise HTTPException(400, f"pick a file from {sub}/")
        # validator: ONLY the target and the path. Never the hunter's reasoning (deny agent must not be anchored)
        return f"run {agent} on {rel_root(t / sub / f.name)}"
    raise HTTPException(400, "unknown agent")


def argv_for(target: str, agent: str, prompt: str) -> list[str]:
    c = config()
    argv = [c["claude_bin"], "-p", prompt, "--output-format", "stream-json", "--verbose", "--max-turns", str(int(c["max_turns"]))]
    if c.get("model"):
        argv += ["--model", c["model"]]
    if c.get("agent_direct", True) and agent in AGENTS:
        argv += ["--agent", agent]
    # --add-dir, the headless note, --allowedTools …, --disallowedTools … (variadic: keep another flag after them)
    argv += agentperms_mod().flags(_hunts(), target)   # a freeroam session's run also gets the lab tool list
    return argv + [str(a) for a in c.get("agent_extra_args", [])]


def _max_hunters() -> int:
    v = config().get("max_hunters", 3)
    n = int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else 3
    return max(1, min(10, n))


def launch(target: str, agent: str, cls: str, file: str, asset: str, confirm: bool, dry_run: bool, text: str = "") -> dict:
    prompt = prompt_for(target, agent, cls, file, asset, text)
    argv = argv_for(target, agent, prompt)
    cost = abc_mod().COST.get(agent, "?")
    if dry_run or not confirm:
        perms = permissions()
        return {"dry_run": True, "prompt": prompt, "argv": argv, "cost": cost, "cwd": str(ROOT),
                "allow": perms["allow"], "rules": perms["rules"]}
    if not shutil.which(argv[0]):
        raise HTTPException(500, f"{argv[0]} not found on PATH")
    j = jobs.start(target, "agent", f"{agent}" + (f" {cls}" if cls else ""), argv,
                   env={"REQ_AGENT": f"hunter-{cls}" if agent == "hunter" and cls else agent},
                   meta={"prompt": prompt, "cost_class": cost, "agent": agent, "cls": cls,
                         # hunters may run side by side: req's rate limit is shared, so together they keep the program's rate
                         **({"group": "hunter", "parallel": _max_hunters()}
                            if agent == "hunter" else {})})
    return {"job": j.public(), "prompt": prompt}
