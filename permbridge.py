#!/usr/bin/env python3
"""permbridge.py: Claude Code's --permission-prompt-tool for agents started from HUNT's AGNT screen.

A headless `claude -p` has no one to ask, so HUNT gives every run this tiny MCP server (stdio, JSON-RPC, no
dependencies) as `mcp__hunt__approve`. Claude Code calls it only for what its rules neither allow nor refuse: the
locks (--disallowedTools) are applied first, so a human-only file never gets this far.

- A plain line whose every program is on the list right now (it may have grown since the run started): allowed.
- Anything else becomes a question in 80-terminal/.run/asks/<id>.json. HUNT shows it in AGNT; the human answers
  (once, always, deny + an optional message) and HUNT writes <id>.answer.json. The agent waits meanwhile.
- No answer within perm_wait seconds (config.json, default 900), or STOP: refused, with a message the agent can act on.

The decision logic lives in agentperms.py (shared with both HUNT backends); this file is only the MCP plumbing.
"""
from __future__ import annotations

import json
import os
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))          # run with python3 -I: the script's folder isn't on the path by itself
import agentperms  # noqa: E402

STOP = agentperms.ROOT / "00-hitl" / "STOP"
TOOL = {
    "name": "approve",
    "description": "HUNT's permission prompt for headless agents: asks the human in the AGNT screen and returns the answer.",
    "inputSchema": {"type": "object", "properties": {"tool_name": {"type": "string"}, "input": {"type": "object"},
                                                     "tool_use_id": {"type": "string"}},
                    "required": ["tool_name", "input"]},
}
_out = threading.Lock()


def send(obj: dict) -> None:
    with _out:
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()


def allow(inp: dict) -> dict:
    return {"behavior": "allow", "updatedInput": inp}


def deny(msg: str) -> dict:
    return {"behavior": "deny", "message": msg}


def decide(args: dict) -> dict:
    tool = str(args.get("tool_name") or "")
    inp = args.get("input") if isinstance(args.get("input"), dict) else {}
    if STOP.exists():
        return deny("00-hitl/STOP exists: active work is halted. Stop here and report.")
    # the run's session: a freeroam run (AGENTS.md section 13) also counts the lab list
    if tool == "Bash" and agentperms.auto_ok(str(inp.get("command") or ""), os.environ.get("HUNT_TARGET")):
        return allow(inp)
    rid = agentperms.ask_new(tool, inp, dict(os.environ))
    q, a = agentperms.ASKS / f"{rid}.json", agentperms.ASKS / f"{rid}.answer.json"
    wait = agentperms.perm_wait()
    end = time.time() + wait
    try:
        while time.time() < end:
            if a.exists():
                try:
                    ans = json.loads(a.read_text())
                except (OSError, ValueError):
                    time.sleep(0.2)
                    continue
                if ans.get("id") != rid:
                    break
                if ans.get("decision") in ("once", "always"):
                    return allow(inp)
                why = f" Their note: {ans['message'].rstrip('.')}." if ans.get("message") else ""
                return deny("The human said no to this." + why + " Don't retry it or work around it: carry on without "
                            "it and list it under 'Refused commands' in your final answer.")
            if STOP.exists():
                return deny("00-hitl/STOP appeared while you waited: active work is halted. Stop here and report.")
            time.sleep(0.3)
        return deny(f"Nobody answered within {wait // 60} minutes. Carry on without it and list it under "
                    "'Refused commands' in your final answer.")
    finally:
        q.unlink(missing_ok=True)
        a.unlink(missing_ok=True)


def call(msg: dict) -> None:
    mid = msg.get("id")
    p = msg.get("params") or {}
    if p.get("name") != "approve":
        send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32602, "message": f"unknown tool {p.get('name')!r}"}})
        return
    try:
        res = decide(p.get("arguments") or {})
    except Exception as e:  # never leave Claude Code hanging: a failure is a refusal it can report
        res = deny(f"HUNT's permission bridge failed ({type(e).__name__}: {e}). Carry on without it and report it.")
    send({"jsonrpc": "2.0", "id": mid, "result": {"content": [{"type": "text", "text": json.dumps(res)}]}})


def main() -> None:
    for line in sys.stdin:
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if not isinstance(msg, dict):
            continue
        method, mid = msg.get("method"), msg.get("id")
        if method == "initialize":
            ver = (msg.get("params") or {}).get("protocolVersion") or "2025-06-18"
            send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": ver, "capabilities": {"tools": {}},
                                                          "serverInfo": {"name": "hunt", "version": "1"}}})
        elif method == "tools/list":
            send({"jsonrpc": "2.0", "id": mid, "result": {"tools": [TOOL]}})
        elif method == "tools/call":
            threading.Thread(target=call, args=(msg,), daemon=True).start()   # a wait never blocks other calls
        elif method == "ping":
            send({"jsonrpc": "2.0", "id": mid, "result": {}})
        elif mid is not None and not str(method or "").startswith("notifications/"):
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"unknown method {method!r}"}})


if __name__ == "__main__":
    main()
