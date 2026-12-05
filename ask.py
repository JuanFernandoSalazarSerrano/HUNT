#!/usr/bin/env python3
"""ask.py: HUNT's ASK tab. Search the manual for free, or ask Claude with the manual as its only context.

  ask.py find <words> [--json]     manual sections that match, best first            (free, no AI, nothing sent)
  ask.py show <section-id> [--json] one section's text                                (free)
  ask.py "<question>"               ask Claude, the answer streams to the terminal     (your Claude Code login: tokens)
  ask.py info                       JSON: is claude found, model, effort, manual size
  ask.py state                      JSON: the window's current conversation
  ask.py start < question           the window's Ask button: answers in the background into .run/ask/thread.json
  ask.py stop | new                 stop the answer being written | archive the conversation and start a new one

Claude gets no tools at all (no files, no shell, no web, no MCP): only the manual, the conversation and your
question. It runs outside the workspace so no CLAUDE.md, HELM or target file reaches it. Model and effort come
from config.json (ask_model, ask_effort, ask_history_turns); claude_bin is shared with AGNT.
"""
from __future__ import annotations

import fcntl
import json
import math
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from collections import Counter
from html.parser import HTMLParser
from pathlib import Path

HERE = Path(__file__).resolve().parent                      # 80-terminal/
MANUAL = HERE / "docs/manual/index.html"
RUN = HERE / ".run/ask"
THREAD = RUN / "thread.json"
MAX_Q = 4000
MAX_TURNS_KEPT = 60
PARSER = 2                                                  # bump when the HTML → text rules change (drops the cache)


# ---------------------------------------------------------------- the manual as sections of plain text
class _Parse(HTMLParser):
    SKIP = {"nav", "svg", "script", "style", "button", "noscript"}
    BREAK = {"p", "div", "figcaption", "tr", "table", "ul", "ol", "dl", "dt", "dd", "blockquote", "figure", "br", "header"}

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.secs: list[dict] = []
        self.chapter, self.chapter_title, self.n_h3 = "intro", "Introduction", 0
        self.skip_tag, self.skip_depth = "", 0
        self.head: list[str] | None = None
        self.head_tag = ""
        self.pre = 0
        self.first_cell = True
        self._new("intro", "Introduction", "Introduction")

    def _new(self, sid: str, title: str, path: str) -> None:
        self.cur = {"id": sid, "title": title, "path": path, "buf": []}
        self.secs.append(self.cur)

    def _out(self, s: str) -> None:
        (self.head if self.head is not None else self.cur["buf"]).append(s)

    def handle_starttag(self, tag: str, attrs: list) -> None:
        if self.skip_depth:
            self.skip_depth += tag == self.skip_tag
            return
        a = dict(attrs)
        if tag in self.SKIP:
            self.skip_tag, self.skip_depth = tag, 1
            return
        if tag == "section" and a.get("id"):
            self.chapter, self.n_h3 = a["id"], 0
        if tag in ("h1", "h2", "h3", "h4"):
            self.head, self.head_tag, self.head_id = [], tag, a.get("id") or ""
        elif tag == "li":
            self._out("\n- ")
        elif tag in ("td", "th"):
            self._out("" if self.first_cell else " | ")
            self.first_cell = False
        elif tag == "pre":
            self.pre += 1
            self._out("\n```\n")
        elif tag == "code" and not self.pre:
            self._out("`")
        elif tag == "img" and a.get("alt"):
            self._out(f"\n[screenshot: {a['alt']}]\n")
        elif tag in self.BREAK:
            self._out("\n")
        if tag == "tr":
            self.first_cell = True

    def handle_startendtag(self, tag: str, attrs: list) -> None:
        if tag in self.SKIP and not self.skip_depth:
            return                                       # <svg/>: nothing inside to skip
        self.handle_starttag(tag, attrs)
        if tag not in ("img", "br"):
            self.handle_endtag(tag)

    def handle_endtag(self, tag: str) -> None:
        if self.skip_depth:
            if tag == self.skip_tag:
                self.skip_depth -= 1
            return
        if self.head is not None and tag == self.head_tag:
            text = re.sub(r"\s+", " ", "".join(self.head)).strip()
            self.head = None
            if tag == "h2":
                self.chapter_title = text
                self._new(self.chapter, text, text)
            elif tag == "h3":
                self.n_h3 += 1
                self._new(self.head_id or f"{self.chapter}-{self.n_h3}", text, f"{self.chapter_title} › {text}")
            elif tag == "h4":
                self._out(f"\n\n{text}\n")
            else:                                        # h1: the title of the whole manual
                self.cur["title"] = self.cur["path"] = f"{text}: introduction"
            return
        if tag == "span" and self.head is not None:      # <span class="num">7</span>Pipelines → "7 Pipelines"
            self.head.append(" ")
        elif tag == "pre":
            self.pre = max(0, self.pre - 1)
            self._out("\n```\n")
        elif tag == "code" and not self.pre:
            self._out("`")
        elif tag in self.BREAK or tag == "li":
            self._out("\n")

    def handle_data(self, data: str) -> None:
        if self.skip_depth:
            return
        self._out(data if self.pre else re.sub(r"\s+", " ", data))


