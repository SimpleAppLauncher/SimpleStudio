#!/bin/sh
# Verification for Phase 1–3 (frontend chat UI): real dist files, syntax checks.
set -e
cd "$(dirname "$0")/.."

fail=0

# dist files exist and are non-trivial.
for f in frontend/dist/index.html frontend/dist/app.js frontend/dist/app.css frontend/dist/markdown.js; do
    if [ ! -s "$f" ]; then
        echo "FAIL: $f missing or empty"; fail=1
    else
        echo "ok: $f ($(wc -c < "$f") bytes)"
    fi
done

# index.html references the dist scripts.
grep -q "app.js" frontend/dist/index.html || { echo "FAIL: dist/index.html missing app.js reference"; fail=1; }
grep -q "app.css" frontend/dist/index.html || { echo "FAIL: dist/index.html missing app.css reference"; fail=1; }

# JS syntax checks (real parse by node if available).
if command -v node >/dev/null 2>&1; then
    node --check frontend/dist/app.js && echo "ok: dist/app.js parses"
    node --check frontend/dist/markdown.js && echo "ok: dist/markdown.js parses"
    node --check frontend/app.js && echo "ok: frontend/app.js parses"
else
    echo "skip: node not installed"
fi

# A couple of real contract markers the chat UI should provide.
grep -qE "chat|message|messages" frontend/dist/app.js || { echo "FAIL: no chat-related code in dist/app.js"; fail=1; }
grep -q "v1/chat/completions" frontend/dist/app.js || { echo "FAIL: dist/app.js should call the chat endpoint"; fail=1; }



# Real-app integration contract (Tauri webview loads from tauri://localhost):
# API calls must be absolute and the backend port must come from the Tauri IPC.
grep -q 'http://127.0.0.1' frontend/dist/app.js || { echo "FAIL: dist/app.js must use an absolute loopback API base"; fail=1; }
grep -q 'server_status' frontend/dist/app.js || { echo "FAIL: dist/app.js must resolve the API port via server_status"; fail=1; }
grep -q 'reasoning_content' frontend/dist/app.js || { echo "FAIL: dist/app.js must render reasoning_content deltas"; fail=1; }
if grep -q 'fetch("/v1' frontend/dist/app.js; then
    echo "FAIL: relative /v1 fetch breaks under tauri://localhost"; fail=1
fi

# S2 contract: settings dialog + model load/stop controls are wired.
grep -q "/api/models/load" frontend/dist/app.js || { echo "FAIL: dist/app.js must call /api/models/load"; fail=1; }
grep -q "settings-dialog" frontend/dist/index.html || { echo "FAIL: dist/index.html must ship the settings dialog"; fail=1; }
grep -q "model-action" frontend/dist/index.html || { echo "FAIL: dist/index.html must ship the Load/Stop control"; fail=1; }
grep -q "/api/logs" frontend/dist/app.js || { echo "FAIL: dist/app.js must poll /api/logs"; fail=1; }
grep -q "logs-dialog" frontend/dist/index.html || { echo "FAIL: dist/index.html must ship the logs dialog"; fail=1; }

# Markdown XSS regression suite (source and dist).
if command -v node >/dev/null 2>&1; then
    node --test frontend/markdown_test.mjs || { echo "FAIL: markdown safety tests"; fail=1; }
fi

exit $fail
