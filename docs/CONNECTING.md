# Connecting HUNT to your workspace

HUNT is the front end of a bug bounty workspace. It doesn't hold the rules or the engines itself: scope checks,
the agent briefing, the pipelines, the `req` requester and the approval files all live in the workspace, as plain
files and scripts, and HUNT calls them. This page says where HUNT must sit, what it expects to find around it, what
it writes back, and how to check that it's connected.

## 1. Where HUNT goes

HUNT lives in a folder called **`80-terminal`** at the top of the workspace:

```
<workspace>/                    e.g. ~/Desktop/Tools
├── 00-hitl/                    approvals, STOP, HELM
├── 10-tools/                   req, proxies, bug-class folders, bin/
├── 30-automation/              scope-check, abc briefing, HELM rules, pipelines
├── 40-agents/ 60-knowledge/    validator ledger, lessons
├── 50-targets/<t> → ~/Desktop/Hunts/<t>
├── .claude/ CLAUDE.md AGENTS.md
└── 80-terminal/                ← this repository
```

```bash
cd <workspace>
git clone https://github.com/JuanFernandoSalazarSerrano/HUNT.git 80-terminal
```

The folder name and place matter. Each part of HUNT finds the workspace from its own location:

| Part | Finds the workspace as | Can be overridden |
|---|---|---|
| the window and `hunt-api` (Rust) | three folders above `desktop/core`, fixed when it's built | yes: `HUNT_ROOT=<workspace>` at run time |
| `desktop/bridge.py` | two folders above itself | follows the window (it runs `<HUNT_ROOT>/80-terminal/desktop/bridge.py`) |
| the browser version, `hunt --old` | three folders above `backend/app` | no: it always uses the workspace it sits in |

If you move the workspace, rebuild (`hunt --build`) or run the window with `HUNT_ROOT` set.

## 2. What HUNT uses in the workspace

Missing pieces don't stop the window from opening; the screen that needs them shows an error instead.