def _clean(raw: str) -> str:
    out, fenced = [], False
    for line in raw.split("\n"):
        if line.strip() == "```":
            fenced = not fenced
            out.append("```")
            continue
        out.append(line.rstrip() if fenced else re.sub(r" +", " ", line).strip())
    text = "\n".join(out)
    text = re.sub(r"(?<!`)` ?`(?!`)", "", text)                # empty inline code, never a fence
    return re.sub(r"\n{3,}", "\n\n", text).strip()


def sections() -> list[dict]:
    """The manual split at chapters (h2) and sections (h3). Cached in .run/ask/manual.json until the file changes."""
    st = MANUAL.stat()
    sig = f"{PARSER}:{st.st_mtime_ns}:{st.st_size}"
    cache = RUN / "manual.json"
    try:
        c = json.loads(cache.read_text())
        if c.get("sig") == sig:
            return c["sections"]
    except (OSError, ValueError, KeyError):
        pass
    p = _Parse()
    p.feed(MANUAL.read_text(errors="replace"))
    p.close()
    secs = []
    for s in p.secs:
        text = _clean("".join(s["buf"]))
        if text:
            secs.append({"id": s["id"], "title": s["title"], "path": s["path"], "text": text})
    _write(cache, {"sig": sig, "sections": secs})
    return secs


# ---------------------------------------------------------------- free search (BM25 over 6-letter stems)
STOP = set("a an and are as at be but by can do does for from how i if in into is it its me my no not of on or so "
           "that the their them then there these this to was what when where which who why will with you your "
           "should would could get use using".split())


def _terms(text: str) -> list[str]:
    out = []
    for w in re.findall(r"[a-z0-9][a-z0-9_.:/-]*", text.lower()):
        w = w.strip(".:/-_")
        parts = [w] + ([x for x in re.split(r"[-_./:]", w) if x] if re.search(r"[-_./:]", w) else [])
        for x in parts:
            if len(x) >= 2 and x not in STOP:
                out.append(x[:6] if len(x) > 6 else x)
    return out


