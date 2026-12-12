#!/usr/bin/env python3
"""agentperms.py: what agents started from HUNT's AGNT screen may do without asking.

AGNT runs `claude -p` headless, so no one can answer a permission prompt: Claude Code refuses every shell command
that no allow rule covers ("This command requires approval"). This file turns the human's list
(80-terminal/config.json → agent_allow, or the defaults below when the key is missing) into --allowedTools rules,
and adds fixed --disallowedTools rules that lock the human-only files (AGENTS.md section 2), so --permission-mode
acceptEdits can't be used to write into 00-hitl/approved/, a HELM.md, program.md, scope/ or this config.

    agentperms.py show [--hunts DIR]          JSON: the list, each entry checked, the locked paths, rule counts
    agentperms.py argv [--hunts DIR] [--target T]   JSON: {"args": [...]}, the flags AGNT adds to every `claude -p`
    agentperms.py set  [--hunts DIR] < JSON   {"allow": [...]} or {"reset": true}, {"lab": [...]} or {"lab_reset": true}:
                                              save to config.json, keep history
    agentperms.py asks                        JSON: the permission requests agents are waiting on (permbridge.py)
    agentperms.py answer < JSON               {"id", "decision": once|always|deny, "message"}: answer one

Live asks: every run also gets permbridge.py as Claude Code's --permission-prompt-tool. Whatever the rules don't
already allow (and the locks don't refuse) comes to the human in AGNT while the agent waits; the answer goes straight
back. "always" adds the line's programs to the list, so the rest of the run (and every later run) skips the question.

Freeroam (AGENTS.md section 13): a run on a freeroam session (the human's lab or CTF) also gets the lab list
(config.json → agent_allow_freeroam, or DEFAULT_LAB): the T2 tools a lab needs (nmap, sqlmap, ffuf…), since T2 needs no
approval there. "always" answered for a freeroam run adds to the lab list, never to the main one, so a tool allowed in
a lab never becomes allowed on a bug-bounty program.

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
import secrets
import shutil
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent            # 80-terminal/
ROOT = HERE.parent                                # the workspace (Tools/)
CONFIG = HERE / "config.json"
HISTORY = HERE / ".config-history"
KEY = "agent_allow"
LAB_KEY = "agent_allow_freeroam"                    # what agents may also run on a freeroam session (AGENTS.md §13)
ASKS = HERE / ".run" / "asks"                       # permbridge.py's questions and HUNT's answers (locked for agents)
PERM_WAIT = 900                                     # seconds an agent waits for an answer (config.json perm_wait)

# The default list (you chose "guardrailed + T1 tools"). Order = how AGNT shows it.
DEFAULT_ALLOW = [
    # guardrails: they check scope, STOP, rate and tier themselves
    "req",
    "fetcherandcleaner",    # reads through req; --ref refuses targets and private addresses itself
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

# Freeroam sessions only (the human's labs and CTFs, AGENTS.md section 13): added to the list above for those runs.
# Payload and scanning tools, since T2 needs no approval there. Not here on purpose (add them yourself if a lab needs
# them): interpreters and curl (they skip req's logging), masscan and hydra (floods and brute force, rarely what a box
# needs and easy to aim at shared CTF infrastructure).
DEFAULT_LAB = ["nmap", "sqlmap", "dalfox", "commix", "ffuf", "feroxbuster", "gobuster", "x8", "wpscan", "nikto",
               "whatweb", "wapiti"]
FREEROAM_RE = re.compile(r"^\|\s*Mode\s*\|\s*\**\s*freeroam\b", re.M | re.I)
TARGET_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{0,62}$")

# Allowed if you insist, after a warning: each one lets an agent do far more than its name suggests.
# shell builtins that run whatever follows them: never an entry. `command <name>` is added for every name on the list.
WRAPPERS = {"command", "builtin", "exec", "eval", "source"}
# shell keywords: never a program, so never an entry (the old Allow buttons offered them from loops)
KEYWORDS = {"for", "while", "until", "do", "done", "if", "then", "else", "elif", "fi", "case", "esac", "select",
            "function", "in"}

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
    "80-terminal/.run/asks/**",
    "80-terminal/.run/teach/**",
]
# The same session files seen through ~/Desktop/Hunts (50-targets/<t> is a symlink into it).
LOCK_HUNTS = ["*/HELM.md", "*/.helm-history/**", "*/program.md", "*/scope/**", "*/session.json",
              "*/findings/validated/**", "*/findings/rejected/**", "*/reports/submitted/**"]
# Never read: the files at the top of .secrets/ (API keys) and req's cookie jars. Test accounts
# (.secrets/targets/<t>.env) stay readable: hunters and the validator use accounts A and B (their role files).
# `.secrets/*` would lock the targets/ folder too (a pattern that matches a folder covers everything in it), so the
# top-level pattern only matches names with a dot.
# The teacher's exports (the agents' own conversations) stay closed too: the validator must never read a hunter's reasoning.
NOREAD_ROOT = [".secrets/*.*", ".secrets/targets/*.json", "80-terminal/.run/asks/**", "80-terminal/.run/teach/**"]

NOTE = (
    "You were started from the HUNT terminal's AGNT screen. A command or tool that isn't on HUNT's list (AGNT > "
    "Permissions) goes to the human, who sees it live and answers yes or no while you wait: use the tools you need. "
    "The human-only files are always locked, whatever the answer (00-hitl/approved and rejected, every HELM.md, program.md, scope/, findings/validated, "
    "config files, .claude/, the API keys). Run tools from the workspace root, the way the role files write them "
    "(`req ...`, `python3 30-automation/scripts/scope-check.py ...`); to search or read files, the Grep and Read tools "
    "need no permission. Plain commands from the workspace root pass without a question; loops, $(...), $VARIABLES, "
    "heredocs, a cd or a VAR=value prefix always reach the human, so keep them for when you need them (for many URLs, "
    "`req <target> -l <file>`). REQ_AGENT is already set for you. If the human says no, or doesn't answer in time, "
    "don't retry it "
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


def current_lab() -> tuple[list[str], bool]:
    """(the freeroam lab list in force, True when it's yours from config.json rather than DEFAULT_LAB)."""
    v = read_config().get(LAB_KEY)
    if isinstance(v, list):
        return [str(x) for x in v], True
    return list(DEFAULT_LAB), False


def is_freeroam(target: str | None) -> bool:
    """A freeroam session: its program.md carries `| Mode | **freeroam** |` (HUNT's FREE key writes it)."""
    if not target or not TARGET_RE.match(target):
        return False
    try:
        return bool(FREEROAM_RE.search((ROOT / "50-targets" / target / "program.md").read_text(errors="replace")))
    except OSError:
        return False


def allowed_for(target: str | None) -> list[str]:
    """The list a run on this session gets: the main list, plus the lab list on a freeroam session."""
    allow, _ = current()
    if is_freeroam(target):
        lab, _ = current_lab()
        allow = allow + [x for x in lab if x not in allow]
    return allow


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
    if e in KEYWORDS:
        return {"entry": e, "kind": "?", "ok": False, "found": False, "paths": [],
                "why": f"`{e}` is a shell word, not a program: there's nothing to allow"}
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


def bridge_config() -> str:
    """--mcp-config for permbridge.py: the tool Claude Code calls when a permission would need a person."""
    py = "/usr/bin/python3" if Path("/usr/bin/python3").exists() else (shutil.which("python3") or "python3")
    return json.dumps({"mcpServers": {"hunt": {"command": py, "args": ["-I", str(HERE / "permbridge.py")]}}})


def perm_wait() -> int:
    v = read_config().get("perm_wait", PERM_WAIT)
    n = int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else PERM_WAIT
    return max(30, min(3600, n))


def flags(hunts: Path | None, target: str | None = None) -> list[str]:
    allow = allowed_for(target)
    args: list[str] = []
    if hunts:
        args += ["--add-dir", str(hunts)]
    args += ["--append-system-prompt", NOTE]
    # variadic --mcp-config: keep another flag right after it
    args += ["--mcp-config", bridge_config(), "--permission-prompt-tool", "mcp__hunt__approve"]
    a = allow_rules(allow)
    if a:
        args += ["--allowedTools", *a]
    args += ["--disallowedTools", *deny_rules(hunts)]
    return args


def show(hunts: Path | None) -> dict:
    allow, custom = current()
    lab, lab_custom = current_lab()
    entries = [check(e) for e in allow]
    home = str(Path.home())
    hl = str(hunts).replace(home, "~", 1) if hunts else ""
    locked = list(LOCK_ROOT) + ([f"{hl}/{p}" for p in LOCK_HUNTS] if hunts else [])
    return {"ok": True, "allow": allow, "custom": custom, "defaults": DEFAULT_ALLOW, "entries": entries,
            "risky": RISKY, "locked": locked, "noread": NOREAD_ROOT, "add_dirs": [str(hunts)] if hunts else [],
            "lab": lab, "lab_custom": lab_custom, "lab_defaults": DEFAULT_LAB, "lab_entries": [check(e) for e in lab],
            "rules": {"allow": len(allow_rules(allow)), "deny": len(deny_rules(hunts))}, "note": NOTE,
            "config": "80-terminal/config.json", "root": str(ROOT), "home": str(Path.home())}


def save(payload: dict, hunts: Path | None) -> dict:
    """Save the list (or go back to the defaults). Returns `show()`, or {ok: False, code, error}."""
    c = read_config()
    key = LAB_KEY if ("lab" in payload or payload.get("lab_reset")) else KEY
    if payload.get("reset") or payload.get("lab_reset"):
        c.pop(key, None)
    else:
        lst = payload.get("lab" if key == LAB_KEY else "allow")
        if not isinstance(lst, list) or not all(isinstance(x, str) for x in lst):
            return _err("send {\"allow\": [\"name\", ...]}, {\"reset\": true}, {\"lab\": [...]} or {\"lab_reset\": true}")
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
        c[key] = clean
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


# ---------------------------------------------------------------- reading a shell line (the asks and auto-allow)
SH_WORDS = KEYWORDS | {"!", "{", "}", "[[", "]]", "(", ")", "[", "cd", "export", "local", "read", "set", "unset", "shift",
                       "return", "exit", "break", "continue", "true", "false", "test"}
RUNNERS = {"command", "builtin", "nohup", "time", "nice", "ionice", "stdbuf", "timeout", "unbuffer"}
INTERPRETERS = {"python3", "python", "bash", "sh"}


def shell_only(cmd: str) -> str:
    """The line with quoted text emptied and a heredoc body cut off: both are data, never commands."""
    hd = cmd.find("<<")
    if hd >= 0 and (nl := cmd.find("\n", hd)) >= 0:
        cmd = cmd[:nl]
    out, q, i = [], "", 0
    while i < len(cmd):
        ch = cmd[i]
        if q:
            if q == '"' and ch == "\\":
                i += 2
                continue
            if ch == q:
                q = ""
                out.append(ch)
            i += 1
            continue
        if ch == "\\":
            out.append(cmd[i:i + 2])
            i += 2
            continue
        if ch in "'\"":
            q = ch
        out.append(ch)
        i += 1
    return "".join(out)


def command_names(cmd: str) -> tuple[list[str], bool]:
    """(the programs a line runs, as list entries; plain). plain = nothing dynamic: no $(...), $VAR, backticks,
    eval/source, VAR=value prefix, interpreter -c, or redirect into a file. Only a plain line can be auto-allowed."""
    c = shell_only(cmd)
    plain = not re.search(r"\$\(|`|<\(|>\(|\$\{?[A-Za-z_]|(^|[\s;&|])(eval|source|exec)\s", c)
    if re.search(r">(?!\s*/dev/null|&\d)", c):
        plain = False
    names: list[str] = []
    for seg in re.split(r"&&|\|\||;|\||\n|\$\(|`", c):
        toks = seg.split()
        if toks and toks[0] in ("for", "select", "case", "function"):
            continue                                  # a loop header: its words are data
        for _ in range(8):
            if not toks:
                break
            if re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", toks[0]):
                plain = False
                toks = toks[1:]
            elif toks[0] in SH_WORDS - {"cd"}:
                toks = toks[1:]
            elif toks[0] in RUNNERS:
                toks = toks[1:]
                while toks and (toks[0].startswith("-") or re.match(r"^\d+[smhd]?$", toks[0])):
                    toks = toks[1:]
            else:
                break
        if not toks or toks[0] in SH_WORDS:
            continue
        t = toks[0]
        if t in INTERPRETERS:
            if len(toks) < 2 or toks[1].startswith("-"):
                plain = False                         # `bash -c '...'`, `python3 -c`: code HUNT can't read
                continue
            t = toks[1]
        n = _name_of(t)
        if not n:
            plain = False
        elif n not in names:
            names.append(n)
    return names, plain


def _name_of(tok: str) -> str:
    """A typed program as a list entry, or "" when it can't be trusted to be that program."""
    if re.search(r"[$<>'\"*?]", tok):
        return ""
    t = tok
    if t.startswith("~/"):
        t = str(Path.home()) + t[1:]
    if t.startswith(str(ROOT) + "/"):
        t = t[len(str(ROOT)) + 1:]
    if t.startswith("./"):
        t = t[2:]
    if t.startswith("10-tools/bin/") and NAME.match(t[13:]):
        return t[13:]
    if "/" not in t:
        return t if NAME.match(t) else ""
    if SCRIPT.match(t) and ".." not in t:
        return t
    base = t.rsplit("/", 1)[-1]                       # an absolute path: only where HUNT finds that program
    return base if NAME.match(base) and t in _locations(base) else ""


def live_names(target: str | None = None) -> set[str]:
    out: set[str] = set()
    for e in allowed_for(target):
        c = check(e)
        if c["ok"] and c["found"]:
            out.update(c["paths"] if c["kind"] == "pipelines" else [c["entry"]])
    return out


def auto_ok(cmd: str, target: str | None = None) -> bool:
    """A plain line whose every program is on the list right now (the list may have grown since the run started).
    target: the run's session (HUNT_TARGET), so a freeroam run also counts the lab list."""
    names, plain = command_names(cmd)
    return plain and bool(names) and set(names) <= live_names(target)


# ---------------------------------------------------------------- asks: permbridge.py writes, HUNT answers
def _what(tool: str, inp: dict) -> str:
    for k in ("command", "file_path", "notebook_path", "path", "url", "pattern", "query"):
        if isinstance(inp.get(k), str) and inp[k]:
            return inp[k][:4000]
    return json.dumps(inp)[:4000]


def ask_new(tool: str, inp: dict, env: dict) -> str:
    """Write one question for the human (the bridge waits for <id>.answer.json). Returns its id."""
    ASKS.mkdir(parents=True, exist_ok=True)
    rid = secrets.token_hex(8)
    names, plain = command_names(inp.get("command", "")) if tool == "Bash" else ([], False)
    target = env.get("HUNT_TARGET", "")
    have = live_names(target)
    rec = {"id": rid, "pid": os.getpid(), "ppid": os.getppid(), "job": env.get("HUNT_JOB", ""),
           "target": target, "freeroam": is_freeroam(target), "agent": env.get("REQ_AGENT", ""), "tool": tool,
           "what": _what(tool, inp), "names": names, "plain": plain, "risky": {n: RISKY[n] for n in names if n in RISKY},
           "missing": [n for n in names if n not in have], "asked": time.time(), "wait": perm_wait()}
    tmp = ASKS / f".{rid}.part"
    tmp.write_text(json.dumps(rec))
    os.chmod(tmp, 0o600)
    os.replace(tmp, ASKS / f"{rid}.json")
    return rid


def _alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def asks() -> list[dict]:
    """The questions still waiting (a bridge that died takes its question with it)."""
    out = []
    for f in sorted(ASKS.glob("*.json")) if ASKS.is_dir() else []:
        if f.name.endswith(".answer.json"):
            continue
        try:
            rec = json.loads(f.read_text())
        except (OSError, ValueError):
            continue
        if not isinstance(rec, dict) or not _alive(int(rec.get("pid") or 0)):
            for x in (f, ASKS / f"{f.stem}.answer.json"):
                x.unlink(missing_ok=True)
            continue
        if not (ASKS / f"{rec['id']}.answer.json").exists():
            out.append(rec)
    return sorted(out, key=lambda r: r.get("asked", 0))


# Values that look like secrets, hidden before a command goes into session.json (the ask box still shows it all:
# the human must see what they approve). Key-shaped names with "=" or ":", then token formats that need no name.
_SECRET_KV = re.compile(r"(?i)\b([\w.-]*(?:secret|passw(?:or)?d|passwd|pwd|token|api[_-]?key|access[_-]?key(?:[_-]?id)?|"
                        r"private[_-]?key|client[_-]?key|credential|session[_-]?id|cookie)[\w.-]*['\"]?\s*[=:]\s*['\"]?)"
                        r"([^\s'\"&;,\\|)]{3,})")
_SECRET_RAW = re.compile(r"\bAKIA[0-9A-Z]{16}\b|\bgh[pousr]_[A-Za-z0-9]{20,}|\bgithub_pat_\w{20,}|\bsk-[A-Za-z0-9_-]{20,}|"
                         r"\bxox[abpr]-[\w-]{10,}|\beyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]{8,}|(?i:\bbearer\s+)[\w.~+/=-]{8,}|"
                         r"-----BEGIN [A-Z ]*PRIVATE KEY-----")


def mask(text: str) -> str:
    """Hide what looks like a secret: `aws_secret_access_key = abc…` → `aws_secret_access_key = ***`."""
    text = _SECRET_KV.sub(lambda m: m.group(1) + "***", text)
    return _SECRET_RAW.sub(lambda m: m.group(0)[:7] + "***" if m.group(0).lower().startswith("bearer") else "***", text)


def answer(payload: dict, hunts: Path | None) -> dict:
    rid = str(payload.get("id") or "")
    decision = payload.get("decision")
    msg = " ".join(str(payload.get("message") or "").split())[:500]
    if not re.fullmatch(r"[0-9a-f]{16}", rid):
        return _err("unknown question")
    if decision not in ("once", "always", "deny"):
        return _err("decision must be once, always or deny")
    rec = next((r for r in asks() if r["id"] == rid), None)
    if not rec:
        return _err("that question isn't waiting any more (answered, timed out, or the agent ended)", 404)
    if decision == "always":
        if not (rec["tool"] == "Bash" and rec["plain"] and rec["names"]):
            return _err("only Allow once fits this one: it runs code HUNT can't read ahead ($(...), $VAR, a loop variable...)")
        if is_freeroam(rec.get("target")):
            # a lab's "always" stays in the lab list: it must never unlock a tool on a bug-bounty program
            lab, _ = current_lab()
            r = save({"lab": lab + [n for n in rec["names"] if n not in lab]}, hunts)
        else:
            allow, _ = current()
            r = save({"allow": allow + [n for n in rec["names"] if n not in allow]}, hunts)
        if not r.get("ok"):
            return r
    tmp = ASKS / f".{rid}.answer.part"
    tmp.write_text(json.dumps({"id": rid, "decision": decision, "message": msg}))
    os.replace(tmp, ASKS / f"{rid}.answer.json")
    what = mask(rec["what"])
    short = what if len(what) <= 90 else what[:89] + "…"
    verb = {"once": "allowed once", "always": "allowed (always, freeroam lab list)" if rec.get("freeroam") and decision == "always"
            else "allowed (always)", "deny": "refused"}[decision]
    return {"ok": True, "id": rid, "target": rec.get("target", ""), "job": rec.get("job", ""), "ppid": rec.get("ppid"),
            "event": f"{verb}: {rec.get('agent') or 'agent'} {rec['tool']} `{short}`" + (f" ({msg})" if msg else "")}


def main(argv: list[str]) -> int:
    cmd = argv[0] if argv else "show"
    hunts = _hunts(argv)
    if cmd == "show":
        return _out(show(hunts))
    if cmd == "argv":
        i = argv.index("--target") if "--target" in argv else -1
        target = argv[i + 1] if 0 <= i < len(argv) - 1 else None
        return _out({"ok": True, "args": flags(hunts, target)})
    if cmd == "set":
        try:
            payload = json.loads(sys.stdin.read() or "{}")
        except ValueError:
            return _out(_err("the body isn't JSON"))
        if not isinstance(payload, dict):
            return _out(_err("the body must be a JSON object"))
        return _out(save(payload, hunts))
    if cmd == "asks":
        return _out({"ok": True, "asks": asks()})
    if cmd == "answer":
        try:
            payload = json.loads(sys.stdin.read() or "{}")
        except ValueError:
            return _out(_err("the body isn't JSON"))
        return _out(answer(payload if isinstance(payload, dict) else {}, hunts))
    return _out(_err(f"unknown command {cmd!r}: show, argv, set, asks or answer"))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
