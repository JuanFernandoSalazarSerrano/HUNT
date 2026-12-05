"""Read-only views of a session's files (recon, scans, logs, hunt list, findings) + the few human edits."""
from __future__ import annotations

import json
import re
import shutil
import time
from datetime import date
from pathlib import Path

from fastapi import HTTPException

from .paths import ROOT, inside, json_lines, programmd_mod, read_text, rel_root, scope_mod, tail_text, tdir
from .sessions import META_LOCK, event

LISTS = {
    "subdomains": "recon/subdomains/all.txt",
    "resolved": "recon/dns/resolved.txt",
    "live": "recon/http/live.txt",
    "urls": "recon/urls/all.txt",
    "unique-urls": "recon/urls/unique.txt",
    "endpoints": "recon/js/endpoints.txt",
    "params": "recon/params/names.txt",
}


def newest(t: Path, pattern: str) -> Path | None:
    fs = sorted(t.glob(pattern), key=lambda p: p.stat().st_mtime)
    return fs[-1] if fs else None


def text_list(name: str, kind: str, q: str = "", limit: int = 5000) -> dict:
    t = tdir(name)
    if kind == "secret-leads":
        p = newest(t, "recon/js/secret-leads_*.txt")
    elif kind == "cnames":
        p = newest(t, "recon/dns/cnames_*.txt")
    elif kind in LISTS:
        p = t / LISTS[kind]
    else:
        raise HTTPException(404, "unknown list")
    rows = [l for l in read_text(p, 30_000_000).splitlines() if l.strip()] if p else []
    total = len(rows)
    if q:
        ql = q.lower()
        rows = [r for r in rows if ql in r.lower()]
    new = set()
    newf = {"subdomains": "recon/subdomains/new_*.txt", "live": "recon/http/new-live_*.txt",
            "endpoints": "recon/js/new-endpoints_*.txt", "params": "recon/params/new-names_*.txt",
            "urls": "recon/urls/new_*.txt"}.get(kind)
    if newf and (nf := newest(t, newf)):
        new = set(read_text(nf, 5_000_000).splitlines())
    return {"file": rel_root(p) if p else None, "total": total, "matched": len(rows),
            "rows": [{"v": r, "new": r in new} for r in rows[:limit]]}


def _strs(v) -> list[str]:
    """httpx's tech is a list, but older/odd lines carry a string or null: the UI always gets a list of strings."""
    if isinstance(v, list):
        return [str(x) for x in v if x is not None]
    return [str(v)] if v else []


def hosts(name: str) -> dict:
    t = tdir(name)
    by_url: dict[str, dict] = {}
    for f in sorted(t.glob("recon/http/httpx_*.jsonl"), key=lambda p: p.stat().st_mtime):
        for line in read_text(f, 50_000_000).split("\n"):  # JSONL: \n only (splitlines also cuts at U+0085/U+2028 inside a string)
            try:
                j = json.loads(line)
            except ValueError:
                continue
            if not isinstance(j, dict):
                continue
            u = j.get("url")
            if u:
                by_url[u] = {"url": u, "host": j.get("input") or j.get("host", ""), "status": j.get("status_code"),
                             "title": str(j.get("title") or ""), "tech": _strs(j.get("tech")), "server": str(j.get("webserver") or ""),
                             "length": j.get("content_length"), "ip": ((j.get("a") or [""])[0] if isinstance(j.get("a"), list) else j.get("host_ip", "")),
                             "cdn": j.get("cdn_name", ""), "seen": f.name[6:14]}
    new = set()
    if nf := newest(t, "recon/http/new-live_*.txt"):
        new = set(read_text(nf).splitlines())
    cn: dict[str, str] = {}
    if cf := newest(t, "recon/dns/cnames_*.txt"):
        for l in read_text(cf).splitlines():
            m = re.match(r"(\S+)\s+\[CNAME\]\s+\[(\S+)\]", l)
            if m:
                cn[m.group(1)] = m.group(2)
    blocked = {re.sub(r"^https?://([^/:]+).*", r"\1", str(b.get("url") or "")) for b in json_lines(t / "logs/blocks.jsonl", 10_000_000)}
    rows = []
    for h in by_url.values():
        hn = re.sub(r"^https?://([^/:]+).*", r"\1", h["url"])
        h.update(new=h["url"] in new, cname=cn.get(hn, ""), blocked=hn in blocked, hostname=hn)
        rows.append(h)
    rows.sort(key=lambda r: (not r["new"], r["hostname"]))
    return {"total": len(rows), "rows": rows}


def scans(name: str) -> dict:
    t = tdir(name)
    hits = []
    for f in sorted(t.glob("scans/nuclei_*.jsonl")):
        for line in read_text(f, 20_000_000).split("\n"):  # JSONL: \n only (splitlines also cuts at U+0085/U+2028 inside a string)
            try:
                j = json.loads(line)
            except ValueError:
                continue
            if not isinstance(j, dict):
                continue
            info = j.get("info") if isinstance(j.get("info"), dict) else {}
            hits.append({"severity": info.get("severity", "?"), "template": j.get("template-id", ""),
                         "name": info.get("name", ""), "at": j.get("matched-at", ""), "file": f.name,
                         "extracted": (j.get("extracted-results") or [])[:3]})
    order = {"critical": 0, "high": 1, "medium": 2, "low": 3, "info": 4}
    hits.sort(key=lambda h: order.get(h["severity"], 5))
    return {"total": len(hits), "rows": hits[:3000]}


