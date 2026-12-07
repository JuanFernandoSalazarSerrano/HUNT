"""Whitelisted job runner: pipelines, Claude agents, req. One job per target at a time. Live output over SSE."""
from __future__ import annotations

import asyncio
import json
import os
import re
import signal
import time
import uuid
from collections import deque
from dataclasses import dataclass, field
from pathlib import Path

from fastapi import HTTPException

from . import pipesio
from .paths import ROOT, STOP, TARGETS, tdir
from .sessions import event

PIPE_DIR = ROOT / "30-automation/pipelines"
TUNABLES = {"PROBE_PORTS": r"^[0-9,\-]{1,200}$", "KATANA_DEPTH": r"^[1-5]$", "MAX_JS": r"^[0-9]{1,5}$",
            "DNS_RATE": r"^[0-9]{1,4}$", "STEP_TIMEOUT": r"^[0-9]{2,5}$", "PERMUTE_MAX": r"^[0-9]{1,7}$",
            "FUZZ_WORDLIST": r"^[A-Za-z0-9_./+-]{1,300}$", "FUZZ_MAX_HOSTS": r"^[0-9]{1,3}$"}


@dataclass
class Job:
    id: str
    target: str
    kind: str               # pipeline | agent
    label: str
    argv: list[str]
    env: dict
    started: float = field(default_factory=time.time)
    ended: float | None = None
    rc: int | None = None
    proc: asyncio.subprocess.Process | None = None
    lines: deque = field(default_factory=lambda: deque(maxlen=5000))
    seq: int = 0
    meta: dict = field(default_factory=dict)
    waiters: list = field(default_factory=list)

    def public(self) -> dict:
        return {"id": self.id, "target": self.target, "kind": self.kind, "label": self.label,
                "started": self.started, "ended": self.ended, "rc": self.rc, "running": self.ended is None,
                "lines": self.seq, "meta": self.meta, "cmd": " ".join(self.argv[:3]) + (" …" if len(self.argv) > 3 else ""),
                "group": self.meta.get("group", "")}


JOBS: dict[str, Job] = {}


def running_for(target: str) -> Job | None:
    return next((j for j in JOBS.values() if j.target == target and j.ended is None), None)


def emit(job: Job, line: str) -> None:
    job.seq += 1
    job.lines.append((job.seq, line))
    for w in job.waiters:
        w.set()


async def _tail_pipeline_logs(job: Job, t: Path) -> None:
    """Pipelines print only their summary; the step-by-step progress is in logs/pipeline_<name>_<ts>.log."""
    pos: dict[Path, int] = {}
    while True:   # cancelled by _run once the process has exited
        for f in t.glob("logs/pipeline_*.log"):
            try:
                st = f.stat()
            except OSError:
                continue
            if st.st_mtime < job.started - 2:
                continue
            p = pos.get(f, 0)
            if st.st_size > p:
                with open(f, "rb") as fh:
                    fh.seek(p)
                    chunk = fh.read(st.st_size - p)
                pos[f] = st.st_size
                for l in chunk.decode(errors="replace").splitlines():
                    if l.startswith(">>>"):
                        emit(job, "▶ " + l[4:])
                    elif l.strip():
                        emit(job, "  " + l[:400])
        await asyncio.sleep(1.0)


def _fmt_stream_json(line: str, job: Job) -> list[str]:
    """Turn `claude -p --output-format stream-json` events into readable lines; record cost.
    Never raises: an odd line is shown as-is (raising here would stop reading the agent's output)."""
    try:
        e = json.loads(line)
    except ValueError:
        return [line]
    if not isinstance(e, dict):
        return [line]
    try:
        return _fmt_event(e, job)
    except Exception:  # noqa: BLE001
        return [line[:2000]]


# a line that starts with it, so an agent quoting a target's "you have reached your request limit" mid-sentence doesn't count
LIMIT_RE = re.compile(r"(?i)^(?:you've|you have) (?:hit|reached) your [^\n]{0,60}limit|^claude(?: ai)? usage limit reached|"
                      r"^(?:you're|you are) out of (?:extra )?usage")


