#!/bin/sh
# Reproduce client-abort poisoning through the SimpleStudio proxy.
set -u
APP_LOG=/private/var/folders/d8/cghgw6kd36x8pcjp8snzkyd80000gn/T/app-s3.log
LLAMA_LOG=/private/var/folders/d8/cghgw6kd36x8pcjp8snzkyd80000gn/T/llama-app.log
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
curl -sS -X POST "$base/api/models/load" -H 'Content-Type: application/json' -d '{"name":"LFM3-1.7B-GGUF"}' | head -c 200; echo
echo "--- baseline"
curl -s -o /tmp/p-base.json -w 'HTTP %{http_code}\n' -X POST "$base/v1/chat/completions" -H 'Content-Type: application/json' -d '{"model":"x","messages":[{"role":"user","content":"Say hi."}],"max_tokens":8}'
head -c 150 /tmp/p-base.json; echo
echo "--- streamed request, client aborts after 1s"
curl -s -N --max-time 1 -X POST "$base/v1/chat/completions" -H 'Content-Type: application/json' -d '{"model":"x","messages":[{"role":"user","content":"Write a long essay about the sea."}],"stream":true,"max_tokens":500}' > /tmp/p-abort.txt
echo "curl exit=$? bytes=$(wc -c < /tmp/p-abort.txt)"
sleep 2
echo "--- next request after abort"
curl -s -o /tmp/p-after.json -w 'HTTP %{http_code} in %{time_total}s\n' -X POST "$base/v1/chat/completions" -H 'Content-Type: application/json' -d '{"model":"x","messages":[{"role":"user","content":"Say hi again."}],"max_tokens":8}'
head -c 300 /tmp/p-after.json; echo
echo "--- next streamed request after abort"
curl -s -N --max-time 10 -X POST "$base/v1/chat/completions" -H 'Content-Type: application/json' -d '{"model":"x","messages":[{"role":"user","content":"Count to three."}],"stream":true,"max_tokens":20}' > /tmp/p-after-stream.txt
echo "curl exit=$? bytes=$(wc -c < /tmp/p-after-stream.txt)"
head -c 300 /tmp/p-after-stream.txt; echo
echo "--- llama-server log tail"
tail -25 "$LLAMA_LOG"
