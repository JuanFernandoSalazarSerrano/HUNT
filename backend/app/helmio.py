"""HELM tab: read and save the human's steering text (00-hitl/HELM.md, 50-targets/<t>/HELM.md).

The approval rules come from 30-automation/scripts/helm.py (the one HELM parser). This module only adds saving
with history, which is a human action: the terminal is the human's hand, agents never call it.
"""
from __future__ import annotations

import importlib.util
import os
import re
import shutil
import time
from pathlib import Path

from fastapi import HTTPException

from .paths import HITL, ROOT, STOP, rel_root, tdir
from .sessions import event

LIMIT = 200_000
HIST = ".helm-history"
HIST_RE = re.compile(r"^HELM\.md\.\d{8}-\d{6}(_\d+)?$")
_mod = None


def helm_mod():
    global _mod
    if _mod is None:
        spec = importlib.util.spec_from_file_location("helm_mod", ROOT / "30-automation/scripts/helm.py")
        _mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(_mod)
    return _mod


def _file(scope: str, target: str | None) -> Path:
    if scope == "global":
        return HITL / "HELM.md"
    if scope == "session":
        if not target:
            raise HTTPException(400, "a session HELM needs a target")
        return tdir(target) / "HELM.md"
    raise HTTPException(400, "scope must be global or session")


def _one(p: Path, label: str, approvals: list) -> dict:
    h = p.parent / HIST
    hist = sorted((f for f in h.glob("HELM.md.*") if f.is_file() and HIST_RE.match(f.name)),
                  key=lambda f: f.stat().st_mtime, reverse=True)[:30] if h.is_dir() else []
    txt = p.read_text(errors="replace") if p.is_file() else ""
    return {"label": label, "path": rel_root(p), "text": txt, "mtime": p.stat().st_mtime if p.is_file() else None,
            "empty": not txt.strip(), "approvals": approvals,
            "history": [{"name": f.name, "mtime": f.stat().st_mtime} for f in hist]}


def get(target: str | None) -> dict:
    if target:
        tdir(target)                                     # 400 / 404 like every session route
    rep = helm_mod().report(target or None)
    out = {"stop": STOP.exists(), "global": _one(HITL / "HELM.md", "global", rep["global"]["approvals"]), "session": None}
    if target:
        out["session"] = _one(tdir(target) / "HELM.md", target, rep.get("session", {}).get("approvals", []))
    return out


def history(scope: str, target: str | None, name: str) -> dict:
    if not HIST_RE.match(name or ""):
        raise HTTPException(400, "bad history name")
    f = _file(scope, target).parent / HIST / name
    if not f.is_file():
        raise HTTPException(404, "no such version")
    return {"text": f.read_text(errors="replace"), "mtime": f.stat().st_mtime}


def put(scope: str, target: str | None, text: str) -> dict:
    if len(text) > LIMIT:
        raise HTTPException(413, f"HELM is limited to {LIMIT} characters")
    p = _file(scope, target)
    if text.strip() and not text.endswith("\n"):
        text += "\n"
    old = p.read_text(errors="replace") if p.is_file() else None
    if old != text:
        if old is not None:
            h = p.parent / HIST
            h.mkdir(exist_ok=True)
            stamp = time.strftime("%Y%m%d-%H%M%S")
            dst, n = h / f"HELM.md.{stamp}", 1
            while dst.exists():
                dst, n = h / f"HELM.md.{stamp}_{n}", n + 1
            shutil.copy2(p, dst)                         # keeps the old mtime: "since" reads it
        tmp = p.with_name(f".HELM.md.{os.getpid()}.tmp")
        tmp.write_text(text)
        tmp.replace(p)
        if scope == "session":
            event(target, "edited HELM.md in the terminal")
    return get(target if scope == "session" else None)