def limit_line(text: str) -> str | None:
    """Claude Code's words when the human's plan ran out ("You've hit your 5-hour limit · resets 7:20pm (…)"): kept as
    meta.limit, so the run shows as stopped by the limit, with AGNT's Continue, not as an ordinary failure."""
    return next((l.strip()[:200] for l in text.splitlines() if LIMIT_RE.search(l.strip())), None)


def _note_limit(text: str, job: Job) -> None:
    if "limit" not in job.meta and (l := limit_line(text)):
        job.meta["limit"] = l


def _fmt_event(e: dict, job: Job) -> list[str]:
    out = []
    t = e.get("type")
    if t == "assistant":
        for c in (e.get("message") or {}).get("content") or []:
            if not isinstance(c, dict):
                continue
            if c.get("type") == "text" and c.get("text", "").strip():
                _note_limit(c["text"], job)
                out += c["text"].rstrip().splitlines()
            elif c.get("type") == "tool_use":
                inp = c.get("input") if isinstance(c.get("input"), dict) else {}
                s = inp.get("command") or inp.get("file_path") or inp.get("pattern") or inp.get("description") or ""
                out.append(f"→ {c.get('name')}: {str(s)[:200]}")
    elif t == "result":
        cost = e.get("total_cost_usd")
        cost = cost if isinstance(cost, (int, float)) else None
        job.meta.update(cost_usd=cost, turns=e.get("num_turns"), usage=e.get("usage"), result_subtype=e.get("subtype"))
        out.append(f"■ result: {e.get('subtype')} · turns {e.get('num_turns')} · ${cost or 0:.4f}")
        if e.get("result"):
            _note_limit(str(e["result"]), job)
            out += ["", *str(e["result"]).splitlines()]
        if isinstance(e.get("permission_denials"), list):
            out += _refusals(e["permission_denials"], job)
    elif t == "user":
        content = (e.get("message") or {}).get("content")
        for c in content if isinstance(content, list) else []:
            if not isinstance(c, dict) or c.get("type") != "tool_result" or c.get("is_error") is not True:
                continue
            txt = c.get("content")
            if isinstance(txt, list):
                txt = " ".join(x.get("text", "") for x in txt if isinstance(x, dict) and isinstance(x.get("text"), str))
            if is_refusal(txt if isinstance(txt, str) else ""):
                out.append("  ✗ refused: you said no, nobody answered in time, or a locked file")
    elif t == "system" and e.get("subtype") == "init":
        if e.get("session_id"):
            job.meta["session_id"] = str(e["session_id"])     # AGNT → Continue resumes this conversation
        out.append(f"■ claude session {str(e.get('session_id') or '')[:8]} · model {e.get('model', '?')}")
    return out


REFUSED = ("requires approval", "require approval", "has been denied", "denied by your permission settings",
           "requested permissions")


def is_refusal(text: str) -> bool:
    """Claude Code's words when a permission rule (or the lack of one) stopped a tool call."""
    return any(k in text for k in REFUSED)


def _refusals(d: list, job: Job) -> list[str]:
    """The result event's permission_denials → meta.refused (deduplicated, capped) + the lines that say so."""
    lst = list(job.meta.get("refused") or [])
    for x in d:
        if not isinstance(x, dict):
            continue
        tid = str(x.get("tool_use_id") or "")
        if tid and any(y.get("id") == tid for y in lst):
            continue
        if len(lst) >= 50:
            break
        inp = x.get("tool_input") if isinstance(x.get("tool_input"), dict) else {}
        what = next((str(inp[k]) for k in ("command", "file_path", "path", "url", "pattern") if inp.get(k)), "")
        lst.append({"id": tid, "tool": str(x.get("tool_name") or ""), "what": what[:300]})
    if not lst:
        return []
    n = len(lst)
    out = ["", f"■ {n} {'command was' if n == 1 else 'commands were'} refused (you said no, nobody answered in time, or a locked file), "
               "so the result is incomplete, not \"nothing found\"."]
    out += [f"  ✗ {x['tool']}: {x['what']}" for x in lst[:12]]
    if n > 12:
        out.append(f"  … and {n - 12} more (AGNT lists them all)")
    out.append("  Allow what's safe in AGNT → Permissions, then run the agent again.")
    job.meta["refused"] = lst
    return out


