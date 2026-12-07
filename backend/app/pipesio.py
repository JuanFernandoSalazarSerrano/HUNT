"""The pipeline registry for the old server: 30-automation/pipelines/pipelines.conf, read on every use (no restart).
The parser is 30-automation/scripts/pipes.py, the same one abc.py uses. Port of desktop/core/src/pipes.rs."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import time

from fastapi import HTTPException

from .paths import ROOT, _load, tdir

PIPE_DIR = ROOT / "30-automation/pipelines"
FILE = PIPE_DIR / "pipelines.conf"
REL = "30-automation/pipelines/pipelines.conf"
LIMIT = 100_000


def _mod():  # not cached: picks up edits of pipes.py too
    return _load("pipes_mod", ROOT / "30-automation/scripts/pipes.py")


def load() -> tuple[list[dict], list[dict]]:
    return _mod().load(ROOT)


def runnable(name: str) -> dict:
    p = next((x for x in load()[0] if x["name"] == name), None)
    if p is None:
        raise HTTPException(400, f"unknown pipeline {name}: it isn't listed in {REL}")
    if not p["exists"]:
        raise HTTPException(400, f"pipeline {name} is listed, but 30-automation/pipelines/{name}.sh doesn't exist")
    return p


def listing() -> dict:
    text = FILE.read_text(errors="replace") if FILE.is_file() else ""
    pipes, errors = load()
    return {"file": REL, "text": text, "pipelines": pipes, "errors": errors}


def intel(q: str) -> dict:
    """INTEL <what>: one SecurityContext lookup as Markdown. The logic is in 30-automation/pipelines/vulnintel.py."""
    q = q.strip()
    if not q or len(q) > 200:
        raise HTTPException(400, "INTEL needs what to look up: a CVE id, vendor:product@version, eco/package@version, owner/repo or a technology name")
    try:
        p = subprocess.run(["/usr/bin/python3", str(PIPE_DIR / "vulnintel.py"), "intel", *q.split()], cwd=ROOT,
                           capture_output=True, text=True, timeout=150, stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        return {"query": q, "rc": None, "text": "", "err": "timed out after 150 s"}
    return {"query": q, "rc": p.returncode, "text": p.stdout, "err": "\n".join(p.stderr.splitlines()[-4:])}


def wordlists(target: str) -> dict:
    """RECN's list for FUZZ_WORDLIST (the content pipeline). Built by 30-automation/pipelines/content.py, the code that
    also checks the list when the pipeline runs. Port of pipes.rs wordlists()."""
    t = tdir(target)
    try:
        p = subprocess.run(["/usr/bin/python3", "-I", str(PIPE_DIR / "content.py"), t.name, "wordlists"], cwd=ROOT,
                           capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        raise HTTPException(500, "content.py wordlists timed out")
    try:
        return json.loads(p.stdout)
    except ValueError:
        raise HTTPException(500, f"content.py wordlists failed (exit {p.returncode}): {' '.join(p.stderr.splitlines()[-3:])}")


def put(text: str) -> dict:
    if len(text) > LIMIT:
        raise HTTPException(413, f"pipelines.conf is limited to {LIMIT} characters")
    if not text.endswith("\n"):
        text += "\n"
    old = FILE.read_text(errors="replace") if FILE.is_file() else None
    if old != text:
        if old is not None:
            h = PIPE_DIR / ".history"
            h.mkdir(exist_ok=True)
            stamp = time.strftime("%Y%m%d-%H%M%S")
            dst, n = h / f"pipelines.conf.{stamp}", 1
            while dst.exists():
                dst, n = h / f"pipelines.conf.{stamp}_{n}", n + 1
            shutil.copy2(FILE, dst)
        tmp = PIPE_DIR / f".pipelines.conf.{os.getpid()}.tmp"
        tmp.write_text(text)
        tmp.replace(FILE)
    return listing()
