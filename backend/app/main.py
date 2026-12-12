"""HUNT terminal backend. Local only: 127.0.0.1, per-launch token, Host + Origin checks."""
from __future__ import annotations

import asyncio
import hashlib
import os
import secrets
import subprocess
import time
from pathlib import Path

from fastapi import FastAPI, HTTPException, Request
from fastapi.responses import FileResponse, HTMLResponse, JSONResponse, StreamingResponse
from pydantic import BaseModel

from . import agents, askio, data, helmio, hitl, jobs, pipesio, sessions, teachio
from .paths import HITL, ROOT, STOP, TARGETS, TERM, abc_mod, rel_root, tdir
from .programfile import Wizard, render

PORT = int(os.environ.get("HUNT_PORT", "7777"))
DEV = os.environ.get("HUNT_DEV") == "1"
TOKEN = secrets.token_urlsafe(32)
DIST = TERM / "frontend/dist"
RUN = TERM / ".run"
RUN.mkdir(exist_ok=True)
_tok = RUN / "token"
fd = os.open(_tok, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
with os.fdopen(fd, "w") as f:
    f.write(TOKEN)

HOSTS = {f"127.0.0.1:{PORT}", f"localhost:{PORT}"} | ({"127.0.0.1:5173", "localhost:5173"} if DEV else set())
ORIGINS = {f"http://{h}" for h in HOSTS}

app = FastAPI(title="HUNT terminal", docs_url=None, redoc_url=None, openapi_url=None)


@app.middleware("http")
async def guard(request: Request, call_next):
    # DNS rebinding: a target page re-pointing its domain at 127.0.0.1 still sends its own Host header
    if request.headers.get("host", "") not in HOSTS:
        return JSONResponse({"detail": "bad host"}, 403)
    origin = request.headers.get("origin")
    if origin and origin not in ORIGINS:
        return JSONResponse({"detail": "cross-origin request refused"}, 403)
    if request.url.path.startswith("/api/"):
        tok = request.headers.get("x-hunt-token") or (request.query_params.get("token") if request.method == "GET" else None)
        if not tok or not secrets.compare_digest(tok, TOKEN):
            return JSONResponse({"detail": "missing or bad token"}, 403)
    resp = await call_next(request)
    resp.headers["X-Frame-Options"] = "DENY"
    resp.headers["Referrer-Policy"] = "no-referrer"
    resp.headers["X-Content-Type-Options"] = "nosniff"
    return resp


# ---------------- global ----------------
@app.get("/api/state")
def state():
    abc = abc_mod()
    pend = abc.files(abc.PENDING)
    run = [j for j in jobs.listing() if j["running"]]
    blocked = 0
    for d in TARGETS.iterdir() if TARGETS.is_dir() else []:
        if d.is_dir() and d.name != "_template":
            blocked += sessions._count(d / "logs/blocks.jsonl")
    hf = HITL / "HELM.md"
    helm = hf.is_file() and bool(hf.read_text(errors="replace").strip())
    return {"time": time.time(), "stop": STOP.exists(), "pending": len(pend), "running": run, "blocks": blocked,
            "root": str(ROOT), "helm": helm, "proxies_up": None}   # PRXY runs in the HUNT window only


class StopBody(BaseModel):
    on: bool


@app.post("/api/stop")
async def stop(b: StopBody):
    killed = 0
    if b.on:
        STOP.write_text(f"STOP pressed in the HUNT terminal at {time.strftime('%Y-%m-%d %H:%M:%S')}\n")
        killed = jobs.kill_all()
    elif STOP.exists():
        STOP.unlink()
    return {"stop": STOP.exists(), "killed": killed}


@app.get("/api/brief")
def brief(target: str | None = None):
    r = subprocess.run([str(ROOT / "30-automation/scripts/abc.py"), *([target] if target else [])],
                       capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)
    return {"text": r.stdout}


@app.get("/api/events")
async def events(request: Request):
    """Every 2s: a fingerprint of the files that matter. The frontend refetches whatever changed."""
    def fp() -> dict:
        def sig(*paths: Path) -> str:
            h = hashlib.md5()
            for p in paths:
                try:
                    if p.is_dir():
                        for c in sorted(p.iterdir()):
                            st = c.stat()
                            h.update(f"{c.name}{st.st_mtime_ns}{st.st_size}".encode())
                    else:
                        st = p.stat()
                        h.update(f"{p}{st.st_mtime_ns}{st.st_size}".encode())
                except OSError:
                    h.update(b"-")
            return h.hexdigest()[:10]
        out = {"global": sig(HITL / "pending", HITL / "approved", HITL / "rejected", STOP, TARGETS, HITL / "HELM.md", pipesio.FILE)
                         + str(sum(1 for j in jobs.JOBS.values() if j.ended is None)),
               "@ask": sig(TERM / ".run/ask/thread.json"), "@manual": sig(TERM / "docs/manual/index.html")}   # '@': never a session name
        for d in TARGETS.iterdir() if TARGETS.is_dir() else []:
            if d.is_dir() and d.name != "_template":
                out[d.name] = sig(d, d / "logs", d / "recon/http", d / "recon/subdomains", d / "recon/js", d / "scans",
                                  d / "notes", d / "scope", *(d / x for x in data.FIND_DIRS.values()))
        return out

    async def gen():
        last: dict = {}
        while not await request.is_disconnected():
            cur = await asyncio.to_thread(fp)
            changed = [k for k in cur if cur[k] != last.get(k)] + [k for k in last if k not in cur]
            if changed:
                yield f"data: {__import__('json').dumps(changed)}\n\n"
                last = cur
            else:
                yield ": ping\n\n"
            await asyncio.sleep(2)

    return StreamingResponse(gen(), media_type="text/event-stream", headers={"Cache-Control": "no-cache"})


# ---------------- sessions ----------------
@app.get("/api/sessions")
def list_sessions():
    return sessions.list_sessions()


@app.get("/api/tape")
def tape():
    return sessions.tape()


@app.get("/api/programs")
def programs(q: str = ""):
    return sessions.programs(q)


@app.post("/api/sessions/preview")
def preview(w: Wizard):
    from .programfile import errors
    return {"program": render(w), "errors": errors(w)}


@app.post("/api/sessions")
def create(w: Wizard):
    return sessions.create(w)


class FreeroamBody(BaseModel):
    name: str
    targets: list[str] = []


@app.post("/api/sessions/freeroam")
def create_freeroam(b: FreeroamBody):
    return sessions.create_freeroam(b.name, b.targets)


@app.post("/api/sessions/{t}/adopt")
def adopt(t: str):
    return sessions.adopt(t)


@app.post("/api/sessions/{t}/open")
def open_s(t: str):
    return sessions.open_sitting(t)


@app.post("/api/sessions/{t}/close")
def close_s(t: str):
    return sessions.close_sitting(t)


@app.get("/api/sessions/{t}/verify")
def verify(t: str):
    return sessions.verify(t)


@app.get("/api/sessions/{t}/summary")
def summary(t: str):
    p = tdir(t) / "SUMMARY.md"
    return {"text": p.read_text(errors="replace") if p.exists() else ""}


# ---------------- data ----------------
@app.get("/api/sessions/{t}/hosts")
def hosts(t: str):
    return data.hosts(t)


@app.get("/api/sessions/{t}/list/{kind}")
def text_list(t: str, kind: str, q: str = "", limit: int = 5000):
    return data.text_list(t, kind, q, min(limit, 50000))


@app.get("/api/sessions/{t}/scans")
def scans(t: str):
    return data.scans(t)


@app.get("/api/sessions/{t}/logs/{kind}")
def logs(t: str, kind: str, n: int = 400):
    return data.logs(t, kind, min(n, 5000))


@app.get("/api/sessions/{t}/file")
def file(t: str, path: str):
    return data.file(t, path)


@app.get("/api/sessions/{t}/scope")
def scope_get(t: str):
    return data.scope_get(t)


class TextBody(BaseModel):
    text: str


@app.put("/api/sessions/{t}/scope/{which}")
def scope_put(t: str, which: str, b: TextBody):
    return data.scope_put(t, which, b.text)


@app.get("/api/sessions/{t}/program")
def program_get(t: str):
    return data.program_get(t)


@app.put("/api/sessions/{t}/program")
def program_put(t: str, b: dict):
    return data.program_put(t, b)


class ItemsBody(BaseModel):
    items: list[str]


# ---------------- HELM: the human's steering text ----------------
@app.get("/api/helm")
def helm_get(target: str | None = None):
    return helmio.get(target)


@app.get("/api/helm/history")
def helm_history(scope: str, name: str, target: str | None = None):
    return helmio.history(scope, target, name)


class HelmBody(BaseModel):
    scope: str
    target: str | None = None
    text: str


@app.put("/api/helm")
def helm_put(b: HelmBody):
    return helmio.put(b.scope, b.target, b.text)


# ---------------- pipelines.conf: the pipelines you list ----------------
@app.get("/api/pipelines")
def pipelines_get():
    return pipesio.listing()


@app.put("/api/pipelines")
def pipelines_put(b: TextBody):
    return pipesio.put(b.text)


class IntelBody(BaseModel):
    q: str


@app.post("/api/intel")
def intel(b: IntelBody):
    return pipesio.intel(b.q)


@app.get("/api/sessions/{t}/wordlists")
def wordlists(t: str):
    return pipesio.wordlists(t)


# ---------------- ASK: the manual (free) and Claude's answers ----------------
@app.get("/api/ask")
def ask_state():
    return askio.state()


@app.get("/api/ask/info")
def ask_info():
    return askio.info()


@app.get("/api/ask/find")
def ask_find(q: str = ""):
    return askio.find(q)


@app.get("/api/ask/section")
def ask_section(id: str = ""):
    return askio.show(id)


@app.post("/api/ask")
def ask_start(b: IntelBody):
    return askio.start(b.q)


@app.post("/api/ask/stop")
def ask_stop():
    return askio.stop()


@app.post("/api/ask/new")
def ask_new():
    return askio.new()


# ---------------- AGNT's teacher: a read-only agent you talk to about one session ----------------
@app.get("/api/sessions/{t}/teacher")
def teacher_state(t: str):
    return teachio.state(t)


@app.get("/api/sessions/{t}/teacher/info")
def teacher_info(t: str):
    return teachio.info(t)


@app.post("/api/sessions/{t}/teacher")
def teacher_start(t: str, b: IntelBody):
    return teachio.start(t, b.q)


@app.post("/api/sessions/{t}/teacher/stop")
def teacher_stop(t: str):
    return teachio.stop(t)


@app.post("/api/sessions/{t}/teacher/new")
def teacher_new(t: str):
    return teachio.new(t)


# ---------------- PRXY: only in the HUNT window ----------------
PRXY_WHY = ("PRXY runs in the HUNT window (hunt). This browser version (hunt --old) can't start, stop or watch "
            "proxies. Start them by hand: 10-tools/06-proxy/**/run.sh, 10-tools/07-oob-callbacks/**/run.sh.")


@app.get("/api/proxies")
def proxies_get():
    return {"available": False, "why": PRXY_WHY, "stop": STOP.exists(), "proxies": [], "apps": [], "events": []}


@app.post("/api/proxies/{what}")
def proxies_post(what: str):
    raise HTTPException(501, PRXY_WHY)


@app.post("/api/sessions/{t}/scope/test")
def scope_test(t: str, b: ItemsBody):
    return data.scope_test(t, b.items)


@app.get("/api/sessions/{t}/hunt")
def hunt_get(t: str):
    return data.hunt_get(t)


class HuntBody(BaseModel):
    rows: list[dict]


@app.put("/api/sessions/{t}/hunt")
def hunt_put(t: str, b: HuntBody):
    return data.hunt_put(t, b.rows)


@app.get("/api/sessions/{t}/findings")
def findings(t: str):
    return data.findings(t)


class MoveBody(BaseModel):
    rel: str
    to: str
    reason: str = ""
    lesson: str = ""


@app.post("/api/sessions/{t}/findings/move")
def finding_move(t: str, b: MoveBody):
    return data.finding_move(t, b.rel, b.to, b.reason, b.lesson)


@app.get("/api/sessions/{t}/journal")
def journal(t: str):
    p = tdir(t) / "notes/journal.md"
    return {"text": p.read_text(errors="replace") if p.exists() else ""}


class JournalBody(BaseModel):
    text: str
    who: str = ""


@app.post("/api/sessions/{t}/journal")
def journal_add(t: str, b: JournalBody):
    # "teacher": an answer the human saved from AGNT's teacher (the heading says so); anything else is theirs
    sessions.journal_add(t, b.text, "teacher answer, saved by you" if b.who == "teacher" else "human")
    return {"ok": True}


class SketchBody(BaseModel):
    png: str  # data:image/png;base64,...


@app.post("/api/sessions/{t}/sketch")
def sketch_save(t: str, b: SketchBody):
    """PAINT: store a sketch as notes/sketches/sketch_<YYYYMMDD-HHMMSS>.png inside the session."""
    import base64
    import binascii
    head, _, payload = b.png.partition(",")
    if head != "data:image/png;base64" or len(payload) > 12_000_000:
        raise HTTPException(400, "expected a PNG data URL under 9 MB")
    try:
        raw = base64.b64decode(payload, validate=True)
    except binascii.Error:
        raise HTTPException(400, "bad base64")
    if not raw.startswith(b"\x89PNG\r\n\x1a\n"):
        raise HTTPException(400, "not a PNG")
    d = tdir(t) / "notes/sketches"
    d.mkdir(parents=True, exist_ok=True)
    p = d / f"sketch_{time.strftime('%Y%m%d-%H%M%S')}.png"
    p.write_bytes(raw)
    sessions.event(t, f"saved sketch {p.name}")
    return {"path": rel_root(p)}


# ---------------- HITL ----------------
@app.get("/api/hitl")
def hitl_list(target: str | None = None):
    return hitl.list_all(target)


@app.get("/api/hitl/{box}/{name}")
def hitl_get(box: str, name: str):
    return hitl.get(box, name)


class DecideBody(BaseModel):
    name: str
    decision: str
    conditions: str = ""
    expires_h: int = 24
    reason: str = ""
    replace: bool = False


@app.post("/api/hitl/decide")
def hitl_decide(b: DecideBody):
    return hitl.decide(b.name, b.decision, b.conditions, b.expires_h, b.reason, b.replace)


# ---------------- jobs ----------------
class PipeBody(BaseModel):
    name: str
    flags: list[str] = []
    tunables: dict = {}


@app.post("/api/sessions/{t}/run")
async def run_pipeline(t: str, b: PipeBody):
    return jobs.start_pipeline(t, b.name, b.flags, b.tunables).public()


@app.get("/api/jobs")
def job_list(target: str | None = None):
    return jobs.listing(target)


@app.post("/api/jobs/{jid}/kill")
async def job_kill(jid: str):
    return jobs.kill(jid)


@app.get("/api/jobs/{jid}/stream")
async def job_stream(request: Request, jid: str, since: int = 0):
    # EventSource reconnects send Last-Event-ID: resume there instead of replaying (and duplicating) every line
    last = request.headers.get("last-event-id", "")
    if last.isdigit():
        since = max(since, int(last))
    return StreamingResponse(jobs.stream(jid, since), media_type="text/event-stream", headers={"Cache-Control": "no-cache"})


# ---------------- agents ----------------
@app.get("/api/sessions/{t}/agents")
def agent_opts(t: str):
    return agents.options(t)


class AgentBody(BaseModel):
    agent: str = ""
    resume: str = ""      # a finished agent run's job id: Continue it (resume its conversation) instead of a new launch
    cls: str = ""
    text: str = ""
    file: str = ""
    asset: str = ""
    confirm: bool = False
    dry_run: bool = False


@app.post("/api/sessions/{t}/agents")
async def agent_launch(t: str, b: AgentBody):
    if b.resume:
        return agents.resume(t, b.resume, b.confirm, b.dry_run)
    return agents.launch(t, b.agent, b.cls, b.file, b.asset, b.confirm, b.dry_run, b.text)


@app.get("/api/agents/asks")
def agent_asks():
    return agents.asks()


@app.post("/api/agents/asks/{rid}")
def agent_answer(rid: str, body: dict):
    return agents.answer(rid, body)


@app.get("/api/agents/permissions")
def agent_perms():
    return agents.permissions()


@app.put("/api/agents/permissions")
def agent_perms_put(body: dict):
    return agents.permissions_put(body)


# ---------------- req (single request) ----------------
class ReqBody(BaseModel):
    url: str
    method: str = "GET"
    headers: list[str] = []
    data: str = ""
    approval: str = ""
    save: bool = False


SAFE_METHODS = {"GET", "HEAD", "OPTIONS"}


@app.post("/api/sessions/{t}/req")
async def req_send(t: str, b: ReqBody):
    tdir(t)
    if STOP.exists():
        raise HTTPException(423, "STOP is active")
    m = b.method.upper()
    if not m.isalpha() or len(m) > 10:
        raise HTTPException(400, "bad method")
    if not b.url.lower().startswith(("http://", "https://")):   # also stops a "-…" value being read as a req option
        raise HTTPException(400, "the URL must start with http:// or https://")
    argv = [str(ROOT / "10-tools/bin/req"), t, b.url, "-X", m, "-i", "--agent", "human:terminal"]
    for h in b.headers:
        if h.strip():
            argv += ["-H", h.strip()]
    if m not in SAFE_METHODS or b.data:
        if not b.approval:
            raise HTTPException(422, f"{m} with a body is T2: pick an approval from 00-hitl/approved/ or HELM")
        if b.approval == "HELM":
            # req checks that a HELM approval line names the host (and every redirect hop) and applies its rate
            argv += ["--tier", "T2", "--approval", "HELM"]
        else:
            ap = (HITL / "approved" / Path(b.approval).name)
            if not ap.is_file():
                raise HTTPException(400, "approval file not found in 00-hitl/approved/")
            info = hitl._item("approved", ap)
            if info["target"] != t:
                raise HTTPException(403, f"that approval is for {info['target']}, not {t}")
            if info["expired"]:
                raise HTTPException(403, f"that approval expired ({info['expires_h']}h): ask again")
            argv += ["--tier", "T2", "--approval", rel_root(ap)]
        if b.data:
            argv += ["-d", b.data]
    if b.save:
        argv.append("--save")
    proc = await asyncio.create_subprocess_exec(*argv, cwd=str(ROOT), stdin=asyncio.subprocess.DEVNULL,
                                                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
    try:
        out, err = await asyncio.wait_for(proc.communicate(), timeout=120)
    except asyncio.TimeoutError:
        proc.kill()
        raise HTTPException(504, "req timed out")
    meaning = {0: "response", 1: "OUT OF SCOPE: nothing sent", 2: "error", 3: "STOP active", 4: "BLOCKED by anti-bot", 5: "network error"}
    return {"rc": proc.returncode, "meaning": meaning.get(proc.returncode, "?"),
            "stderr": err.decode(errors="replace")[-4000:], "body": out[:400_000].decode(errors="replace"),
            "truncated": len(out) > 400_000}


# ---------------- frontend ----------------
def _index() -> HTMLResponse:
    idx = DIST / "index.html"
    if not idx.exists():
        return HTMLResponse("<pre style='color:#ffb000;background:#000;padding:2em'>Frontend not built.\n"
                            "Run: 80-terminal/run.sh   (it builds it)</pre>")
    html = idx.read_text().replace("</head>", f"<script>window.HUNT_TOKEN={TOKEN!r};</script></head>", 1)
    return HTMLResponse(html, headers={"Cache-Control": "no-store"})


@app.get("/")
def root():
    return _index()


@app.get("/{path:path}")
def static(path: str):
    if path.startswith("api/"):
        raise HTTPException(404)
    p = (DIST / path).resolve()
    if DIST.resolve() in p.parents and p.is_file():
        return FileResponse(p)
    return _index()