async def _run(job: Job) -> None:
    t = TARGETS / job.target
    env = {**os.environ, **job.env}
    if job.kind == "agent":   # a nested Claude Code env (terminal started from inside Claude Code) confuses `claude -p`
        for k in [k for k in env if k == "CLAUDECODE" or k.startswith("CLAUDE_CODE_")]:
            env.pop(k)
        # permbridge.py (the live permission asks) tells HUNT which job is asking; the MCP call waits for the human
        env.update({"HUNT_JOB": job.id, "HUNT_TARGET": job.target, "MCP_TOOL_TIMEOUT": "3700000"})
    tail = None
    try:
        job.proc = await asyncio.create_subprocess_exec(
            *job.argv, cwd=str(ROOT), env=env, stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.STDOUT, start_new_session=True,
            limit=32 * 1024 * 1024)
        emit(job, f"■ started {job.label} (pid {job.proc.pid})")
        if job.kind == "pipeline":
            tail = asyncio.create_task(_tail_pipeline_logs(job, t))
        assert job.proc.stdout
        async for raw in job.proc.stdout:
            line = raw.decode(errors="replace").rstrip("\n")
            for l in (_fmt_stream_json(line, job) if job.kind == "agent" else [line]):
                emit(job, l)
        job.rc = await job.proc.wait()
    except Exception as e:  # noqa: BLE001
        emit(job, f"■ failed to run: {e}")
        job.rc = -1
        if job.proc and job.proc.returncode is None:   # don't leave an untracked process behind
            _signal_tree(job.proc.pid, signal.SIGKILL)
    if tail:                 # one more pass over the step log, then stop tailing
        await asyncio.sleep(1.2)
        tail.cancel()
    end = time.time()
    meaning = {0: "ok", 2: "refused (see summary)", 3: "STOP active: halted", 124: "timed out", -15: "killed",
               -9: "killed"}.get(job.rc, "")
    if job.meta.get("limit"):
        emit(job, f"■ stopped by your usage limit ({job.meta['limit']}). Once it resets, press Continue in AGNT: the agent "
                  "resumes this same conversation and looks at the current state first.")
    emit(job, f"■ finished rc={job.rc} {meaning} · {int(end - job.started)}s")
    # only now: a viewer's stream closes once the job has ended AND it has every line, the last one included
    job.ended = end
    rec = {**job.public(), "argv": job.argv}
    rec.pop("running", None)
    try:
        with open(t / "logs/terminal-jobs.jsonl", "a") as f:
            f.write(json.dumps(rec) + "\n")
        with open(t / f"logs/terminal-job_{time.strftime('%Y%m%d-%H%M%S', time.localtime(job.started))}_{re.sub(r'[^a-z0-9-]', '-', job.label.lower())[:40]}.log", "w") as f:
            f.write("\n".join(l for _, l in job.lines) + "\n")
    except OSError:
        pass
    refused = len(job.meta.get("refused") or [])
    event(job.target, f"{job.kind} {job.label} finished rc={job.rc}"
          + (f" (${job.meta['cost_usd']:.3f})" if isinstance(job.meta.get("cost_usd"), (int, float)) else "")
          + (f" · {refused} refused" if refused else "") + (" · usage limit" if job.meta.get("limit") else ""))


def start(target: str, kind: str, label: str, argv: list[str], env: dict | None = None, meta: dict | None = None) -> Job:
    tdir(target)
    if STOP.exists():
        raise HTTPException(423, "00-hitl/STOP exists: active work is halted. Release STOP first.")
    # meta "group" + "parallel": up to that many jobs of the group together, never next to another kind of job
    group = (meta or {}).get("group", "")
    busy = [j for j in JOBS.values() if j.target == target and j.ended is None]
    if (j := next((j for j in busy if not group or j.meta.get("group", "") != group), None)):
        if not group or not j.meta.get("group"):
            raise HTTPException(409, f"'{j.label}' is still running on {target} (one job per target; only hunters run side by side)")
        raise HTTPException(409, f"'{j.label}' is still running on {target}: {group}s run side by side, but not next to other jobs")
    if group and len(busy) >= max(1, int((meta or {}).get("parallel", 1))):
        raise HTTPException(409, f"{len(busy)} {group}s are already running on {target} (max_hunters in 80-terminal/config.json)")
    job = Job(id=uuid.uuid4().hex[:10], target=target, kind=kind, label=label, argv=argv, env=env or {}, meta=meta or {})
    loop = asyncio.get_running_loop()      # raises before registering if called outside the event loop
    JOBS[job.id] = job
    loop.create_task(_run(job))
    old = sorted((j for j in JOBS.values() if j.ended), key=lambda j: j.ended)[:-40]
    for o in old:
        JOBS.pop(o.id, None)
    return job


