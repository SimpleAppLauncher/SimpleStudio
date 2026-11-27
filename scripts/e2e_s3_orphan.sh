#!/bin/sh
# S3 E2E part 1: load a model, check logs + pidfile, then force-quit the app.
set -u
APP_LOG=/private/var/folders/d8/cghgw6kd36x8pcjp8snzkyd80000gn/T/app-s3.log
port=""; i=0
while [ $i -lt 240 ]; do
  port=$(grep -o "API listening on 127.0.0.1:[0-9]*" "$APP_LOG" 2>/dev/null | tail -1 | sed 's/.*://')
  [ -n "$port" ] && break
  i=$((i+1)); sleep 0.5
done
[ -z "$port" ] && { echo "FAIL: no API port"; tail -20 "$APP_LOG"; exit 1; }
base="http://127.0.0.1:$port"
echo "API port $port"
echo "--- load"
curl -s -o /tmp/s3-load.json -w 'HTTP %{http_code}\n' -X POST "$base/api/models/load" -H 'Content-Type: application/json' -d '{"name":"LFM3-1.7B-GGUF"}'
python3 -c "import json;d=json.load(open('/tmp/s3-load.json'));print('loaded:',d.get('loaded',{}).get('name'),d.get('loaded',{}).get('port'))"
echo "--- pidfile"
cat "$HOME/Library/Application Support/SimpleStudio/llama.pid"; echo
LLAMA_PID=$(python3 -c "import json;print(json.load(open('$HOME/Library/Application Support/SimpleStudio/llama.pid'))['pid'])")
echo "llama pid=$LLAMA_PID"
echo "--- /api/logs (last 8)"
curl -s "$base/api/logs?limit=8" | python3 -c "import json,sys; [print(l['source'],l['line']) for l in json.load(sys.stdin)['lines']]"
echo "--- force-quit the app (SIGKILL)"
pkill -9 -f "target/debug/simple-studio"
sleep 2
if kill -0 "$LLAMA_PID" 2>/dev/null; then echo "ORPHAN CONFIRMED: llama-server $LLAMA_PID survived force-quit"; else echo "UNEXPECTED: llama-server died with the app"; fi
pgrep -fl "simple-studio" || echo "app gone"
