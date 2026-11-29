#!/usr/bin/env bash
# HUNT terminal launcher.
#   hunt                   the HUNT window: Rust core + the screens, no browser, no port (desktop/hunt-rs.sh).
#                          Starts detached: you can close the terminal afterwards
#   hunt --fg              the window, attached to this terminal (shows its output, for debugging)
#   hunt --build           only (re)build the window, don't open it
#   hunt --old             the previous version: Python server on 127.0.0.1:7777 + your browser
#   hunt --old --no-open   … without opening the browser
#   hunt --old --dev       … backend + Vite hot reload on :5173 (while editing the screens)
set -euo pipefail
D="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
OLD=no; OPEN=yes; DEV=no; PASS=()
for a in "$@"; do
  case "$a" in
    --old) OLD=yes ;;
    --no-open) OLD=yes; OPEN=no ;;   # browser-only flags imply the old version
    --dev) OLD=yes; DEV=yes ;;
    *) PASS+=("$a") ;;
  esac
done

# Only one HUNT at a time: two would keep two job lists, and STOP would only kill the jobs of one of them.
if [[ $OLD == no ]]; then
  if [[ " ${PASS[*]-} " != *" --build "* ]] && pgrep -f 'uvicorn app.main:app --host 127.0.0.1' >/dev/null 2>&1; then
    echo "[hunt] the browser version (hunt --old) is running. Stop it first (Ctrl+C in its terminal)." >&2
    exit 1
  fi
  rc=0; "$D/desktop/hunt-rs.sh" "${PASS[@]}" || rc=$?
  [[ $rc == 2 ]] || exit $rc                  # 2 = the window can't be built on this machine yet
  echo "[hunt] starting the browser version instead (hunt --old)…" >&2
fi
if [[ -e "$D/.run/hunt-desktop.lock" ]] && command -v flock >/dev/null && ! flock -n "$D/.run/hunt-desktop.lock" true; then
  echo "[hunt] the HUNT window is open. Close it first." >&2
  exit 1
fi

# ---- the previous version: FastAPI backend + the screens in your browser
PORT="${HUNT_PORT:-7777}"
PY="$(command -v python3)"
"$PY" -c "import fastapi, uvicorn" 2>/dev/null || { echo "needs fastapi + uvicorn for $PY" >&2; exit 2; }

if [[ $DEV == yes ]]; then
  export HUNT_DEV=1
  (cd "$D/frontend" && npm run dev -- --host 127.0.0.1 --port 5173 --strictPort) &
  URL="http://127.0.0.1:5173/"
else
  idx="$D/frontend/dist/index.html"
  if [[ ! -f "$idx" ]] || [[ -n "$(find "$D/frontend/src" "$D/frontend/index.html" -newer "$idx" -print -quit 2>/dev/null)" ]]; then
    echo "[hunt] building frontend…"; (cd "$D/frontend" && npm run build >/dev/null) || { echo "[hunt] build failed: cd $D/frontend && npm run build" >&2; exit 1; }
  fi
  URL="http://127.0.0.1:$PORT/"
fi
echo "[hunt] HUNT terminal (browser version) on $URL  (Ctrl+C to quit)"
[[ $OPEN == yes ]] && ( sleep 1.5; xdg-open "$URL" >/dev/null 2>&1 || true ) &
cd "$D/backend"
exec "$PY" -m uvicorn app.main:app --host 127.0.0.1 --port "$PORT" --log-level warning