| Path in the workspace | HUNT uses it for | Screen |
|---|---|---|
| `00-hitl/pending/`, `approved/`, `rejected/` | the approval queue; your decisions move files between them | HITL, status bar |
| `00-hitl/STOP` | the kill switch: HUNT creates and removes it, and refuses to start jobs while it exists | STOP button |
| `00-hitl/HELM.md`, `50-targets/<t>/HELM.md` (+ `.helm-history/`) | steering text and standing approval lines | HELM, HOME, status bar |
| `50-targets/<t>/` (a symlink to `~/Desktop/Hunts/<t>/`) | one folder per program: `program.md`, `scope/`, `recon/`, `scans/`, `findings/`, `reports/`, `notes/`, `logs/`, `SUMMARY.md`, `session.json` | every session screen |
| `30-automation/scripts/abc.py` | the session list, the briefing and next moves (`abc.py --json`), the agents' cost table | HOME, AGNT |
| `30-automation/scripts/scope-check.py` | the one scope implementation (through `bridge.py`) | SCOP tester, NEW wizard |
| `30-automation/scripts/helm.py` | the HELM approval-line rules (through `bridge.py`) | HELM |
| `30-automation/scripts/new-target.sh` (+ `50-targets/_template/`) | creates a session folder | NEW wizard |
| `30-automation/pipelines/pipelines.conf` | **the list of pipelines HUNT may start**: `name \| tier \| label \| options \| what`, one per line, read on every use (no rebuild). Edited by you in any editor or in RECN (old versions in `.history/`) | RECN, `RUN`, HOME |
| `30-automation/pipelines/<name>.sh` | the free pipelines; HUNT starts one only if `pipelines.conf` lists it and the script exists, with only the flags its line allows | RECN, `RUN`, HOME |
| `30-automation/scripts/pipes.py` | the Python reader of `pipelines.conf` (the old server and `abc.py` use it; the window reads the file with the same rules in Rust) | `hunt --old` |
| `30-automation/pipelines/vulnintel.py intel <what>` (+ `10-tools/bin/secctx`, `20-resources/configs/vuln-intel-map.txt`) | one SecurityContext lookup as text: a CVE, `vendor:product@version`, `eco/package@version`, `owner/repo` or a technology name and version. Only the query leaves the machine | `INTEL` command, SURF tech chips |
| `30-automation/pipelines/content.py <t> wordlists` | the wordlists RECN offers for `FUZZ_WORDLIST` (path, label, lines): SecLists Web-Content and its `api/`, dirb, `20-resources/wordlists/{content,api,custom}`, the session's `wordlists/`. The same file decides, when `content.sh` runs, which lists are allowed | RECN (`GET /api/sessions/<t>/wordlists`) |
| `10-tools/09-utils/req/req.py` | `req.parse_program`: reads `program.md` back the way every tool will (through `bridge.py`) | NEW wizard, SCOP |
| `50-targets/<t>/program.md` (through `80-terminal/programmd.py`) | SCOP's Program form: every field, the checks behind its Fix buttons, and saves that change only the edited lines (+ a change-log line, old version in `scope/.history/`) | SCOP |
| `10-tools/bin/req` | sends REQ's request, with the program's rate, headers and approvals | REQ |
| `10-tools/06-proxy/**/proxy.json`, `10-tools/07-oob-callbacks/**/proxy.json` | the helper proxies and the OOB listener HUNT may start | PRXY |
| `10-tools/05-vuln-classes/<class>/` | the bug classes offered for a hunter run | AGNT |
| `.claude/agents/`, `CLAUDE.md`, `AGENTS.md` | AGNT runs `claude -p --agent <role>` in the workspace root, so Claude Code loads them | AGNT |
| `~/.claude/projects/` (or `$CLAUDE_CONFIG_DIR/projects/`) | read only: AGNT's **Continue** checks that a run's conversation still exists before `claude -p … --resume <session>`; the **teacher** exports AGNT runs' conversations from it (masked) | AGNT |
| `80-terminal/teach.py` (+ `.claude/agents/teacher.md`, `40-agents/roles/teacher.md`) | AGNT's teacher: `claude -p --agent teacher --tools Read,Grep,Glob`, one conversation per session in `80-terminal/.run/teach/<t>/` (exported agent conversations in `runs/`, locked for agents). `GET /api/sessions/<t>/teacher` (+ `/info`), `POST /api/sessions/<t>/teacher` `{q}`, `…/stop`, `…/new` | AGNT, FIND, command line `TEACH` |
| `80-terminal/permbridge.py` | every AGNT run's permission tool (`--permission-prompt-tool`): questions in `80-terminal/.run/asks/`, answered in AGNT (`GET /api/agents/asks`, `POST /api/agents/asks/<id>`) | AGNT, status bar |
| `80-terminal/agentperms.py` | the flags every AGNT run gets: `--add-dir` (the Hunts folder), the headless note, `--allowedTools` from `config.json` → `agent_allow` (or the defaults), the fixed `--disallowedTools` locks; `show`/`set` behind AGNT → Permissions (`GET`/`PUT /api/agents/permissions`, old versions in `80-terminal/.config-history/`) | AGNT |
| `40-agents/validator-ledger.csv` | records your outcome when you move a finding | FIND |
| `60-knowledge/lessons-learned/` | receives the lesson you type when rejecting a finding | FIND |
| `.secrets/targets/<t>.env` | the wizard writes test accounts there (chmod 600), and SCOP replaces or removes them (only the `ACCOUNT_<A|B>_*` lines of the account changed). Only whether each is set is read back; the values are never shown | NEW wizard, SCOP |
| `~/Desktop/Hunts/` (`HUNTS_DIR`) | where session folders are created | NEW, HOME |
| `~/Desktop/chaos-bugbounty-list.json` (`CHAOS_LIST`) | optional: program search in the wizard (suggestions only, never scope) | NEW wizard |

## 3. What HUNT writes

HUNT is your hand: it writes only where a human action belongs.

- `00-hitl/approved/`, `00-hitl/rejected/` (with your decision, conditions and expiry), `00-hitl/STOP`
- the HELM files and their `.helm-history/`
- `30-automation/pipelines/pipelines.conf` when you save it in RECN (the old version goes to `.history/`)
- in a session: `program.md` (SCOP's form or text tab; the form adds a change-log line) and `scope/` (old versions in
  `scope/.history/`), `session.json` (sittings, the activity log, and SCOP's "Ignore for now" list under `ignored`;
  `abc.py` reads that list to leave those reminders out),
  `notes/journal.md`, `notes/attack-surface.md` (HUNT screen), `notes/sketches/`, finding moves between the
  `findings/` and `reports/` folders, and `logs/terminal-jobs.jsonl` (every job it ran, with cost)