def find(q: str, n: int = 6) -> list[dict]:
    secs = sections()
    qt = list(dict.fromkeys(_terms(q)))
    if not qt:
        return []
    docs = [Counter(_terms(s["text"])) for s in secs]
    heads = [set(_terms(s["title"])) for s in secs]           # the section's own heading: a match there counts most
    chaps = [set(_terms(s["path"])) for s in secs]
    lens = [sum(d.values()) or 1 for d in docs]
    avg = sum(lens) / len(lens)
    N = len(docs)
    phrase = re.sub(r"\s+", " ", q.strip().lower())
    hits = []
    idf = {t: math.log(1 + (N - (df := sum(1 for x in docs if t in x)) + 0.5) / (df + 0.5)) for t in qt}
    for s, d, L, h, c in zip(secs, docs, lens, heads, chaps):
        score = 0.0
        for t in qt:
            tf = d.get(t, 0)
            if tf:
                score += idf[t] * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * L / avg))
            if t in h:
                score += 2.0 * idf[t]
            elif t in c:
                score += 0.5 * idf[t]
        if score and len(phrase) > 4 and phrase in s["text"].lower():
            score *= 1.5
        if score:
            hits.append((score, s))
    hits.sort(key=lambda x: -x[0])
    return [{"id": s["id"], "title": s["title"], "path": s["path"], "score": round(sc, 2), "snippet": _snippet(s["text"], qt)}
            for sc, s in hits[:n]]


def _snippet(text: str, qt: list[str], width: int = 240) -> str:
    flat = re.sub(r"\s+", " ", text.replace("```", " "))
    low = flat.lower()
    pos = min((i for i in (low.find(t) for t in qt) if i >= 0), default=0)
    a = max(0, pos - 60)
    return ("…" if a else "") + flat[a:a + width].strip() + ("…" if a + width < len(flat) else "")


def show(sid: str) -> dict | None:
    return next((s for s in sections() if s["id"] == sid), None)


# ---------------------------------------------------------------- Claude
def config() -> dict:
    c = {"claude_bin": "claude", "ask_model": "", "ask_effort": "low", "ask_history_turns": 6}
    try:
        c.update(json.loads((HERE / "config.json").read_text()))
    except (OSError, ValueError):
        pass
    return c


SYSTEM = """You are ASK, the help desk inside HUNT. HUNT is a bug bounty cockpit: a native window over a workspace \
of plain files, free recon pipelines, optional Claude agents, and guardrails (the scope check, STOP, req, approvals, \
HELM). The person asking runs it and hunts on authorized programs.

How to answer:
- Answer any question, about HUNT or anything else. Be brief: a few sentences or a short list. When there is an \
exact screen, key, command, flag or file path, give it.
- For anything about HUNT, the manual below is the source of truth. After a statement that comes from it, name the \
section as [§id], for example [§p-intel]. HUNT turns these into links. Use only ids that appear in the manual.
- If the manual doesn't cover a HUNT question, say so, then give your best general advice and say it's general. \
Never invent HUNT commands, flags, screens, keys or files.
- You can't see the person's workspace, sessions, targets, files or jobs, and you can't run anything. When the \
answer depends on their state, tell them where to look.
- Security questions are welcome. Keep to the manual's rules: scope first, the smallest harmless proof, the human \
approves risky actions and submits reports.
- Plain text with light markdown: short lists and `code`. No headings, no tables.

The HUNT manual follows. Each section starts with a line "[§id] Chapter › Section"."""


def system_file() -> Path:
    body = "\n\n".join(f"[§{s['id']}] {s['path']}\n{s['text']}" for s in sections())
    text = SYSTEM + "\n\n" + body + "\n"
    f = RUN / "system.txt"
    try:
        if f.read_text() == text:
            return f
    except OSError:
        pass
    _atomic(f, text)
    return f


def claude_argv(c: dict) -> list[str]:
    argv = [c.get("claude_bin") or "claude", "-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages",
            "--no-session-persistence", "--tools", "", "--strict-mcp-config", "--disable-slash-commands", "--max-turns", "1",
            "--system-prompt-file", str(system_file())]
    if c.get("ask_model"):
        argv += ["--model", str(c["ask_model"])]
    if c.get("ask_effort"):
        argv += ["--effort", str(c["ask_effort"])]
    return argv


def claude_env() -> dict:
    # a nested Claude Code env (HUNT started from inside Claude Code) confuses `claude -p`, as in AGNT
    return {k: v for k, v in os.environ.items() if k != "CLAUDECODE" and not k.startswith("CLAUDE_CODE_")}


