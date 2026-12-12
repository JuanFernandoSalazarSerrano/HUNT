# HUNT

The Bloomberg-style front end of a bug bounty workspace. One keyboard-driven screen for the whole flow: start a
**hunting session** with a wizard, run the free pipelines, read the attack surface, decide approvals, move findings,
launch Claude agents, and hit STOP.

HUNT lives in the workspace as `<workspace>/80-terminal` and calls the workspace's own scripts (scope check, briefing,
pipelines, `req`, HELM rules). **[docs/CONNECTING.md](docs/CONNECTING.md)** says where to put it, what it expects
around it, what it writes, and how to install and check it. The full manual, with screenshots and animated diagrams,
is online at **https://juanfernandosalazarserrano.github.io/HUNT/manual/** (source: `docs/manual/index.html`, which
also opens offline in any browser). This README is the short version.

![The HUNT window in its four-pane layout (HOME, RECN, SURF and HITL), with numbered parts](docs/img/hunt-window.png)

1. **Status bar:** the open session, requests waiting on you, anti-bot blocks, active HELM approvals, proxies up,
   running jobs and the clock. Click HELM or Proxies to open their screen.
2. **FREE:** one-click freeroam session for a lab or CTF. Name it, optionally list targets, go — every host in scope,
   no approvals, no rate cap (AGENTS.md §13). Also on the NEW wizard's first step. Not for bug-bounty programs.
3. **STOP:** the kill switch. Creates `00-hitl/STOP` and kills every running job.
4. **Event tape:** what just happened (new hosts, blocks, waiting requests, new candidates, finished runs). Click an
   item to open the screen that explains it; hover to pause.
5. **Function keys:** one per screen. The left group works without a session, the right group needs one.
6. **Layout:** one, two or four panes, remembered for each session.
7. **Pane header:** choose which screen this pane shows. The focused pane is blue; keys and commands act on it.
8. **Pane body:** the screen itself.
9. **Command line:** type a command (`SURF`, `RUN map`…) and press Enter. Answers and errors appear at its right end.

```bash
hunt                   # = 80-terminal/run.sh: opens the HUNT window (rebuilds screens/binary if the code changed).
                       #   It runs detached: close the terminal whenever you like. Log: .run/hunt-window.log
hunt --fg              # the window attached to this terminal (its output shown here, for debugging)
hunt --build           # only rebuild the window
hunt --old             # the previous version: Python server on http://127.0.0.1:7777 + your browser
hunt --old --no-open   # … without opening the browser
hunt --old --dev       # … with Vite hot reload on :5173 while editing the screens
HUNT_GPU=1 hunt        # let WebKit use GPU compositing (off by default, see "Staying current, staying light")
```

HUNT is a native window (Tauri 2 on WebKitGTK): a Rust core does everything the Python server did, and the same
React screens are drawn inside the window. There's no browser tab, no HTTP server and no port. Only one HUNT runs at a
time (the window, or the browser version, never both). First build needs Rust (`~/.cargo/bin`) and, once:
`sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev librsvg2-dev libxdo-dev`.
If the window can't be built, `hunt` says why and starts the browser version.

## Hunting sessions
- One session per program, in **`~/Desktop/Hunts/<name>/`** (change it with `HUNTS_DIR=...`).
- `50-targets/<name>` is a **symlink** to it, so `scope-check.py`, `req`, the pipelines, `abc.py`, cron and
  the agents all work unchanged. `→ Hunts` on HOME moves an older `50-targets/` folder there.
- The **NEW** wizard writes `program.md`, `scope/` and `.secrets/targets/<name>.env` (chmod 600, never shown
  again), then reads them back through `req.parse_program` and `scope-check` to prove the guardrails see what you typed.
  Program search uses `~/Desktop/chaos-bugbounty-list.json`. Its domains are suggestions only, never scope.
