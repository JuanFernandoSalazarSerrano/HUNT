"""00-hitl queue: list requests, approve / reject them (the human's job; the terminal is the human's hand)."""
from __future__ import annotations

import re
import time
from datetime import datetime

from fastapi import HTTPException

from .paths import HITL, inside, read_text
from .sessions import HITL_FN_RE as FN_RE, event

BOXES = ("pending", "approved", "rejected")


def _item(box: str, f) -> dict:
    m = FN_RE.match(f.name)
    st = f.stat()
    txt = read_text(f, 100_000)
    title = re.search(r"^# (.+)$", txt, re.M)
    exp = re.search(r"^- Expires:\s*(\d+)\s*h", txt, re.M)
    hours = int(exp.group(1)) if exp else 24
    return {"box": box, "name": f.name, "ts": m.group(1) if m else "", "target": m.group(2) if m else "?",
            "type": m.group(3) if m else "?", "slug": m.group(4) if m else f.stem,
            "title": title.group(1) if title else f.stem, "mtime": st.st_mtime, "ctime": st.st_ctime,
            "expired": box == "approved" and time.time() - st.st_ctime > hours * 3600, "expires_h": hours}


def list_all(target: str | None = None) -> dict:
    out = {}
    for b in BOXES:
        d = HITL / b
        fs = sorted((f for f in d.glob("*.md") if f.is_file()), key=lambda p: p.stat().st_mtime, reverse=True) if d.is_dir() else []
        items = [_item(b, f) for f in fs]
        if target:
            items = [i for i in items if i["target"] == target]
        out[b] = items[:300]
    return out


def get(box: str, name: str) -> dict:
    if box not in BOXES:
        raise HTTPException(400, "bad box")
    p = inside(HITL / box, name)
    if not p.is_file():
        raise HTTPException(404, "no such request")
    return {**_item(box, p), "text": read_text(p)}


def decide(name: str, decision: str, conditions: str = "", expires_h: int = 24, reason: str = "") -> dict:
    if decision not in ("approve", "reject"):
        raise HTTPException(400, "decision must be approve / reject")
    src = inside(HITL / "pending", name)
    if not src.is_file():
        raise HTTPException(404, "not in pending/ (already decided?)")
    if decision == "reject" and not reason.strip():
        raise HTTPException(422, "say why it's rejected, so the agent can propose something else")
    expires_h = max(1, min(int(expires_h or 24), 24 * 14))
    txt = read_text(src, 2_000_000)
    label = ("approved with changes" if conditions.strip() else "approved") if decision == "approve" else "rejected"
    cond = conditions.strip() if decision == "approve" else f"Reason: {reason.strip()}"
    by = f"human via HUNT terminal, {datetime.now():%Y-%m-%d %H:%M}"
    fields = {"Decision": label, "Conditions / changes": cond.replace("\n", " "), "Expires": f"{expires_h}h", "By": by}
    if re.search(r"^- Decision:", txt, re.M):
        for k, v in fields.items():
            txt = re.sub(rf"^- {re.escape(k)}:.*$", lambda _m, k=k, v=v: f"- {k}: {v}", txt, count=1, flags=re.M)
    else:
        txt = txt.rstrip("\n") + "\n\n---\n## Decision\n" + "".join(f"- {k}: {v}\n" for k, v in fields.items())
    dst_dir = HITL / ("approved" if decision == "approve" else "rejected")
    dst_dir.mkdir(exist_ok=True)
    dst = dst_dir / src.name
    if dst.exists():
        raise HTTPException(409, "a file with that name was already decided")
    src.write_text(txt)
    src.rename(dst)                    # rename sets ctime = now → the 24h approval clock starts here
    m = FN_RE.match(name)
    if m:
        event(m.group(2), f"{label} HITL {m.group(3)} '{m.group(4)}'" + (f": {cond[:80]}" if cond else ""))
    return {"ok": True, "to": f"00-hitl/{dst_dir.name}/{dst.name}"}
