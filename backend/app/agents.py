"""Launch Claude Code subagents headless from fixed prompt templates. The human's confirmed click is the explicit request."""
from __future__ import annotations

import json
import shutil

from fastapi import HTTPException

from . import jobs
from .data import hunt_get
from .paths import ROOT, TERM, abc_mod, rel_root, tdir

CONFIG = TERM / "config.json"
DEFAULTS = {
    "claude_bin": "claude",
    "max_turns": 60,
    # headless runs can't answer permission prompts. acceptEdits lets agents write notes/candidates; Bash
    # still follows your Claude Code permission settings (.claude/settings*.json). Tune here if runs stall.
    "agent_extra_args": ["--permission-mode", "acceptEdits"],
    "model": "",
}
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
    return {"agents": ["recon", "mapper", "scanner", "hunter", "validator", "reporter", "monitor"],
            "cost": abc_mod().COST, "classes": CLASSES, "candidates": cands, "validated": valid,
            "hunt": [r["asset"] for r in hunt_get(target)["rows"] if r["status"].lower() in ("todo", "next", "")][:30],
            "claude_found": bool(shutil.which(config()["claude_bin"])), "config": config()}


def prompt_for(target: str, agent: str, cls: str = "", file: str = "", asset: str = "") -> str:
    """The fixed prompt, plus the HELM sentence every run gets (the steering is in the files, never in the prompt)."""
    base = _base_prompt(target, agent, cls, file, asset)
    return f"{base}. HELM first: read 00-hitl/HELM.md and 50-targets/{target}/HELM.md (missing or empty = skip)"


def _base_prompt(target: str, agent: str, cls: str = "", file: str = "", asset: str = "") -> str:
    t = tdir(target)
    if agent in ("recon", "mapper", "scanner", "monitor"):
        return f"run {agent} on {target}"
    if agent == "hunter":
        if cls not in CLASSES:
            raise HTTPException(400, "pick a vuln class")
        p = f"run hunter on {target}, class {cls}"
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


def argv_for(prompt: str) -> list[str]:
    c = config()
    argv = [c["claude_bin"], "-p", prompt, "--output-format", "stream-json", "--verbose", "--max-turns", str(int(c["max_turns"]))]
    if c.get("model"):
        argv += ["--model", c["model"]]
    return argv + [str(a) for a in c.get("agent_extra_args", [])]


def launch(target: str, agent: str, cls: str, file: str, asset: str, confirm: bool, dry_run: bool) -> dict:
    prompt = prompt_for(target, agent, cls, file, asset)
    argv = argv_for(prompt)
    cost = abc_mod().COST.get(agent, "?")
    if dry_run or not confirm:
        return {"dry_run": True, "prompt": prompt, "argv": argv, "cost": cost, "cwd": str(ROOT)}
    if not shutil.which(argv[0]):
        raise HTTPException(500, f"{argv[0]} not found on PATH")
    j = jobs.start(target, "agent", f"{agent}" + (f" {cls}" if cls else ""), argv,
                   env={"REQ_AGENT": agent}, meta={"prompt": prompt, "cost_class": cost})
    return {"job": j.public(), "prompt": prompt}