def work_dir() -> Path:
    """Outside the workspace: Claude Code reads every CLAUDE.md from its folder up, and the workspace's carries the
    agents' rules (and would cost thousands of tokens per question)."""
    d = Path.home() / ".cache/hunt-ask"
    d.mkdir(parents=True, exist_ok=True)
    return d


def message(q: str, turns: list[dict], keep: int) -> str:
    prev = [t for t in turns if t.get("state") == "done" and t.get("a")][-keep:] if keep > 0 else []
    if not prev:
        return q
    lines = ["Earlier in this conversation:"]
    for t in prev:
        a = t["a"] if len(t["a"]) <= 2500 else t["a"][:2500] + " […]"
        lines += [f"Q: {t['q']}", f"A: {a}", ""]
    return "\n".join(lines) + f"\nNew question: {q}"


CHILD: list = []                                            # the running claude, so a stop can end it too


def stream(q: str, turns: list[dict], on_text, on_meta) -> tuple[int, str]:
    """Run claude once; call on_text(delta) as the answer arrives. Returns (rc, stderr tail)."""
    c = config()
    argv = claude_argv(c)
    if not shutil.which(argv[0]):
        return 127, f"{argv[0]} not found on PATH (config.json: claude_bin)"
    try:
        keep = int(c.get("ask_history_turns", 6))
    except (TypeError, ValueError):
        keep = 6
    p = subprocess.Popen(argv, cwd=work_dir(), env=claude_env(), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, text=True, bufsize=1)
    assert p.stdin and p.stdout and p.stderr
    CHILD[:] = [p]
    p.stdin.write(message(q, turns, keep))
    p.stdin.close()
    got_delta = False
    for line in p.stdout:
        try:
            e = json.loads(line)
        except ValueError:
            continue
        typ = e.get("type")
        if typ == "stream_event":
            ev = e.get("event") or {}
            d = ev.get("delta") or {}
            if ev.get("type") == "content_block_delta" and d.get("type") == "text_delta" and d.get("text"):
                got_delta = True
                on_text(d["text"])
        elif typ == "system" and e.get("subtype") == "init":
            on_meta({"model": e.get("model") or ""})
        elif typ == "assistant" and not got_delta:       # no partial messages: take the whole text
            for b in (e.get("message") or {}).get("content") or []:
                if b.get("type") == "text" and b.get("text"):
                    on_text(b["text"])
        elif typ == "result":
            u = e.get("usage") or {}
            on_meta({"cost": e.get("total_cost_usd"), "result": e.get("subtype"), "is_error": bool(e.get("is_error")),
                     "result_text": e.get("result") if e.get("is_error") else None,
                     "tokens_in": (u.get("input_tokens") or 0) + (u.get("cache_read_input_tokens") or 0)
                                  + (u.get("cache_creation_input_tokens") or 0),
                     "cached": u.get("cache_read_input_tokens") or 0, "tokens_out": u.get("output_tokens") or 0})
    err = p.stderr.read()
    rc = p.wait()
    return rc, "\n".join(err.strip().splitlines()[-4:])


# ---------------------------------------------------------------- the window's conversation (.run/ask/thread.json)
def _atomic(f: Path, text: str) -> None:
    f.parent.mkdir(parents=True, exist_ok=True)
    tmp = f.with_name(f".{f.name}.{os.getpid()}.part")
    tmp.write_text(text)
    tmp.replace(f)


def _write(f: Path, obj) -> None:
    _atomic(f, json.dumps(obj, ensure_ascii=False))


def _load() -> dict:
    try:
        t = json.loads(THREAD.read_text())
        if isinstance(t.get("turns"), list):
            return t
    except (OSError, ValueError, AttributeError):
        pass
    return {"id": time.strftime("%Y%m%d-%H%M%S"), "turns": [], "pid": None}


