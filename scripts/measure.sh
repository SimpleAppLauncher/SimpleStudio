#!/bin/sh
# Read-only resource snapshot for the SimpleStudio budget.
# Usage: scripts/measure.sh [PID]
set -eu

PID="${1:-}"
ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"

if [ -z "$PID" ]; then
  PID="$(pgrep -f 'SimpleStudio|simple-studio' 2>/dev/null | head -n 1 || true)"
fi

if [ -n "$PID" ]; then
  RSS_KB="$(ps -o rss= -p "$PID" 2>/dev/null | tr -d ' ' || true)"
  if [ -n "$RSS_KB" ]; then
    awk -v k="$RSS_KB" -v p="$PID" 'BEGIN {
      printf "SimpleStudio RSS: %.1f MB (pid %s)\n", k / 1024, p
    }'
  else
    printf 'No running process for pid %s\n' "$PID"
  fi
else
  printf 'No SimpleStudio process found — pass a PID to measure RSS.\n'
fi

printf '\nProject storage:\n'
du -sh "$ROOT" 2>/dev/null || true

printf '\nBackend / model directories (if present):\n'
for dir in \
  "$HOME/.lmstudio/models" \
  "$HOME/.cache/huggingface" \
  "$HOME/.ollama/models" \
  "$HOME/.cache/lm-studio"
do
  if [ -d "$dir" ]; then
    du -sh "$dir" 2>/dev/null || true
  fi
done

printf '\nTargets: idle RAM <= 200 MB, idle storage <= 300 MB (assets/budget.md)\n'
