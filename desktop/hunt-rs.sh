#!/usr/bin/env bash
# HUNT window (Rust core + the screens). Called by `hunt` (80-terminal/run.sh). Rebuilds whatever changed
# (screens, then the binary), then opens the window. No browser, no HTTP server, no port.
# The window refuses to start twice (one job registry, one STOP).
#   hunt-rs.sh            open the window, detached (the terminal can be closed)
#   hunt-rs.sh --fg       open it attached to this terminal (output shown here; closing the terminal closes HUNT)
#   hunt-rs.sh --build    only (re)build, don't open
# exit 2 = this machine can't build the window yet (run.sh then starts the browser version)
set -euo pipefail
D="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"      # 80-terminal/desktop
F="$D/../frontend"
BIN="$D/target/release/hunt"
export PATH="$HOME/.cargo/bin:$PATH"

idx="$F/dist/index.html"
if [[ ! -f "$idx" ]] || [[ -n "$(find "$F/src" "$F/index.html" "$F/package.json" -newer "$idx" -print -quit 2>/dev/null)" ]]; then
  echo "[hunt] building the screens…"
  (cd "$F" && npm run build >/dev/null </dev/null) || { echo "[hunt] screen build failed: cd $F && npm run build" >&2; exit 1; }
fi

# the screens are compiled INTO the binary, so a new dist/ also means a rebuild
if [[ ! -x "$BIN" ]] || [[ -n "$(find "$D/core/src" "$D/src-tauri/src" "$D/src-tauri/tauri.conf.json" "$D/src-tauri/capabilities" \
                                  "$D/Cargo.lock" "$F/dist" -newer "$BIN" -print -quit 2>/dev/null)" ]]; then
  if ! pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
    echo "[hunt] the window needs the WebKitGTK headers once:" >&2
    echo "       sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev librsvg2-dev libxdo-dev" >&2
    echo "       (the browser version still works: hunt --old)" >&2
    exit 2
  fi
  command -v cargo >/dev/null || { echo "[hunt] cargo not found (rustup installs it in ~/.cargo/bin)" >&2; exit 2; }
  echo "[hunt] building the HUNT window (first time: several minutes)…"
  (cd "$D" && cargo build --release --locked -p hunt) || { echo "[hunt] build failed: cd $D && cargo build --release -p hunt" >&2; exit 1; }
fi

[[ "${1:-}" == "--build" ]] && { echo "[hunt] built: $BIN"; exit 0; }
[[ "${1:-}" == "--fg" ]] && { shift; exec "$BIN" "$@"; }   # stay attached to this terminal (debugging)

# Detached: its own session, so closing this terminal doesn't close HUNT. Output goes to the log.
LOG="$D/../.run/hunt-window.log"
mkdir -p "$(dirname "$LOG")"
NEW="$LOG.$$"                                         # this launch's log: a failed launch never touches the open window's log
setsid "$BIN" "$@" </dev/null >"$NEW" 2>&1 &
pid=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do                    # a window that can't start exits within a second
  if ! kill -0 "$pid" 2>/dev/null; then
    rc=0; wait "$pid" || rc=$?
    command grep -v "libEGL\|DRI2\|VMware" "$NEW" >&2; rm -f "$NEW"
    exit "$rc"
  fi
  sleep 0.1
done
mv -f "$NEW" "$LOG"                                   # the window keeps writing to it under the new name
echo "[hunt] HUNT is open (pid $pid). You can close this terminal. Window log: 80-terminal/.run/hunt-window.log"
