"""Workspace paths, safe path resolution and the shared Python modules we reuse (req, scope-check, abc)."""
from __future__ import annotations

import importlib.util
import json
import os
import re
from functools import lru_cache
from pathlib import Path

from fastapi import HTTPException

ROOT = Path(__file__).resolve().parents[3]          # .../Tools
TERM = ROOT / "80-terminal"
TARGETS = ROOT / "50-targets"
HITL = ROOT / "00-hitl"
STOP = HITL / "STOP"
SECRETS = ROOT / ".secrets"
HUNTS = Path(os.environ.get("HUNTS_DIR", str(Path.home() / "Desktop" / "Hunts"))).expanduser()
CHAOS = Path(os.environ.get("CHAOS_LIST", str(Path.home() / "Desktop" / "chaos-bugbounty-list.json"))).expanduser()
NAME_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{0,62}$")


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


@lru_cache(maxsize=None)
def req_mod():
    return _load("req_mod", ROOT / "10-tools/09-utils/req/req.py")


@lru_cache(maxsize=None)
def scope_mod():
    return _load("scope_mod", ROOT / "30-automation/scripts/scope-check.py")


def programmd_mod():  # not cached: picks up edits (80-terminal/programmd.py: program.md field by field)
    return _load("programmd_mod", TERM / "programmd.py")


def agentperms_mod():  # not cached: picks up edits (80-terminal/agentperms.py: what AGNT agents may run, what's locked)
    return _load("agentperms_mod", TERM / "agentperms.py")


def abc_mod():  # not cached: cheap, and picks up edits
    return _load("abc_mod", ROOT / "30-automation/scripts/abc.py")


def valid_name(name: str) -> bool:
    return bool(NAME_RE.match(name)) and name != "_template" and ".." not in name


def tdir(name: str) -> Path:
    """The target workspace (50-targets/<name>, usually a symlink into ~/Desktop/Hunts)."""
    if not valid_name(name):
        raise HTTPException(400, f"bad session name: {name!r}")
    p = TARGETS / name
    if not p.is_dir():
        raise HTTPException(404, f"no such session: {name}")
    return p


def inside(base: Path, rel: str) -> Path:
    """Resolve rel under base; refuse traversal and anything secret."""
    if not rel or rel.startswith("/") or "\x00" in rel:
        raise HTTPException(400, "bad path")
    b = base.resolve()
    p = (b / rel).resolve()
    if p != b and b not in p.parents:
        raise HTTPException(403, "path escapes the session")
    if ".secrets" in p.parts or p.name.endswith(".env") or "cookies" in p.name:
        raise HTTPException(403, "secrets are never served")
    return p


def rel_root(p: Path) -> str:
    """Path relative to Tools/ the way agents see it (50-targets/<t>/..., not the Desktop location)."""
    try:
        return str(p.relative_to(ROOT))
    except ValueError:
        return str(p)


def read_text(p: Path, limit: int = 512_000) -> str:
    try:
        with open(p, "rb") as f:
            data = f.read(limit + 1)
    except OSError:
        return ""
    s = data[:limit].decode("utf-8", errors="replace")
    return s + ("\n… [truncated]" if len(data) > limit else "")


def tail_text(p: Path, limit: int = 2_000_000) -> str:
    """The END of a file (logs grow at the bottom: the newest lines are what matter). Drops a cut first line."""
    try:
        with open(p, "rb") as f:
            f.seek(0, os.SEEK_END)
            size = f.tell()
            f.seek(max(0, size - limit))
            data = f.read()
    except OSError:
        return ""
    if size > limit:
        data = data.split(b"\n", 1)[1] if b"\n" in data else b""
    return data.decode("utf-8", errors="replace")


def json_lines(p: Path, limit: int = 2_000_000) -> list[dict]:
    """JSONL rows from the end of a file. Skips broken lines and anything that isn't an object."""
    out = []
    for line in tail_text(p, limit).split("\n"):  # JSONL: \n only (splitlines also cuts at U+0085/U+2028)
        try:
            j = json.loads(line)
        except ValueError:
            continue
        if isinstance(j, dict):
            out.append(j)
    return out
