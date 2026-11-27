#!/bin/sh
# S3 E2E part 2: reaper on relaunch + crash reconciliation.
set -u
APP_LOG=/private/var/folders/d8/cghgw6kd36x8pcjp8snzkyd80000gn/T/app-s3b.log
OLD_PID=25008
port=""; i=0
while [ $i -lt 240 ]; do
  port=$(grep -o "API listening on 127.0.0.1:[0-9]*" "$APP_LOG" 2>/dev/null | tail -1 | sed 's/.*://')
  [ -n "$port" ] && break
  i=$((i+1)); sleep 0.5
done
[ -z "$port" ] && { echo "FAIL: no API port"; tail -30 "$APP_LOG"; exit 1; }
base="http://127.0.0.1:$port"
echo "API port $port"
echo "--- relaunch output"
grep -i "reaped" "$APP_LOG" || echo "NO REAP LINE"
echo "--- old orphan state"
if kill -0 "$OLD_PID" 2>/dev/null; then echo "FAIL: old llama $OLD_PID still alive"; else echo "old llama $OLD_PID reaped"; fi
echo "--- /api/logs contains reaped marker"
curl -s "$base/api/logs?limit=50" | python3 -c "import json,sys;ls=[l['line'] for l in json.load(sys.stdin)['lines']];print('yes' if any('reaped orphan engine' in l for l in ls) else 'NO')"
echo "--- load after reaping"
curl -s -o /tmp/s3b-load.json -w 'HTTP %{http_code}\n' -X POST "$base/api/models/load" -H 'Content-Type: application/json' -d '{"name":"LFM3-1.7B-GGUF"}'
NEW_PID=$(python3 -c "import json;print(json.load(open('$HOME/Library/Application Support/SimpleStudio/llama.pid'))['pid'])")
echo "new llama pid=$NEW_PID"
echo "--- chat works"
curl -s -o /tmp/s3b-chat.json -w 'HTTP %{http_code}\n' -X POST "$base/v1/chat/completions" -H 'Content-Type: application/json' -d '{"model":"x","messages":[{"role":"user","content":"Say hi."}],"max_tokens":8}'
echo "--- simulate engine crash (kill llama)"
kill -9 "$NEW_PID"; sleep 1
echo "models.loaded: $(curl -s "$base/api/models" | python3 -c "import json,sys;print(json.load(sys.stdin)['loaded'])")"
echo "backends: $(curl -s "$base/api/backends")"
echo "--- reload after crash"
curl -s -o /tmp/s3b-reload.json -w 'HTTP %{http_code}\n' -X POST "$base/api/models/load" -H 'Content-Type: application/json' -d '{"name":"LFM3-1.7B-GGUF"}'
echo "backends after reload: $(curl -s "$base/api/backends")"
echo "--- /api/logs has crash marker"
curl -s "$base/api/logs?limit=50" | python3 -c "import json,sys;ls=[l['line'] for l in json.load(sys.stdin)['lines']];print('yes' if any('exited unexpectedly' in l for l in ls) else 'NO')"
