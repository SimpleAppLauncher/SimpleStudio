#!/bin/sh
# First-run smoke test for the 60-second promise.
#
# Starts a real SimpleStudio app with a temporary HOME, completes onboarding,
# loads a locally installed GGUF, sends one chat message, and fails if the
# whole path takes longer than 60 seconds. This measures "the model is already
# on disk"; downloading a model from Hugging Face is outside the 60 seconds.
#
# Usage:
#   ./scripts/first_run_smoke.sh
#   SIMPLESTUDIO_REAL_GGUF=/path/model.gguf ./scripts/first_run_smoke.sh
#
# Requires: macOS, a local llama-server, and at least one supported GGUF.

set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
BIN=${SIMPLESTUDIO_BIN:-"$ROOT/target/debug/simple-studio"}
PORT=${SIMPLESTUDIO_SMOKE_PORT:-19434}
LLAMA_PORT=$((PORT + 1))

find_llama() {
    if [ -n "${SIMPLESTUDIO_LLAMA_SERVER:-}" ]; then
        printf '%s\n' "$SIMPLESTUDIO_LLAMA_SERVER"
        return
    fi
    for candidate in "$ROOT/assets/llama/llama-server" "$HOME"/.lmstudio/llama/*/llama-server; do
        if [ -x "$candidate" ]; then
            printf '%s\n' "$candidate"
            return
        fi
    done
}

LLAMA=$(find_llama || true)
if [ -z "${LLAMA:-}" ] || [ ! -x "$LLAMA" ]; then
    echo "SKIP: no llama-server found; set SIMPLESTUDIO_LLAMA_SERVER" >&2
    exit 0
fi

MODEL_DIR=${SIMPLESTUDIO_MODEL_DIR:-"$HOME/.lmstudio/models"}
if [ -n "${SIMPLESTUDIO_REAL_GGUF:-}" ]; then
    MODEL_DIR=$(dirname "$SIMPLESTUDIO_REAL_GGUF")
fi
if [ ! -d "$MODEL_DIR" ]; then
    echo "SKIP: model directory not found: $MODEL_DIR" >&2
    exit 0
fi

echo "Building debug app..."
(cd "$ROOT" && cargo build)

TMP=$(mktemp -d "${TMPDIR:-/tmp}/simplestudio-first-run.XXXXXX")
APP_PID=""
cleanup() {
    if [ -n "$APP_PID" ]; then
        kill "$APP_PID" 2>/dev/null || true
        wait "$APP_PID" 2>/dev/null || true
    fi
    if command -v lsof >/dev/null 2>&1; then
        for pid in $(lsof -ti "tcp:$LLAMA_PORT" 2>/dev/null || true); do
            kill "$pid" 2>/dev/null || true
        done
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT INT TERM

mkdir -p "$TMP/Library/Application Support/SimpleStudio"
python3 - "$TMP" "$MODEL_DIR" "$LLAMA" "$PORT" "$LLAMA_PORT" <<'PY'
import json
import pathlib
import sys

home, model_dir, llama, port, llama_port = sys.argv[1:]
settings = {
    "theme": "auto",
    "port": int(port),
    "host": "127.0.0.1",
    "model_dirs": [model_dir],
    "server_running": False,
    "server_port": int(port),
    "llama_server_path": llama,
    "llama_port": int(llama_port),
    "llama_threads": 4,
    "auto_start_llama": False,
    "mlx_python_path": None,
    "mlx_port": int(port) + 2,
    "auto_start_mlx": False,
    "user_kind": "unset",
    "onboarded": False,
}
path = pathlib.Path(home) / "Library/Application Support/SimpleStudio/settings.json"
path.write_text(json.dumps(settings, indent=2))
PY

BASE="http://127.0.0.1:$PORT"
START=$(python3 -c 'import time; print(time.time())')

HOME="$TMP" SIMPLESTUDIO_PORT="$PORT" SIMPLESTUDIO_LLAMA_PORT="$LLAMA_PORT" \
    "$BIN" >"$TMP/app.log" 2>&1 &
APP_PID=$!

wait_for() {
    label=$1
    shift
    i=0
    while ! "$@" >/dev/null 2>&1; do
        i=$((i + 1))
        if [ "$i" -gt 300 ]; then
            echo "FAIL: timed out waiting for $label" >&2
            tail -40 "$TMP/app.log" >&2 || true
            exit 1
        fi
        sleep 0.2
    done
}

wait_for "the local UI" curl -fsS "$BASE/"

MODEL_NAME=$(curl -fsS "$BASE/api/models" | python3 -c '
import json, sys
models = json.load(sys.stdin).get("models", [])
runnable = [
    m for m in models
    if m.get("format") == "gguf"
    and m.get("runnable")
    and m.get("size", 0) >= 500_000_000
    and "adapter" not in m.get("name", "").lower()
]
if runnable:
    print(min(runnable, key=lambda m: m.get("size", 0))["name"])
')
if [ -z "$MODEL_NAME" ]; then
    echo "SKIP: no runnable GGUF in $MODEL_DIR" >&2
    exit 0
fi

ONBOARD=$(curl -fsS "$BASE/")
if ! printf '%s' "$ONBOARD" | grep -q 'class="onboarding-detected"'; then
    echo "FAIL: setup did not detect local models" >&2
    exit 1
fi
if ! printf '%s' "$ONBOARD" | grep -q 'name="start_model"'; then
    echo "FAIL: setup did not offer to start the detected model" >&2
    exit 1
fi

curl -fsS -L -o "$TMP/chat.html" \
    --data-urlencode "kind=nontechnical" \
    --data-urlencode "start_model=$MODEL_NAME" \
    "$BASE/ui/onboarding"

i=0
while :; do
    LOADED=$(curl -fsS "$BASE/api/models" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("loaded") is not None)' 2>/dev/null || echo False)
    [ "$LOADED" = "True" ] && break
    i=$((i + 1))
    if [ "$i" -gt 300 ]; then
        echo "FAIL: model did not load within 60s" >&2
        tail -40 "$TMP/app.log" >&2 || true
        exit 1
    fi
    sleep 0.2
done
LOADED_AT=$(python3 -c 'import time; print(time.time())')

CHAT_URL=$(curl -fsS -L -o "$TMP/reply.html" -w '%{url_effective}' \
    --data-urlencode "message=Reply with one short sentence: hello" \
    "$BASE/ui/chat")
REPLY_AT=$(python3 -c 'import time; print(time.time())')

if grep -q 'notice-error' "$TMP/reply.html"; then
    echo "FAIL: chat returned an error notice" >&2
    tail -40 "$TMP/app.log" >&2 || true
    exit 1
fi
if ! grep -q 'Reply with one short sentence' "$TMP/reply.html"; then
    echo "FAIL: the sent message was not saved" >&2
    exit 1
fi
if ! grep -q 'class="message assistant"' "$TMP/reply.html"; then
    echo "FAIL: no assistant reply was saved" >&2
    exit 1
fi

python3 - "$START" "$LOADED_AT" "$REPLY_AT" "$MODEL_NAME" <<'PY'
import sys
start, loaded, reply, model = map(str, sys.argv[1:])
start, loaded, reply = float(start), float(loaded), float(reply)
total = reply - start
print(f"Model: {model}")
print(f"Launch to first chat reply: {total:.1f}s")
print(f"  launch to model loaded: {loaded - start:.1f}s")
print(f"  model loaded to reply: {reply - loaded:.1f}s")
if total > 60:
    print("FAIL: first-run path exceeded 60 seconds", file=sys.stderr)
    sys.exit(1)
print("PASS: first-run path is under 60 seconds")
PY
