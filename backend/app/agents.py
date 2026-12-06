"""Launch Claude Code subagents headless from fixed prompt templates. The human's confirmed click is the explicit request."""
from __future__ import annotations

import json
import shutil
import unicodedata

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
                "cost_usd": meta.get("cost_usd"), "refused": meta.get("refused") or []}
    return None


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
    return f"{base}. HELM first: read 00-hitl/HELM.md and 50-targets/{target}/HELM.md (missing or empty = skip)"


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


def argv_for(agent: str, prompt: str) -> list[str]:
    c = config()
    argv = [c["claude_bin"], "-p", prompt, "--output-format", "stream-json", "--verbose", "--max-turns", str(int(c["max_turns"]))]
    if c.get("model"):
        argv += ["--model", c["model"]]
    if c.get("agent_direct", True) and agent in AGENTS:
        argv += ["--agent", agent]
    # --add-dir, the headless note, --allowedTools …, --disallowedTools … (variadic: keep another flag after them)
    argv += agentperms_mod().flags(_hunts())
    return argv + [str(a) for a in c.get("agent_extra_args", [])]


def _max_hunters() -> int:
    v = config().get("max_hunters", 3)
    n = int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else 3
    return max(1, min(10, n))


def launch(target: str, agent: str, cls: str, file: str, asset: str, confirm: bool, dry_run: bool, text: str = "") -> dict:
    prompt = prompt_for(target, agent, cls, file, asset, text)
    argv = argv_for(agent, prompt)
    cost = abc_mod().COST.get(agent, "?")
    if dry_run or not confirm:
        perms = permissions()
        return {"dry_run": True, "prompt": prompt, "argv": argv, "cost": cost, "cwd": str(ROOT),
                "allow": perms["allow"], "rules": perms["rules"]}
    if not shutil.which(argv[0]):
        raise HTTPException(500, f"{argv[0]} not found on PATH")
    j = jobs.start(target, "agent", f"{agent}" + (f" {cls}" if cls else ""), argv,
                   env={"REQ_AGENT": f"hunter-{cls}" if agent == "hunter" and cls else agent},
                   meta={"prompt": prompt, "cost_class": cost,
                         # hunters may run side by side: req's rate limit is shared, so together they keep the program's rate
                         **({"group": "hunter", "parallel": _max_hunters()}
                            if agent == "hunter" else {})})
    return {"job": j.public(), "prompt": prompt}