def start_pipeline(target: str, name: str, flags: list[str], tunables: dict) -> Job:
    allowed = pipesio.runnable(name)["flags"]   # listed in pipelines.conf, valid, and its script exists
    bad = [f for f in flags if f not in allowed]
    if bad:
        raise HTTPException(400, f"flags not allowed for {name}: {bad}")
    env = {}
    for k, v in (tunables or {}).items():
        v = str(v).strip()
        if not v:
            continue
        if k not in TUNABLES or not re.match(TUNABLES[k], v):
            raise HTTPException(400, f"bad tunable {k}={v!r}")
        env[k] = v
    argv = ["bash", str(PIPE_DIR / f"{name}.sh"), target, *flags]
    label = " ".join([name, *flags])
    return start(target, "pipeline", label, argv, env)


def _descendants(pid: int) -> list[int]:
    """All child processes, recursively. Needed because `timeout` (used by the pipelines) moves its child
    into a new process group, so killing our group alone would leave nuclei/httpx running."""
    kids: dict[int, list[int]] = {}
    for d in Path("/proc").iterdir():
        if d.name.isdigit():
            try:
                stat = (d / "stat").read_text()
                ppid = int(stat.rsplit(")", 1)[1].split()[1])
            except (OSError, ValueError, IndexError):
                continue
            kids.setdefault(ppid, []).append(int(d.name))
    out, todo = [], [pid]
    while todo:
        p = todo.pop()
        for c in kids.get(p, []):
            out.append(c)
            todo.append(c)
    return out


def _signal_tree(pid: int, sig: int) -> None:
    for p in [pid, *_descendants(pid)]:
        try:
            os.kill(p, sig)
        except (ProcessLookupError, PermissionError):
            pass


async def _reap(job: Job, grace: float = 5.0) -> None:
    await asyncio.sleep(grace)
    if job.ended is None and job.proc:
        emit(job, "■ still alive after SIGTERM: SIGKILL")
        _signal_tree(job.proc.pid, signal.SIGKILL)


def _terminate(job: Job, why: str) -> None:
    pids = _descendants(job.proc.pid)
    _signal_tree(job.proc.pid, signal.SIGTERM)
    emit(job, f"■ {why}: SIGTERM to {1 + len(pids)} process(es)")
    asyncio.get_running_loop().create_task(_reap(job))


def kill(job_id: str) -> dict:
    j = JOBS.get(job_id)
    if not j or j.ended or not j.proc:
        raise HTTPException(404, "no running job with that id")
    _terminate(j, "kill requested")
    return {"ok": True}


def kill_all() -> int:
    n = 0
    for j in JOBS.values():
        if j.ended is None and j.proc:
            _terminate(j, "STOP pressed")
            n += 1
    return n


def listing(target: str | None = None) -> list[dict]:
    js = sorted(JOBS.values(), key=lambda j: j.started, reverse=True)
    return [j.public() for j in js if not target or j.target == target]


async def stream(job_id: str, since: int = 0):
    j = JOBS.get(job_id)
    if not j:
        yield f"event: gone\ndata: {{}}\n\n"
        return
    ev = asyncio.Event()
    j.waiters.append(ev)
    try:
        last = since
        while True:
            batch = [(s, l) for s, l in list(j.lines) if s > last]
            for s, l in batch:
                yield f"id: {s}\ndata: {json.dumps(l)}\n\n"
                last = s
            if j.ended is not None and not batch:
                yield f"event: end\ndata: {json.dumps(j.public())}\n\n"
                return
            ev.clear()
            try:
                await asyncio.wait_for(ev.wait(), timeout=15)
            except asyncio.TimeoutError:
                yield ": ping\n\n"
    finally:
        j.waiters.remove(ev)