def logs(name: str, kind: str, n: int = 400) -> dict:
    t = tdir(name)
    if kind == "actions":   # newest at the bottom of the file: read its end, not its start
        rows = [l for l in tail_text(t / "logs/agent-actions.log", 4_000_000).splitlines() if l.strip()][-n:]
        return {"rows": rows[::-1]}
    if kind == "blocks":
        return {"rows": json_lines(t / "logs/blocks.jsonl", 4_000_000)[-n:][::-1]}
    if kind == "pipelines":
        fs = sorted(t.glob("logs/pipeline_*.log"), key=lambda p: p.stat().st_mtime, reverse=True)[:50]
        return {"rows": [{"file": f.name, "mtime": f.stat().st_mtime, "size": f.stat().st_size} for f in fs]}
    if kind == "jobs":
        return {"rows": json_lines(t / "logs/terminal-jobs.jsonl", 4_000_000)[-n:][::-1]}
    raise HTTPException(404, "unknown log")


def file(name: str, rel: str) -> dict:
    t = tdir(name)
    p = inside(t, rel)
    if not p.is_file():
        raise HTTPException(404, "no such file")
    return {"path": rel_root(t / rel), "text": read_text(p), "mtime": p.stat().st_mtime}


# ---------- scope ----------
def scope_get(name: str) -> dict:
    t = tdir(name)
    return {"in": read_text(t / "scope/in-scope.txt"), "out": read_text(t / "scope/out-of-scope.txt"),
            "program": read_text(t / "program.md")}


def scope_put(name: str, which: str, text: str) -> dict:
    t = tdir(name)
    f = {"in": "scope/in-scope.txt", "out": "scope/out-of-scope.txt", "program": "program.md"}.get(which)
    if not f:
        raise HTTPException(400, "which must be in / out / program")
    p = t / f
    stamp = time.strftime("%Y%m%d-%H%M%S")
    hist = t / "scope" / ".history"
    hist.mkdir(exist_ok=True)
    if p.exists():
        shutil.copy2(p, hist / f"{Path(f).name}.{stamp}")
    p.write_text(text if text.endswith("\n") else text + "\n")
    event(name, f"edited {f} in the terminal")
    return {"ok": True}


def program_get(name: str) -> dict:
    """SCOP's Program form: program.md field by field + the checks (80-terminal/programmd.py, shared with the window)."""
    return programmd_mod().get(tdir(name))


def program_put(name: str, body: dict) -> dict:
    """Fields, test accounts (never logged) and "Ignore for now" items (session.json, so under its lock)."""
    pm = programmd_mod()
    try:
        with META_LOCK:
            r = pm.write(tdir(name), body)
    except pm.Bad as e:
        raise HTTPException(e.code, str(e))
    for e in r.get("events", []):
        event(name, e)
    return r


def scope_test(name: str, items: list[str]) -> dict:
    t = tdir(name)
    sc = scope_mod()
    ins, outs = sc.load_rules(t / "scope/in-scope.txt"), sc.load_rules(t / "scope/out-of-scope.txt")
    res = []
    for it in items[:500]:
        it = it.strip()
        if it:
            ok, why = sc.verdict(it, ins, outs)
            res.append({"item": it, "in": ok, "why": why})
    return {"stop": (ROOT / "00-hitl/STOP").exists(), "rows": res}


# ---------- hunt list (notes/attack-surface.md) ----------
HUNT_HDR = "| # | Asset / feature | Why it's interesting | Ideas to test | Status |"


def _hunt_split(txt: str):
    lines = txt.splitlines()
    try:
        i = next(k for k, l in enumerate(lines) if l.strip().startswith("| #"))
    except StopIteration:
        return lines, [], []
    j = i + 2
    while j < len(lines) and lines[j].strip().startswith("|"):
        j += 1
    return lines[:i], lines[i + 2 : j], lines[j:]


def hunt_get(name: str) -> dict:
    t = tdir(name)
    _, rows, _ = _hunt_split(read_text(t / "notes/attack-surface.md"))
    out = []
    for l in rows:
        c = [x.strip() for x in l.strip().strip("|").split("|")]
        c += [""] * (5 - len(c))
        if any(c[1:4]):
            out.append({"asset": c[1], "why": c[2], "ideas": c[3], "status": c[4] or "todo"})
    return {"rows": out}


