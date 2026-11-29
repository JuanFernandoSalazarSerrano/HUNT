#!/usr/bin/env python3
"""HUNT desktop <-> the workspace's Python guardrails. Read-only: prints JSON, never edits anything.

The Rust app calls this instead of re-implementing the rules, so there is exactly one scope implementation
(30-automation/scripts/scope-check.py) and one agent cost table (30-automation/scripts/abc.py).

  bridge.py scope   < {"in": "<in-scope.txt>", "out": "<out-of-scope.txt>", "items": ["host", ...]}
      -> {"in_rules": N, "out_rules": N, "rows": [{"item", "in", "why"}]}
      (works while STOP is on: it only evaluates rules, it sends nothing)
  bridge.py cost
      -> {"recon": "medium", ...}
  bridge.py program <target-dir>
      -> {"cfg": req.parse_program(dir), "in_rules": N, "out_rules": N}
  bridge.py helm [<target>]
      -> {"global": {...}, "session": {...}}: HELM approval lines with how long each has been there
         (30-automation/scripts/helm.py, the one HELM parser)
"""
import importlib.util
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]   # .../Tools  (this file: Tools/80-terminal/desktop/bridge.py)


def load(name: str, rel: str):
    spec = importlib.util.spec_from_file_location(name, ROOT / rel)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def main() -> int:
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "scope":
        req = json.load(sys.stdin)
        sc = load("scope_mod", "30-automation/scripts/scope-check.py")
        ins, outs = sc.load_rules(Path(req["in"])), sc.load_rules(Path(req["out"]))
        rows = []
        for it in req.get("items", [])[:500]:
            it = str(it).strip()
            if it:
                ok, why = sc.verdict(it, ins, outs)
                rows.append({"item": it, "in": bool(ok), "why": why})
        print(json.dumps({"in_rules": len(ins), "out_rules": len(outs), "rows": rows}))
        return 0
    if cmd == "cost":
        print(json.dumps(load("abc_mod", "30-automation/scripts/abc.py").COST))
        return 0
    if cmd == "program" and len(sys.argv) > 2:   # what req reads from program.md + how many scope rules parse
        t = Path(sys.argv[2])
        cfg = load("req_mod", "10-tools/09-utils/req/req.py").parse_program(t)
        sc = load("scope_mod", "30-automation/scripts/scope-check.py")
        print(json.dumps({"cfg": cfg, "in_rules": len(sc.load_rules(t / "scope/in-scope.txt")),
                          "out_rules": len(sc.load_rules(t / "scope/out-of-scope.txt"))}))
        return 0
    if cmd == "helm":
        print(json.dumps(load("helm_mod", "30-automation/scripts/helm.py").report(sys.argv[2] if len(sys.argv) > 2 else None)))
        return 0
    print("usage: bridge.py scope|cost|program <target-dir>|helm [<target>]", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
