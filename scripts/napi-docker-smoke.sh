#!/usr/bin/env bash
# Runs the napi smoke test for a Linux binary in Docker.
#
#   scripts/napi-docker-smoke.sh <amd64|arm64> <triple> <image>
#
# The repo is mounted read only; the package (minus any .node) and the fixtures
# (minus the plugin fixtures) are copied into /work with the binary staged as
# mjmx.<triple>.node, and no node_modules exists, so nothing installed can stand in.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
[ "$#" -eq 3 ] || { echo "usage: $0 <amd64|arm64> <triple> <image>" >&2; exit 1; }
platform="$1"
triple="$2"
image="$3"

echo "napi-docker-smoke: $triple on $image ($platform)"
docker run --rm --platform "linux/$platform" -v "$ROOT":/src:ro -e TRIPLE="$triple" "$image" bash -c '
  set -euo pipefail
  mkdir -p /work/crates
  cp -r /src/crates/mjmx-napi /work/crates/
  rm -rf /work/crates/mjmx-napi/*.node /work/crates/mjmx-napi/node_modules
  tar -C /src --exclude=fixtures/plugins -cf - fixtures | tar -C /work -xf -
  cp "/src/dist/napi/$TRIPLE/mjmx.$TRIPLE.node" "/work/crates/mjmx-napi/mjmx.$TRIPLE.node"
  echo "$(ldd --version | head -1), node $(node --version)"
  cd /work && NODE_PATH= node crates/mjmx-napi/test/smoke.mjs | tail -1
'