def hunt_put(name: str, rows: list[dict]) -> dict:
    t = tdir(name)
    p = t / "notes/attack-surface.md"
    pre, _, post = _hunt_split(read_text(p))
    if not pre:
        pre = [f"# {name} attack surface / hunt list", ""]
    cell = lambda s: str(s or "").replace("|", "/").replace("\r", " ").replace("\n", " ").strip()
    keep = [r for r in rows if isinstance(r, dict) and cell(r.get("asset"))]   # number only the rows that are kept
    body = [HUNT_HDR, "|---|---|---|---|---|"] + [
        f"| {i} | {cell(r.get('asset'))} | {cell(r.get('why'))} | {cell(r.get('ideas'))} | {cell(r.get('status')) or 'todo'} |"
        for i, r in enumerate(keep, 1)]
    p.write_text("\n".join(pre + body + post) + "\n")
    event(name, f"reordered / edited the hunt list ({len(keep)} rows)")
    return {"ok": True}


# ---------- findings ----------
FIND_DIRS = {"candidates": "findings/candidates", "refuted": "findings/refuted", "validated": "findings/validated",
             "rejected": "findings/rejected", "drafts": "reports/drafts", "submitted": "reports/submitted"}


def _front(txt: str) -> dict:
    m = re.match(r"^---\n(.*?)\n---", txt, re.S)
    out = {}
    if m:
        for l in m.group(1).splitlines():
            if ":" in l:
                k, v = l.split(":", 1)
                out[k.strip()] = v.split("#", 1)[0].strip()
    return out


def findings(name: str) -> dict:
    t = tdir(name)
    cols = {}
    for col, d in FIND_DIRS.items():
        items = []
        for f in sorted((t / d).glob("*.md")):
            txt = read_text(f, 200_000)
            fm = _front(txt)
            v = re.search(r"^- Verdict:\s*(REFUTED|INCONCLUSIVE|SURVIVED)\s*$", txt, re.M)
            h = re.search(r"^# (.+)$", txt, re.M)
            items.append({"file": f.name, "rel": f"{d}/{f.name}", "path": rel_root(t / d / f.name),
                          "title": (h.group(1) if h else fm.get("title", f.stem))[:140],
                          "class": fm.get("vuln_class", ""), "severity": fm.get("severity_estimate", ""),
                          "verdict": v.group(1) if v else None, "mtime": f.stat().st_mtime})
        cols[col] = items
    return cols


def finding_move(name: str, rel: str, to: str, reason: str = "", lesson: str = "") -> dict:
    t = tdir(name)
    src = inside(t, rel)
    allowed = {("findings/candidates", "validated"), ("findings/candidates", "rejected"),
               ("findings/refuted", "validated"), ("findings/refuted", "rejected"),
               ("findings/validated", "rejected"), ("reports/drafts", "submitted")}
    srcdir = str(Path(rel).parent)
    if (srcdir, to) not in allowed or not src.is_file():
        raise HTTPException(400, f"can't move {srcdir} → {to}")
    if to == "rejected" and not reason.strip():
        raise HTTPException(422, "a rejection needs a reason (false positive / duplicate / N/A / ...)")
    dst_dir = t / FIND_DIRS[to]
    dst_dir.mkdir(parents=True, exist_ok=True)
    dst = dst_dir / src.name
    if dst.exists():
        raise HTTPException(409, f"{dst.name} already exists in {to}")
    note = f"\n\n## Human decision ({date.today()})\n- Moved to **{to}** in the HUNT terminal\n"
    if reason.strip():
        note += f"- Reason: {reason.strip()}\n"
    src.write_text(read_text(src, 5_000_000).rstrip("\n") + note)
    src.rename(dst)
    lesson_path = None
    if lesson.strip():
        ld = ROOT / "60-knowledge/lessons-learned"
        ld.mkdir(parents=True, exist_ok=True)
        lp = ld / f"{date.today():%Y%m%d}_{name}_{re.sub(r'[^a-z0-9-]+', '-', src.stem.lower())[:50]}.md"
        lp.write_text(f"# Lesson: {src.stem} ({name})\n\n- Date: {date.today()}\n- Outcome: {to}\n- Reason: {reason.strip()}\n\n{lesson.strip()}\n")
        lesson_path = rel_root(lp)
    _ledger_outcome(src.name, to)
    event(name, f"moved {src.name} → {to}" + (f" ({reason.strip()[:80]})" if reason.strip() else ""))
    return {"ok": True, "to": rel_root(dst), "lesson": lesson_path}


def _ledger_outcome(fname: str, to: str) -> None:
    """Record the human's outcome in 40-agents/validator-ledger.csv for this finding. A later decision
    (validated, then rejected) replaces the earlier one; anything else already written by hand is kept."""
    import csv
    led = ROOT / "40-agents/validator-ledger.csv"
    if not led.exists() or to not in ("validated", "rejected"):
        return
    with open(led, newline="") as f:
        rows = list(csv.reader(f))
    if not rows or "human_outcome" not in rows[0] or "finding_file" not in rows[0]:
        return
    fi, hi = rows[0].index("finding_file"), rows[0].index("human_outcome")
    changed = False
    for r in rows[1:]:
        if len(r) > max(fi, hi) and Path(r[fi].strip()).name == fname and r[hi].strip() in ("", "validated", "rejected") \
                and r[hi].strip() != to:
            r[hi] = to
            changed = True
    if changed:
        with open(led, "w", newline="") as f:
            csv.writer(f).writerows(rows)
