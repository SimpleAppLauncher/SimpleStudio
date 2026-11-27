#!/bin/sh
# S2 end-to-end: real app -> /api/models -> load LFM3 -> chat -> unload.
set -u
LOG=/private/var/folders/d8/cghgw6kd36x8pcjp8snzkyd80000gn/T/simple-run.log
port=""
i=0
while [ $i -lt 240 ]; do
  port=$(grep -o "API listening on 127.0.0.1:[0-9]*" "$LOG" 2>/dev/null | tail -1 | sed 's/.*://')
  [ -n "$port" ] && break
  i=$((i+1)); sleep 0.5
done
if [ -z "$port" ]; then echo "FAIL: API port never logged"; tail -20 "$LOG"; exit 1; fi
base="http://127.0.0.1:$port"
echo "API port: $port"

echo "--- /api/models (before)"
curl -fsS "$base/api/models" | python3 -c 'import json,sys; d=json.load(sys.stdin); print("loaded:", d["loaded"]); [print(m["name"], m["format"], "runnable=" + str(m["runnable"]), (m["reason"] or "")[:50]) for m in d["models"]]'

echo "--- load LFM3-1.7B-GGUF"
curl -sS -o /tmp/load.json -w "HTTP %{http_code}\n" -X POST "$base/api/models/load" -H 'Content-Type: application/json' -d '{"name":"LFM3-1.7B-GGUF"}'
python3 -c 'import json;d=json.load(open("/tmp/load.json"));print("ok:",d.get("ok"),"loaded:",(d.get("loaded") or {}).get("name"),"error:",d.get("error"))'

echo "--- /api/models (after load)"
curl -fsS "$base/api/models" | python3 -c 'import json,sys; d=json.load(sys.stdin); l=d["loaded"] or {}; print("loaded:", l.get("name"), "port:", l.get("port"), "started:", l.get("started_at"))'

echo "--- chat (streamed, first tokens)"
curl -sS -N -X POST "$base/v1/chat/completions" -H 'Content-Type: application/json' \
  -d '{"model":"LFM3-1.7B-GGUF","messages":[{"role":"user","content":"Say hello in five words."}],"stream":true,"max_tokens":40}' \
  | head -c 600; echo

echo "--- load while loaded (expect 409)"
curl -sS -o /tmp/again.json -w "HTTP %{http_code}\n" -X POST "$base/api/models/load" -H 'Content-Type: application/json' -d '{"name":"LFM3-1.7B-GGUF"}'
head -c 200 /tmp/again.json; echo

echo "--- unload"
curl -fsS -X POST "$base/api/models/unload" -H 'Content-Type: application/json' -d '{}'; echo

echo "--- chat after unload (expect 409 no_model)"
curl -sS -o /tmp/chat409.json -w "HTTP %{http_code}\n" -X POST "$base/v1/chat/completions" -H 'Content-Type: application/json' -d '{"model":"x","messages":[{"role":"user","content":"hi"}]}'
cat /tmp/chat409.json; echo

echo "--- /api/backends"
curl -fsS "$base/api/backends"; echo