def _lock(block: bool = False):
    RUN.mkdir(parents=True, exist_ok=True)
    fh = open(RUN / "run.lock", "a")
    try:
        fcntl.flock(fh, fcntl.LOCK_EX | (0 if block else fcntl.LOCK_NB))
        return fh
    except OSError:
        fh.close()
        return None


def state() -> dict:
    t = _load()
    last = t["turns"][-1] if t["turns"] else None
    if last and last.get("state") == "running":
        fh = _lock()                                     # nobody holds the lock: the answer died with its process
        if fh:
            last.update(state="error", err="interrupted: HUNT or the machine stopped while answering")
            t["pid"] = None
            _write(THREAD, t)
            fh.close()
    t["running"] = bool(last and last.get("state") == "running")
    return t


def info() -> dict:
    c = config()
    secs = sections()
    chars = sum(len(s["text"]) for s in secs)
    return {"claude": shutil.which(c.get("claude_bin") or "claude"), "model": c.get("ask_model") or "", "effort": c.get("ask_effort") or "",
            "manual": {"sections": len(secs), "chars": chars, "tokens_est": chars // 4, "updated": int(MANUAL.stat().st_mtime),
                       "file": str(MANUAL.relative_to(HERE.parent))},
            "chapters": [{"id": s["id"], "path": s["path"]} for s in secs]}


