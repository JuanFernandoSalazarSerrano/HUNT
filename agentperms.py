#!/usr/bin/env python3
"""agentperms.py: what agents started from HUNT's AGNT screen may do without asking.

AGNT runs `claude -p` headless, so no one can answer a permission prompt: Claude Code refuses every shell command
that no allow rule covers ("This command requires approval"). This file turns the human's list
(80-terminal/config.json → agent_allow, or the defaults below when the key is missing) into --allowedTools rules,
and adds fixed --disallowedTools rules that lock the human-only files (AGENTS.md section 2), so --permission-mode
acceptEdits can't be used to write into 00-hitl/approved/, a HELM.md, program.md, scope/ or this config.

    agentperms.py show [--hunts DIR]          JSON: the list, each entry checked, the locked paths, rule counts
    agentperms.py argv [--hunts DIR]          JSON: {"args": [...]}, the flags AGNT adds to every `claude -p`
    agentperms.py set  [--hunts DIR] < JSON   {"allow": [...]} or {"reset": true}: save to config.json, keep history

One implementation for both backends (HUNT's window and `hunt --old`), like programmd.py.
Limits, said plainly: a rule matches the start of a command, so it can't see flags (an allowed `nuclei` may run any
templates). The locks cover Claude's file tools, shell redirects and file commands; a tool's own output flag
(`httpx -o …`) isn't seen. That's why interpreters, curl and file tools aren't on the default list.
"""
from __future__ import annotations

import importlib.util
import json
import os
import re
import shutil
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent            # 80-terminal/
ROOT = HERE.parent                                # the workspace (Tools/)
CONFIG = HERE / "config.json"
HISTORY = HERE / ".config-history"
KEY = "agent_allow"

# The default list (you chose "guardrailed + T1 tools"). Order = how AGNT shows it.
DEFAULT_ALLOW = [
    # guardrails: they check scope, STOP, rate and tier themselves
    "req",
    "30-automation/scripts/scope-check.py",
    "30-automation/scripts/helm.py",
    "30-automation/scripts/hitl-request.sh",
    "30-automation/scripts/abc.py",
    "@pipelines",
    # helpers. echo: agents end commands with `; echo "rc=$?"`. date: the agent-actions.log timestamps (`date -Iseconds`
    # needs a rule). grep & co: a regex with {…} ( | makes Claude Code ask, even for `command grep` (AGENTS.md §10)
    "echo", "date", "grep", "head", "tail", "cut", "tr", "wc", "sha256sum", "anew", "uro", "jq", "gau", "secctx",
    # T1 tools: they don't check scope themselves; the agent pipes hosts through scope-check first
    "subfinder", "dnsx", "httpx", "tlsx", "katana", "cariddi", "nuclei", "aquatone", "arjun",
    "linkfinder", "secretfinder", "gotator",
]

# Allowed if you insist, after a warning: each one lets an agent do far more than its name suggests.
# shell builtins that run whatever follows them: never an entry. `command <name>` is added for every name on the list.
WRAPPERS = {"command", "builtin", "exec", "eval", "source"}

RISKY = {
    **dict.fromkeys(["bash", "sh", "zsh", "dash", "fish", "python", "python3", "perl", "ruby", "node", "php", "lua",
                     "env", "xargs", "timeout", "nohup", "setsid", "sudo", "su", "doas", "docker",
                     "make", "parallel", "nice", "ionice", "stdbuf", "time", "watch", "chroot",
                     "script", "busybox", "unbuffer", "flock", "strace", "ltrace", "gdb", "source"],
                    "runs any other command, so every other rule and lock stops mattering"),
    **dict.fromkeys(["curl", "wget", "nc", "ncat", "netcat", "socat", "ssh", "scp", "rsync", "telnet", "ftp",
                     "http", "https", "httpie", "aria2c", "git", "nmap", "masscan"],
                    "reaches hosts without req's scope check, rate limit and logging"),
    **dict.fromkeys(["rm", "mv", "cp", "dd", "tee", "sed", "awk", "perl", "find", "chmod", "chown", "ln", "install",
                     "truncate", "kill", "pkill", "killall", "crontab", "sort", "uniq", "split", "tar", "unzip", "rsync"],
                    "changes or deletes files and processes outside what the locks can see"),
}

NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.+-]{0,63}$")
SCRIPT = re.compile(r"^(10-tools|30-automation)/[A-Za-z0-9_.+/-]{1,200}$")
SHELLY = re.compile(r"[\s;&|$`<>()'\"*?\[\]{}!\\~#%^=,:@]")

# Human-only paths (AGENTS.md section 2, MAP.md owner key). Locked for writing whatever the allow list says.
LOCK_ROOT = [
    "00-hitl/approved/**", "00-hitl/rejected/**", "00-hitl/templates/**",
    "**/HELM.md", "**/.helm-history/**",
    "**/program.md", "50-targets/*/scope/**", "50-targets/*/session.json",
    "50-targets/*/findings/validated/**", "50-targets/*/findings/rejected/**", "50-targets/*/reports/submitted/**",
    "70-reports/submissions.csv", "99-archive/**",
    "30-automation/scripts/scope-check.py", "30-automation/scripts/hitl-request.sh", "30-automation/scripts/helm.py",
    "30-automation/pipelines/pipelines.conf", "30-automation/pipelines/.history/**",
    ".claude/**", "CLAUDE.md", "AGENTS.md", "MAP.md",
    "80-terminal/config.json", "80-terminal/.config-history/**",
    ".secrets/**",
]
# The same session files seen through ~/Desktop/Hunts (50-targets/<t> is a symlink into it).
LOCK_HUNTS = ["*/HELM.md", "*/.helm-history/**", "*/program.md", "*/scope/**", "*/session.json",
              "*/findings/validated/**", "*/findings/rejected/**", "*/reports/submitted/**"]
# Never read: the files at the top of .secrets/ (API keys) and req's cookie jars. Test accounts
# (.secrets/targets/<t>.env) stay readable: hunters and the validator use accounts A and B (their role files).
# `.secrets/*` would lock the targets/ folder too (a pattern that matches a folder covers everything in it), so the
# top-level pattern only matches names with a dot.
NOREAD_ROOT = [".secrets/*.*", ".secrets/targets/*.json"]

NOTE = (
    "You were started headless from the HUNT terminal's AGNT screen: no one can answer a permission prompt. "
    "Shell commands outside HUNT's allowed list (AGNT > Permissions) are refused without asking, and the human-only "
    "files are locked (00-hitl/approved and rejected, every HELM.md, program.md, scope/, findings/validated, "
    "config files, .claude/, the API keys). Run tools from the workspace root, the way the role files write them "
    "(`req ...`, `python3 30-automation/scripts/scope-check.py ...`); to search or read files, the Grep and Read tools "
    "need no permission. Never cd: use paths from the workspace root (50-targets/<t>/...), because a relative path after "
    "a cd is refused while files are locked. REQ_AGENT is already set for you: never put VAR=value in front "
    "of a command, and keep patterns free of quote tricks like '\"'\"', because Claude Code refuses both whatever the "
    "list says. If a command or file is refused, don't retry it "
    "and don't work around it with another tool, interpreter or file trick: finish what you can, then list every "
    "refused command under 'Refused commands' in your final answer, so the human can allow it and run you again."
)


def _out(obj: dict, code: int = 0) -> int:
    print(json.dumps(obj))
    return code


def _err(msg: str, code: int = 400) -> dict:
    return {"ok": False, "code": code, "error": msg}


def read_config() -> dict:
    try:
        c = json.loads(CONFIG.read_text())
        return c if isinstance(c, dict) else {}
    except (OSError, ValueError):
        return {}


def current() -> tuple[list[str], bool]:
    """(the list in force, True when it's yours from config.json rather than the defaults)."""
    c = read_config()
    v = c.get(KEY)
    if isinstance(v, list):
        return [str(x) for x in v], True
    return list(DEFAULT_ALLOW), False