- `session.json` keeps the sittings. Selecting a session opens a sitting, and **CLOSE** (or JRNL → close sitting) writes a
  journal entry: duration, commands sent to the target, approvals and finding moves made in the terminal.

## Screens
| Key | Code | What |
|---|---|---|
| F1 | HOME | sessions table, abc briefing, next moves as buttons |
| F2 | SCOP | a form for every `program.md` field (Program URL, headers, rate, status, tier, approvals, rules…) and the test accounts (replace or remove, never shown), every item with **Ignore for now** (no reminders until you untick it; guardrails unchanged), checks with a **Fix** button for each, in/out scope + `program.md` as text (history in `scope/.history/`), scope tester. Every scope or program alert elsewhere (HOME, a refused pipeline, REQ out of scope, the wizard) has **Fix in SCOP** |
| F3 | RECN | run the free pipelines (live log, kill), edit their list (`pipelines.conf`), SUMMARY.md. Tunables include `FUZZ_WORDLIST` (a picker lists SecLists, dirb, `20-resources/wordlists/` and the session's `wordlists/`, from `content.py wordlists`) and `FUZZ_MAX_HOSTS` for the **content** pipeline; ticking its `--ai` asks first. `config.json`: `routes_model`, `routes_effort` (default `low`) for `--ai` |
| F4 | SURF | live hosts (NEW / 403 / BLOCKED filters, → REQ, +HUNT, click a tech → its known CVEs), nuclei hits |
| F5 | URLS | JS endpoints, params, URLs, subdomains, CNAMEs, secret **leads** |
| F6 | HUNT | `notes/attack-surface.md` as an editable table: drag a row by its rank to reorder |
| F7 | HITL | approvals queue: **A**pprove (conditions, expiry) / **R**eject (reason) |
| F8 | FIND | candidates → validator → validated/rejected (+ lesson) → drafts → submitted |
| F9 | AGNT | launch a Claude agent: preview prompt + cost, then confirm. Permissions: what agents may run headless without asking (edit, defaults), what's always locked; commands a run had refused, with Allow buttons. **teacher** tab: a read-only agent you talk to about the other agents' work on the session (see below) |
| F10 | REQ | one request through `req` (T2 methods/bodies need an approval) |
| F11 | PAINT | sketch board: pen, eraser, 6 colors, undo (Ctrl+Z). Kept per session in the window's storage; **Save to session** writes `notes/sketches/sketch_<ts>.png` (no session: `~/Downloads/sketch_<ts>.png`) |
| F12 | HELM | the steering wheel: `00-hitl/HELM.md` (global) and `50-targets/<t>/HELM.md` (session). Every agent reads them first. Lines under `## Approvals` (`- what \| hosts \| rate`) are standing T2 approvals until you delete them; the tab shows each one's age and why a malformed line is ignored. Saving asks first and lists new approval lines. Old versions in `.helm-history/` |
| | PRXY | helper proxies and the OOB listener: every `proxy.json` under `10-tools/06-proxy/` and `10-tools/07-oob-callbacks/` (ja4 impersonator, interactsh). Start / Stop / Restart with the options it declares, state (UP, STARTING, NOT LISTENING, OUTSIDE HUNT, DIED), PID, uptime, log tail, values to copy (interactsh's callback domain), the Burp setup lines. Burp and Caido are watched only (`watch_apps` in `config.json`). Window only: `hunt --old` shows a notice |
| | ASK | questions about HUNT, or anything. Free: the manual sections matching your words appear as you type (no AI, nothing leaves the machine). **Ask Claude** sends the question and the manual (`docs/manual/index.html`) to `claude -p` with no tools, no MCP and no slash commands, in `~/.cache/hunt-ask` (outside the workspace: no files, no HELM, no secrets). The answer streams in with `§` links that open the section. Follow-ups carry the last turns; **New conversation** keeps the old one in `.run/ask/history/`. ~$0.25 for the first question, then ~1 cent while cached (Opus, low effort). `config.json`: `ask_model`, `ask_effort`, `ask_history_turns` |
| | LOGS · JRNL · NEW | agent-actions / blocks / pipeline logs · journal & sitting · wizard |

Command line (`/` to focus): `ACME SURF` · `HITL` · `RUN map` · `RUN recon-active --permute` · `FREE` (new freeroam session) · `STOP` ·
`INTEL nginx 1.18.0` (known vulnerabilities, free, from SecurityContext) · `ASK how do I …?` (opens ASK and asks Claude) ·
`LAYOUT 1|2|4` · `1`–`4` (focus pane) · `CLOSE` · `HELP`. Each pane can show any screen (click its code).

**Ctrl+F** finds text on screen, in every pane and open window (the tape excepted). Selected text is searched first.
Every match is highlighted, the current one orange ("4 of 7"); a match on a button or checkbox label outlines it, since
WebKit can't color text there. ↓/Enter next, ↑/Shift+Enter previous (wraps), Ctrl+G / Ctrl+Shift+G from anywhere,
**Aa** match case, Esc closes. SURF and URLS draw only visible rows: use their filter boxes for the whole list.

## Guardrails
- Window: no listening port at all, so nothing on the network or in a browser can reach it. The screens talk to the
  core over the window's private channel. Only HUNT's own pages load in the window. A link opens in your normal
  browser (http/https only), and anything else is refused, so a target page can never run inside HUNT.
  Strict CSP, and no popups.
- Closing the window while jobs or HUNT-started proxies run asks first. **Stop and close** stops the jobs the way STOP
  does and the proxies HUNT started (their stop signal, then SIGKILL after 5 s). Proxies started outside HUNT stay up.
- PRXY starts only what a `proxy.json` declares: its `run.sh` inside its own folder, with only its declared options
  (choices or a safe character set; never PATH, LD_*, PYTHON*…). Detached in its own session, PID and log in
  `.run/proxies/`. STOP leaves proxies up (your manual Burp traffic keeps flowing); it still halts agents and req.
- HELM is yours: the tab is the only writer besides your editor. Approval lines never cover out-of-scope hosts, T3 or
  Forbidden actions, anything while STOP exists, or what program.md bans. `req --approval HELM` checks every hop.
- Browser version (`--old`): binds to 127.0.0.1 only. Every API call needs the per-launch token (`.run/token`, chmod 600,
  injected in the page), and Host + Origin are checked, so target sites open in the same browser can't drive it.
- Runs only whitelisted jobs: the pipelines listed in `30-automation/pipelines/pipelines.conf` whose script exists, with only
  the flags their line allows (validated tunables), and fixed agent prompts. You edit that list (RECN → Edit pipelines
  or any editor); a line HUNT can't read is shown and never run. One job per
  target. STOP touches `00-hitl/STOP` and kills the whole process tree of running jobs.
- `.secrets/` is never served. The validator prompt is only `run validator on <candidate path>` plus the fixed HELM
  sentence every agent prompt ends with (`HELM first: read 00-hitl/HELM.md and 50-targets/<t>/HELM.md`).
- The terminal is **your** hand: approvals, scope edits and finding moves are human actions. Agents never call it.

## Staying current, staying light
- **Change feed.** Every 2 s the core fingerprints the files that matter (name, size, mtime) and tells the screens
  which keys changed: `global` (00-hitl, STOP, the session list, global HELM, running jobs), `proxies`, and one key
  per **area** of each session: `<t>/recon` (`recon/http`, `subdomains`, `js`, `dns`, `urls`, `params`, `waf`),
  `<t>/scans`, `<t>/notes`, `<t>/scope`, `<t>/find` (findings + reports), `<t>/meta` (files at the session root:
  program.md, SUMMARY.md, HELM.md, session.json), `<t>/runs` (blocks, terminal jobs, pipeline summaries) and
  `<t>/logs` (all of `logs/`). A screen reloads only when an area it reads changes, so a running pipeline writing its
  log every second no longer reloads SURF or re-runs `abc.py` for HOME. The map is in two places that must agree:
  `AREAS` in `core/src/events.rs` and `AREAS_OF` in `frontend/src/ui.tsx` (a query not listed there reloads on any
  change in its session). The `--old` server still sends one key per session, which the screens read as "everything".
- **Cache.** The heavy reads (SURF's hosts from every `httpx_*.jsonl`, nuclei hits, the unfiltered lists, the agent
  cost table) are kept in memory and recomputed only when one of their files changes. On a 4,000-host / 500,000-URL
  test session: SURF 1.2 s → 0.5 s on a change and ~10 ms otherwise; URLS 150 ms → ~8 ms.
- **CPU.** WebKitGTK's GPU compositing redraws the whole window on every animation frame, and without a 3D driver
  (VMs, remote desktops) that runs on the CPU: the scrolling tape alone kept ~2 cores busy. HUNT turns compositing off
  (`WEBKIT_DISABLE_COMPOSITING_MODE=1`) unless you start it with `HUNT_GPU=1`, and the tape moves in 20 steps a second.
  Idle with four panes: ~2 % CPU with the tape paused (hover it), ~12 % while it scrolls (was ~220 %).

## Agents (AGNT)
Runs `claude -p "<fixed prompt>" --output-format stream-json --verbose --max-turns N --agent <role>` from `Tools/`, so the
role file, CLAUDE.md and AGENTS.md load, plus the flags `../agentperms.py` builds:
- `--add-dir ~/Desktop/Hunts`: the session folders behind the `50-targets/<t>` symlinks.
- `--append-system-prompt`: a short note that the run is headless; don't retry or work around a refused command, list it.
- `--allowedTools …`: what agents may run without asking. Headless runs can't answer a permission prompt, so anything else
  is refused. The list is `agent_allow` in `config.json`, edited in AGNT → Permissions; without it, the defaults:
  req, `fetcherandcleaner` (reads pages through req) and the guardrail scripts, `@pipelines` (every script in pipelines.conf), read-only helpers
  (echo, date, grep, head, tail, cut, tr, wc, sha256sum), anew/uro/jq/gau/secctx and the T1 tools
  (subfinder, dnsx, httpx, tlsx, katana, cariddi, nuclei, aquatone, arjun, linkfinder, secretfinder, gotator). Each name
  becomes one rule per way it's typed (`req`, `command req`, `10-tools/bin/req`, the full path, `python3 <script>`…).
  Wrappers that run anything (`command`, `exec`, `eval`, `builtin`, `source`) can't be entries. A rule can't see flags.
  A run on a **freeroam** session (AGENTS.md §13) also gets the lab list, `agent_allow_freeroam` (defaults: nmap, sqlmap,
  dalfox, commix, ffuf, feroxbuster, gobuster, x8, wpscan, nikto, whatweb, wapiti), via `agentperms.py argv --target <t>`.
- `--disallowedTools …`, fixed: human-only files stay locked even under `acceptEdits` (`00-hitl/approved|rejected`, every
  HELM.md, program.md, scope/, findings/validated|rejected, reports/submitted, the guardrail scripts, pipelines.conf,
  `.claude/`, CLAUDE.md, AGENTS.md, MAP.md, this `config.json`, `.secrets/`), and the API keys and req's cookie jars can't
  be read (test accounts can). Claude Code also applies these to shell redirects and file commands (`mv`, `cp`), but not to a
  tool's own output option (`anew <file>`, `httpx -o`): that's why interpreters, curl and file tools aren't on the list.

- `--mcp-config` + `--permission-prompt-tool mcp__hunt__approve`: `../permbridge.py` (stdio MCP, no dependencies) answers
  every permission the rules don't settle. A plain line whose programs are all on the live list passes; anything else is
  written to `.run/asks/<id>.json` (locked for agents: read and write) and waits for the human's answer from AGNT
  (`GET /api/agents/asks`, `POST /api/agents/asks/<id>` with `{decision: once|always|deny, message}`; "always" adds the
  programs to `agent_allow`, or to `agent_allow_freeroam` when the run is on a freeroam session; every answer is a session event). `perm_wait` (seconds, default 900) caps the wait; STOP
  refuses. Jobs get `HUNT_JOB`/`HUNT_TARGET` so the question names its agent. Loops, `$(…)`, `$VAR`, heredocs, `cd` and
  `VAR=value` prefixes always ask: Claude Code can't check them ahead.

Every refused command (the result event's `permission_denials`) lands in the job's `meta.refused`: AGNT lists them with
**Allow** buttons, the job header, the tape and the session event say `N refused`, and HOME (`abc.py`) reminds you for a week.
The hunter's class is a class folder, `auto` (it picks the most logical class itself and says why) or `custom` (the
human's own words, the request's `text`: one line, at most 600 characters). Hunters run side by side (job meta
`group: hunter`, `parallel: max_hunters`, default 3): req's rate limit is shared across processes; any other job still
runs alone on its program. HUNT sets `REQ_AGENT` (`hunter-<class>`) itself.
**Continue**: every run keeps its Claude `session_id` (and `limit`, the line Claude Code printed when the usage limit cut it off) in its
job meta. `POST /api/sessions/<t>/agents` with `{resume: <job id>, dry_run|confirm}` resumes that conversation: same role and
class, current permissions, `--resume <session>`, and a prompt that makes the agent re-check STOP, HELM, HITL, its files and the
action log first. Older runs are matched by the session prefix in their saved log.
**Teacher** (`teach.py`, shared by the window, `hunt --old` and a terminal): a chat with `claude -p --agent teacher --tools
Read,Grep,Glob --strict-mcp-config` in the workspace root, one conversation per session in `.run/teach/<t>/thread.json`,
follow-ups with `--resume <session>`. No shell, network, MCP or writes; `.secrets/` and `.run/asks/` denied; `--add-dir` the
Hunts folder. Before each question it exports every AGNT run's Claude conversation (from `~/.claude/projects/`, matched like
Continue) to `.run/teach/<t>/runs/*.md`: tool calls and outputs, `agentperms.mask` on everything, outputs over 6,000 characters
cut to head + tail, files 0600, re-rendered only when the source changed. Agents launched in AGNT can't read or write
`.run/teach/` (agentperms locks). The first question carries a briefing HUNT builds from the files (runs, counts, paths); later
ones only the lines that changed. Answers are masked before they're stored. `GET /api/sessions/<t>/teacher` (+ `/info`),
`POST /api/sessions/<t>/teacher` `{q}`, `…/teacher/stop`, `…/teacher/new`; **Save to journal** is `POST /api/sessions/<t>/journal`
with `who: "teacher"`. Terminal: `python3 teach.py <t> "<question>"` (same conversation), `teach.py brief|export|argv <t>`.
`config.json`: `teacher_model` (else `model`), `teacher_effort`, `teacher_max_turns` (default 30).
Cost (USD, turns) is recorded in `logs/terminal-jobs.jsonl`. Tune `config.json`: `max_turns`, `model`, `max_hunters`, `agent_extra_args`
(default `--permission-mode acceptEdits`), `agent_direct` (`false` = the old way: a session that launches the subagent).
The shell: `python3 agentperms.py show` (or `argv`), and `echo '{"allow": ["req", "httpx"]}' | python3 agentperms.py set`
(`{"reset": true}` = back to the defaults).

## Code
`desktop/` the window. `core/` (crate `hunt-core`) is the Rust port of `backend/app/`, one module per Python file, with
the same paths, JSON and error statuses: `sessions.rs`, `programfile.rs`, `data.rs`, `hitl.rs`, `jobs.rs` (runner, live
output, tree kill), `agents.rs`, `events.rs`, `router.rs`, plus v2's `helm.rs` (read/save HELM with history; the
approval rules come from `30-automation/scripts/helm.py` through `bridge.py`) and `proxies.rs` (PRXY: `proxy.json`
discovery, start/stop/reap, port owners from `/proc`, Burp/Caido watch), and `ask.rs` (ASK: runs `../ask.py`, which
holds the manual search, the Claude run and the conversation for the window, `--old` and the shell alike), and `data.rs`'s
program routes (SCOP's Program form: run `../programmd.py`, which reads, checks and writes `program.md` field by field,
replaces test accounts in `.secrets/targets/<t>.env` and keeps the "Ignore for now" list in `session.json`,
for the window, `--old` and the shell: `programmd.py show|set <t>`), and `agents.rs`'s launch and Permissions routes (run
`../agentperms.py`: the allow list, the locks and the flags every AGNT run gets). `src-tauri/` is the window (`main.rs`: IPC commands, nav guard,
single instance, close prompt). `bridge.py` runs `scope-check`, `req.parse_program` and `abc.py`'s cost table from the
original Python, so those rules exist once. `hunt-api GET /api/...` (in `desktop/target/release/`) prints any read
endpoint as JSON for scripts; it refuses writes.
Tests: `cd desktop && cargo test --locked` (unit), plus `core/tests/drive.rs` (replays API steps against a scratch copy)
and `core/tests/v2.rs` (HELM + PRXY + pipelines + ASK + SCOP's program form: `cargo test --test v2 -- --ignored --test-threads 1` with
`HUNT_ROOT` on a scratch copy that has test proxies in `10-tools/06-proxy/test/`, and a fake `interactsh-client` and a
fake `claude` (stream-json, no login) first on PATH).
Test against a copy of the workspace: `HUNT_ROOT=<copy> HUNTS_DIR=<copy>/Hunts` (never the real `00-hitl/`). The window,
`hunt-api` and the core tests honour `HUNT_ROOT`; the `--old` server doesn't (it always serves the workspace it sits
in, and writes its token to its own `.run/`), so test it only from a full copy of `Tools/`.
`backend/app/` FastAPI (the `--old` version): `sessions.py` · `programfile.py` · `data.py` · `hitl.py` · `jobs.py` ·
`agents.py` · `helmio.py` · `askio.py` · `main.py` (PRXY there only answers "needs the window").
`frontend/src/` React 18 + Vite + TanStack Query/Table/Virtual: `App.tsx` (tape, clock, F-keys, panes, command line,
change feed), `ui.tsx` (shared parts + `AREAS_OF`), `pipes.ts` (the pipeline list from `GET /api/pipelines`, which reads
`pipelines.conf`: `core/src/pipes.rs`, and `backend/app/pipesio.py` for `--old`; RECN, HOME and `RUN` share it), `screens/*.tsx`, `find.tsx` (Ctrl+F: CSS Custom Highlight API, so React's DOM is never touched), `md.tsx` (Markdown for every file view and
answer, built as React elements with no library and no HTML: file content never becomes markup, images are never fetched,
links show where they go and only http(s) ones open, in the browser; `MdView` adds the Raw switch), `viewer.tsx` (the file
dialog that links open in, with Back), `api.ts` (window IPC, or fetch + token in the browser).
Both versions reuse `abc.py --json`, `req.parse_program`, `scope-check` and the pipelines.
JSON Lines files (`httpx_*.jsonl`, `nuclei_*.jsonl`, `blocks.jsonl`…) are split on `\n` only, never with
`splitlines`: a raw U+0085 or U+2028 inside a JSON string (a Windows-1252 "…" read as Latin-1 becomes U+0085) would
otherwise cut the record and drop it.
