"""ASK for the old server: search the manual (free) and ask Claude. All the logic is in 80-terminal/ask.py, shared with
the window and the terminal; this only runs it. Port of desktop/core/src/ask.rs."""
from __future__ import annotations

import json
import re
import subprocess

from fastapi import HTTPException

from .paths import TERM

SCRIPT = TERM / "ask.py"


def _run(args: list[str], stdin: str | None = None, timeout: int = 30) -> dict:
    try:
        p = subprocess.run(["/usr/bin/python3", str(SCRIPT), *args], cwd=TERM, input=stdin, capture_output=True, text=True,
                           timeout=timeout, stdin=None if stdin is not None else subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        raise HTTPException(500, "ask.py failed (exit timeout)")
    try:
        return json.loads(p.stdout.strip())
    except ValueError:
        raise HTTPException(500, f"ask.py failed (exit {p.returncode}): {' '.join(p.stderr.strip().splitlines()[-3:])}")


def _ok_or_409(v: dict) -> dict:
    if v.get("ok") is False:
        raise HTTPException(409, v.get("error") or "refused")
    return v


def info() -> dict:
    v = _run(["info"])
    if "manual" not in v:
        raise HTTPException(500, v.get("error") or "ask.py info failed")
    return v


def state() -> dict:
    return _run(["state"], timeout=15)


def find(q: str) -> dict:
    q = q.strip()
    if len(q) > 300:
        raise HTTPException(400, "search with fewer words (300 characters at most)")
    return _run(["find", "--json", q]) if q else {"query": "", "hits": []}


def show(sid: str) -> dict:
    if not re.fullmatch(r"[A-Za-z0-9-]{1,60}", sid or ""):
        raise HTTPException(400, "bad section id")
    v = _run(["show", "--json", sid])
    if "id" not in v:
        raise HTTPException(404, v.get("error") or "no such section")
    return v


def start(q: str) -> dict:
    return _ok_or_409(_run(["start"], stdin=q, timeout=20))


def stop() -> dict:
    return _run(["stop"], timeout=15)


def new() -> dict:
    return _ok_or_409(_run(["new"], timeout=15))