- inside this repository: `.run/` (the single-instance lock, the window log, proxy PIDs and logs, and `ask/`: ASK's
  conversation, its history and the manual's index)
- `~/.cache/hunt-ask/`: an empty folder ASK runs `claude` in, so Claude Code loads nothing from the workspace

It never edits `scope-check.py`, `hitl-request.sh` or anything under `.secrets/` except the test-account file `.secrets/targets/<t>.env` (the wizard creates it, SCOP changes the accounts you type).

## 4. Requirements

| For | Needs |
|---|---|
| the window | Rust (`rustup`, in `~/.cargo/bin`) and, once: `sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev librsvg2-dev libxdo-dev` |
| the screens | Node.js and npm: `cd 80-terminal/frontend && npm ci` once after cloning |
| the workspace scripts | Python 3; `req` needs `curl_cffi` to send requests |
| the agents (AGNT) | Claude Code's `claude` command on PATH, or its full path as `claude_bin` in `config.json` |
| ASK's answers | the same `claude`, logged in. ASK's manual search needs nothing |
| `hunt --old` only | Python `fastapi` and `uvicorn` |

## 5. Install

```bash
cd <workspace>
git clone https://github.com/JuanFernandoSalazarSerrano/HUNT.git 80-terminal
(cd 80-terminal/frontend && npm ci)
ln -sfn ../../80-terminal/run.sh 10-tools/bin/hunt         # the `hunt` command
ln -sfn 80-terminal/docs/manual MANUAL                      # the manual at its workspace path: xdg-open MANUAL/index.html
export PATH="<workspace>/10-tools/bin:$PATH"               # add this line to ~/.zshrc too
hunt --build                                                # first build: several minutes
hunt
```

`hunt` rebuilds the screens or the window by itself whenever their code is newer than the build. If the WebKit
libraries are missing, it says so and starts the browser version instead.

## 6. Settings

Environment variables:

| Variable | Default | Effect |
|---|---|---|
| `HUNT_ROOT` | the workspace HUNT was built in | use another workspace (a test copy, for instance); window and `hunt-api` only |
| `HUNTS_DIR` | `~/Desktop/Hunts` | where session folders live |
| `CHAOS_LIST` | `~/Desktop/chaos-bugbounty-list.json` | the program list the wizard searches |
| `HUNT_GPU` | unset | `1` lets WebKit use GPU compositing (off by default: without a 3D driver it costs about two CPU cores) |
| `HUNT_PORT` | `7777` | the port of `hunt --old` |

`config.json`: `claude_bin` (the `claude` command), `max_turns`, `model` (empty = Claude Code's default),
`agent_extra_args` (default `--permission-mode acceptEdits`), `agent_allow` (what AGNT agents may run without asking; edit it
in AGNT → Permissions; missing = the defaults), `agent_direct` (default `true`: `claude --agent <role>`), `max_hunters` (hunters that may run side by side on one program,
default 3, 1 to 10), `perm_wait` (seconds an agent waits for your answer to a permission question, default 900), `watch_apps` (apps PRXY only watches, such as Burp
and Caido: a process name pattern and a port), and for ASK `ask_model` (empty = Claude Code's default), `ask_effort`
(default `low`) and `ask_history_turns` (earlier questions and answers sent along, default 6), and for AGNT's teacher
`teacher_model` (empty = `model`), `teacher_effort` and `teacher_max_turns` (default 30), and for the content pipeline's `--ai` `routes_model` (empty = Claude Code's default) and `routes_effort` (default `low`); `content.sh` reads them itself, like `claude_bin`.

## 7. Check the connection

```bash
80-terminal/desktop/target/release/hunt-api GET /api/state      # "root" must be your workspace
80-terminal/desktop/target/release/hunt-api GET /api/sessions   # your programs, as HOME shows them
```

`hunt-api` prints what any screen would show, as JSON, and refuses anything that writes.

```bash
80-terminal/desktop/target/release/hunt-api GET /api/pipelines  # what RECN lists; "errors" names any line it can't read
30-automation/scripts/pipes.py check                              # the same check from a terminal (exit 1 on a problem)
```

## 8. Testing on a copy

Never test against the real workspace: approvals, STOP and HELM are live there.

```bash
rsync -a --exclude .secrets --exclude 80-terminal/.run <workspace>/ /tmp/ws/     # no keys in the copy
rsync -a ~/Desktop/Hunts/ /tmp/ws/Hunts/
# the session links are absolute (50-targets/acme -> ~/Desktop/Hunts/acme): point them at the copy,
# or the "copy" would still write into your real sessions
for l in /tmp/ws/50-targets/*; do [ -L "$l" ] && ln -sfn "/tmp/ws/Hunts/$(basename "$l")" "$l"; done
ls -l /tmp/ws/50-targets/                                                        # check: every link ends in /tmp/ws/Hunts
export HUNT_ROOT=/tmp/ws HUNTS_DIR=/tmp/ws/Hunts
cd <workspace>/80-terminal/desktop && cargo test --locked             # unit tests
cargo test --test v2 -- --ignored --test-threads 1                     # HELM + PRXY + pipelines + ASK, writes files in the copy
```

The v2 test also needs test proxies in the copy's `10-tools/06-proxy/test/` and a fake `interactsh-client` first
on PATH (see the README's Code section).

The v2 test refuses to run when `HUNT_ROOT` points inside the workspace the code was built in.
