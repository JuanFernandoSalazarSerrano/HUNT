"""AGNT's teacher for the old server: a read-only Claude agent the human talks to about one session. All the logic is
in 80-terminal/teach.py, shared with the window and the terminal; this only runs it. Port of desktop/core/src/teach.rs."""
from __future__ import annotations

import json
import subprocess

from fastapi import HTTPException

from .paths import HUNTS, ROOT, TERM, tdir

SCRIPT = TERM / "teach.py"


def _run(cmd: str, t: str, stdin: str | None = None) -> dict:
    tdir(t)                                  # a session that exists, under a safe name, before the name reaches the script
    try:
        p = subprocess.run(["/usr/bin/python3", "-I", str(SCRIPT), cmd, t, "--hunts", str(HUNTS)], cwd=ROOT, input=stdin,
                           capture_output=True, text=True, timeout=60, stdin=None if stdin is not None else subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        raise HTTPException(500, "teach.py failed (exit timeout)")
    try:
        v = json.loads(p.stdout.strip())
    except ValueError:
        raise HTTPException(500, f"teach.py failed (exit {p.returncode}): {' '.join(p.stderr.strip().splitlines()[-3:])}")
    if isinstance(v, dict) and v.get("ok") is False:     # busy, no claude, empty question: shown as-is
        code = v.get("code") if isinstance(v.get("code"), int) and 400 <= v["code"] < 600 else 409
        raise HTTPException(code, v.get("error") or "refused")
    return v


def state(t: str) -> dict:
    return _run("state", t)


def info(t: str) -> dict:
    return _run("info", t)


def start(t: str, q: str) -> dict:
    return _run("start", t, q)


def stop(t: str) -> dict:
    return _run("stop", t)


def new(t: str) -> dict:
    return _run("new", t)
