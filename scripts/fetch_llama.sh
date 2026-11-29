#!/usr/bin/env bash
# Download the llama.cpp macOS arm64 release and unpack llama-server.
set -euo pipefail

RELEASE="b12359"
ARCHIVE="llama-${RELEASE}-bin-macos-arm64.tar.gz"
URL="https://github.com/ggml-org/llama.cpp/releases/download/${RELEASE}/${ARCHIVE}"
DEST="${DEST:-${HOME}/.lmstudio/llama}"

mkdir -p "${DEST}"
cd "${DEST}"

if [[ -f "${ARCHIVE}" ]]; then
  echo "Using cached ${DEST}/${ARCHIVE}"
else
  echo "Downloading ${URL}"
  curl -fL --retry 3 --retry-delay 2 -o "${ARCHIVE}" "${URL}"
fi

tar -xzf "${ARCHIVE}"

SERVER="$(find "${DEST}" -type f -name llama-server -perm -u+x -print -quit)"
if [[ -z "${SERVER}" ]]; then
  echo "error: llama-server not found after unpacking ${DEST}/${ARCHIVE}" >&2
  exit 1
fi
chmod +x "${SERVER}"

echo "llama-server is at: ${SERVER}"
echo "${SERVER}"