def start(q: str) -> dict:
    q = q.strip()
    if not q:
        return {"ok": False, "error": "Type a question first."}
    if len(q) > MAX_Q:
        return {"ok": False, "error": f"That's {len(q)} characters: keep a question under {MAX_Q}."}
    c = config()
    if not shutil.which(c.get("claude_bin") or "claude"):
        return {"ok": False, "error": f"{c.get('claude_bin') or 'claude'} isn't on PATH, so Claude can't answer. The manual search still works."}
    fh = _lock()
    if not fh:
        return {"ok": False, "error": "Claude is still answering the last question: wait, or press Stop."}
    t = _load()
    t["turns"] = (t["turns"] + [{"q": q, "a": "", "state": "running", "ts": int(time.time())}])[-MAX_TURNS_KEPT:]
    t["pid"] = None
    _write(THREAD, t)
    sys.stdout.flush()
    if os.fork():                                        # the caller gets its answer now; the grandchild answers
        return {"ok": True}
    os.setsid()
    if os.fork():
        os._exit(0)
    log = os.open(RUN / "run.log", os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.dup2(log, 1)
    os.dup2(log, 2)
    try:
        _answer(fh)
    finally:
        os._exit(0)


def _answer(fh) -> None:
    t = _load()
    turn = t["turns"][-1]
    if turn.get("state") != "running":                   # stopped before it started
        return
    t["pid"] = os.getpid()
    _write(THREAD, t)
    t0, last = time.time(), [0.0]
    earlier = t["turns"][:-1]

    def flush(force: bool = False) -> None:
        if force or time.time() - last[0] > 0.25:
            last[0] = time.time()
            turn["secs"] = round(time.time() - t0, 1)
            _write(THREAD, t)

    def stopped(*_):
        for c in CHILD:
            try:
                c.terminate()
            except OSError:
                pass
        turn.update(state="stopped", secs=round(time.time() - t0, 1))
        t["pid"] = None
        _write(THREAD, t)
        os._exit(0)

    signal.signal(signal.SIGTERM, stopped)

    def on_text(s: str) -> None:
        turn["a"] += s
        flush()

    def on_meta(m: dict) -> None:
        turn.update({k: v for k, v in m.items() if v is not None and k != "result_text"})
        if m.get("result_text") and not turn["a"]:
            turn["err"] = str(m["result_text"])[:500]

    try:
        rc, err = stream(turn["q"], earlier, on_text, on_meta)
    except Exception as e:                               # never leave a turn "running"
        rc, err = 1, f"{type(e).__name__}: {e}"
    signal.signal(signal.SIGTERM, signal.SIG_DFL)
    turn["secs"] = round(time.time() - t0, 1)
    if rc == 0 and turn["a"].strip() and not turn.get("is_error"):
        turn["state"] = "done"
    else:
        turn["state"] = "error"
        turn["err"] = turn.get("err") or err or f"claude exited with {rc}"
    turn.pop("is_error", None)
    t["pid"] = None
    flush(True)
    fh.close()


def stop() -> dict:
    t = _load()
    pid = t.get("pid")
    if pid:
        try:
            if b"ask.py" in Path(f"/proc/{pid}/cmdline").read_bytes():
                os.killpg(os.getpgid(pid), signal.SIGTERM)    # its own session (setsid): ask.py and its claude only
        except (OSError, ProcessLookupError):
            pass
    for _ in range(20):                                  # the answer writes "stopped" itself; give it 2 s
        if not state()["running"]:
            return {"ok": True}
        time.sleep(0.1)
    fh = _lock()
    t = _load()
    if t["turns"] and t["turns"][-1].get("state") == "running":
        t["turns"][-1]["state"] = "stopped"
        t["pid"] = None
        _write(THREAD, t)
    if fh:
        fh.close()
    return {"ok": True}


def new() -> dict:
    if state()["running"]:
        return {"ok": False, "error": "Claude is still answering: press Stop first."}
    t = _load()
    if t["turns"]:
        hist = RUN / "history"
        _write(hist / f"{t['id']}.json", t)
        for old in sorted(hist.glob("*.json"))[:-50]:    # keep the last 50 conversations
            old.unlink(missing_ok=True)
    THREAD.unlink(missing_ok=True)
    return {"ok": True}


# ---------------------------------------------------------------- command line
def main(a: list[str]) -> int:
    js = "--json" in a
    a = [x for x in a if x != "--json"]
    if not a or a[0] in ("-h", "--help", "help"):
        print(__doc__.strip())
        return 0 if a else 2
    cmd = a[0]
    try:
        if cmd == "find":
            hits = find(" ".join(a[1:]))
            if js:
                print(json.dumps({"query": " ".join(a[1:]), "hits": hits}, ensure_ascii=False))
            else:
                for h in hits:
                    print(f"[§{h['id']}] {h['path']}\n    {h['snippet']}\n")
                if not hits:
                    print("No section matches. Try other words, or ask Claude.")
            return 0
        if cmd == "show" and len(a) == 2:
            s = show(a[1])
            if js:
                print(json.dumps(s or {"error": f"no section {a[1]}"}, ensure_ascii=False))
            else:
                print(f"[§{s['id']}] {s['path']}\n\n{s['text']}" if s else f"no section {a[1]}")
            return 0 if s else 1
        if cmd in ("info", "state", "stop", "new"):
            print(json.dumps({"info": info, "state": state, "stop": stop, "new": new}[cmd](), ensure_ascii=False))
            return 0
        if cmd == "start":
            print(json.dumps(start(sys.stdin.read())))
            return 0
    except FileNotFoundError as e:
        print(json.dumps({"error": f"the manual is missing: {e.filename}"}) if js else f"the manual is missing: {e.filename}")
        return 1
    q = " ".join(a).strip()                              # a question typed in a terminal
    if len(q) > MAX_Q:
        print(f"keep a question under {MAX_Q} characters", file=sys.stderr)
        return 2
    meta: dict = {}
    rc, err = stream(q, [], lambda s: (sys.stdout.write(s), sys.stdout.flush()), meta.update)
    print()
    if rc or meta.get("is_error"):
        print(f"\n[claude failed ({rc}): {meta.get('result_text') or err}]", file=sys.stderr)
        return 1
    tail = " · ".join(x for x in [meta.get("model", ""), f"{meta.get('tokens_in', 0)} tokens in ({meta.get('cached', 0)} cached), "
                                  f"{meta.get('tokens_out', 0)} out",
                                  f"${meta['cost']:.4f}" if isinstance(meta.get("cost"), (int, float)) else ""] if x)
    print(f"\n[{tail}]", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