def _pipes():
    spec = importlib.util.spec_from_file_location("pipes", ROOT / "30-automation/scripts/pipes.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def pipeline_scripts() -> list[str]:
    try:
        ok, _errs = _pipes().load(ROOT)
    except Exception:  # noqa: BLE001  (a broken conf must not break AGNT: no pipelines, said in `show`)
        return []
    return [f"30-automation/pipelines/{p['name']}.sh" for p in ok if p.get("exists")]


def _bad_script(rel: str) -> str:
    if not SCRIPT.match(rel) or rel.endswith("/") or "//" in rel or any(s in ("..", ".") for s in rel.split("/")):
        return "a script must be a path under 10-tools/ or 30-automation/ (letters, digits, . _ - + /, no ..)"
    if not (ROOT / rel).is_file():
        return f"{rel} doesn't exist"
    return ""


def check(entry: str) -> dict:
    """One entry of the list: what it is, whether it's valid and found, and why not."""
    e = entry.strip()
    if e == "@pipelines":
        s = pipeline_scripts()
        return {"entry": e, "kind": "pipelines", "ok": True, "found": bool(s),
                "paths": s, "why": "" if s else "pipelines.conf lists no pipeline script that exists"}
    if SHELLY.search(e):
        return {"entry": e, "kind": "?", "ok": False, "found": False, "paths": [],
                "why": "one command name or script path per line: no spaces, quotes, wildcards or shell signs"}
    if "/" in e:
        why = _bad_script(e)
        return {"entry": e, "kind": "script", "ok": not why or why.endswith("doesn't exist"),
                "found": not why, "paths": [e] if not why else [], "why": why}
    if not NAME.match(e):
        return {"entry": e, "kind": "?", "ok": False, "found": False, "paths": [],
                "why": "a command name: letters, digits and . _ - + only (no spaces, quotes, wildcards or shell signs)"}
    if e in WRAPPERS:
        return {"entry": e, "kind": "?", "ok": False, "found": False, "paths": [],
                "why": f"`{e}` runs any other command, so it can't be on the list. Allow the program after it instead: "
                       f"`{e} grep` is covered by `grep`"}
    found = _locations(e)
    r = {"entry": e, "kind": "command", "ok": True, "found": bool(found), "paths": found,
         "why": "" if found else "not found on PATH, in 10-tools/bin or the usual bin folders"}
    if e in RISKY:
        r["risky"] = RISKY[e]
    return r


def _locations(name: str) -> list[str]:
    home = Path.home()
    seen: list[str] = []
    cands = [shutil.which(name), ROOT / "10-tools/bin" / name, home / "go/bin" / name, home / ".local/bin" / name,
             home / ".cargo/bin" / name, Path("/usr/local/bin") / name, Path("/usr/bin") / name, Path("/bin") / name]
    for c in cands:
        if c and Path(c).is_file() and os.access(c, os.X_OK) and str(c) not in seen:
            seen.append(str(c))
    return seen


def _forms(entry: dict) -> list[str]:
    """Every way an agent types the command. Claude Code matches rules by prefix, so each needs its own rule."""
    home = str(Path.home())
    out: list[str] = []
    if entry["kind"] == "command":
        name = entry["entry"]
        out += [name, f"command {name}"]          # AGENTS.md §10: `command grep`, past the shell's wrapper functions
        for loc in entry["paths"]:
            out.append(loc)
            if loc.startswith(home + "/"):
                out.append("~" + loc[len(home):])
            if loc == str(ROOT / "10-tools/bin" / name):
                out += [f"10-tools/bin/{name}", f"./10-tools/bin/{name}"]
    else:
        for rel in entry["paths"]:
            ab = str(ROOT / rel)
            out += [rel, "./" + rel, ab]
            interp = "python3" if rel.endswith(".py") else "bash" if rel.endswith(".sh") else ""
            if interp:
                out += [f"{interp} {rel}", f"{interp} ./{rel}", f"{interp} {ab}"]
    return out


def allow_rules(entries: list[str]) -> list[str]:
    rules: list[str] = []
    for e in entries:
        c = check(e)
        if not (c["ok"] and c["found"]):
            continue
        for f in _forms(c):
            for r in (f"Bash({f} *)", f"Bash({f})"):
                if r not in rules:
                    rules.append(r)
    return rules


def deny_rules(hunts: Path | None) -> list[str]:
    def ab(base: Path, pat: str) -> str:
        return "/" + str(base / pat)          # `//abs/path` = an absolute path in a permission rule
    rules = [f"Edit({ab(ROOT, p)})" for p in LOCK_ROOT]
    if hunts:
        rules += [f"Edit({ab(hunts, p)})" for p in LOCK_HUNTS]
    rules += [f"Read({ab(ROOT, p)})" for p in NOREAD_ROOT]
    return rules


def hunts_dir(path: str | os.PathLike | None = None) -> Path | None:
    """The Hunts folder (HUNTS_DIR, else ~/Desktop/Hunts), or None when it doesn't exist."""
    h = Path(path if path else os.environ.get("HUNTS_DIR") or Path.home() / "Desktop/Hunts").expanduser()
    return h if h.is_dir() else None


def _hunts(argv: list[str]) -> Path | None:
    i = argv.index("--hunts") if "--hunts" in argv else -1
    return hunts_dir(argv[i + 1] if 0 <= i < len(argv) - 1 else None)


def flags(hunts: Path | None) -> list[str]:
    allow, _ = current()
    args: list[str] = []
    if hunts:
        args += ["--add-dir", str(hunts)]
    args += ["--append-system-prompt", NOTE]
    a = allow_rules(allow)
    if a:
        args += ["--allowedTools", *a]
    args += ["--disallowedTools", *deny_rules(hunts)]
    return args


def show(hunts: Path | None) -> dict:
    allow, custom = current()
    entries = [check(e) for e in allow]
    home = str(Path.home())
    hl = str(hunts).replace(home, "~", 1) if hunts else ""
    locked = list(LOCK_ROOT) + ([f"{hl}/{p}" for p in LOCK_HUNTS] if hunts else [])
    return {"ok": True, "allow": allow, "custom": custom, "defaults": DEFAULT_ALLOW, "entries": entries,
            "risky": RISKY, "locked": locked, "noread": NOREAD_ROOT, "add_dirs": [str(hunts)] if hunts else [],
            "rules": {"allow": len(allow_rules(allow)), "deny": len(deny_rules(hunts))}, "note": NOTE,
            "config": "80-terminal/config.json", "root": str(ROOT), "home": str(Path.home())}


def save(payload: dict, hunts: Path | None) -> dict:
    """Save the list (or go back to the defaults). Returns `show()`, or {ok: False, code, error}."""
    c = read_config()
    if payload.get("reset"):
        c.pop(KEY, None)
    else:
        lst = payload.get("allow")
        if not isinstance(lst, list) or not all(isinstance(x, str) for x in lst):
            return _err("send {\"allow\": [\"name\", ...]} or {\"reset\": true}")
        clean: list[str] = []
        bad: list[str] = []
        for x in lst:
            x = x.strip()
            if not x or x.startswith("#") or x in clean:
                continue
            r = check(x)
            if not r["ok"]:
                bad.append(f"'{x}': {r['why']}")
            clean.append(x)
        if bad:
            return _err("can't save: " + "; ".join(bad[:6]))
        if len(clean) > 200:
            return _err("at most 200 entries")
        c[KEY] = clean
    try:
        if CONFIG.is_file():
            HISTORY.mkdir(exist_ok=True)
            stamp = time.strftime("%Y%m%d-%H%M%S")
            n = 0
            dest = HISTORY / f"config_{stamp}.json"
            while dest.exists():
                n += 1
                dest = HISTORY / f"config_{stamp}_{n}.json"
            shutil.copy2(CONFIG, dest)
            for old in sorted(HISTORY.glob("config_*.json"))[:-50]:
                old.unlink(missing_ok=True)
        tmp = CONFIG.with_name(".config.json.part")
        tmp.write_text(json.dumps(c, indent=2) + "\n")
        os.replace(tmp, CONFIG)
    except OSError as ex:
        return _err(f"couldn't write 80-terminal/config.json: {ex}", 500)
    return show(hunts)


def main(argv: list[str]) -> int:
    cmd = argv[0] if argv else "show"
    hunts = _hunts(argv)
    if cmd == "show":
        return _out(show(hunts))
    if cmd == "argv":
        return _out({"ok": True, "args": flags(hunts)})
    if cmd == "set":
        try:
            payload = json.loads(sys.stdin.read() or "{}")
        except ValueError:
            return _out(_err("the body isn't JSON"))
        if not isinstance(payload, dict):
            return _out(_err("the body must be a JSON object"))
        return _out(save(payload, hunts))
    return _out(_err(f"unknown command {cmd!r}: show, argv or set"))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
