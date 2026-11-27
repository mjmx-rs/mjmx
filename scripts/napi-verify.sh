#!/usr/bin/env bash
# Installs @mjmx-rs/node@next from npm and renders a line: in Docker on Linux x64 and
# arm64, and on this Mac. The platform package must resolve (not a fallback).
#
#   scripts/napi-verify.sh [dist tag or version, default next]
set -euo pipefail

SPEC="@mjmx-rs/node@${1:-next}"
IMAGE=node:22-bookworm
# Both scripts below run in another shell, so their $ must not expand here.
# shellcheck disable=SC2016
# The platform package must resolve, and a render returns the text.
CHECK='
  const triple = process.platform === "linux" ? `linux-${process.arch}-gnu` : `${process.platform}-${process.arch}`;
  require.resolve(`@mjmx-rs/node-${triple}`);
  const html = require("@mjmx-rs/node").render("<mjml><mj-body><mj-section><mj-column><mj-text>ok</mj-text></mj-column></mj-section></mj-body></mjml>");
  if (!html.includes("ok")) { throw new Error("render returned no text"); }
  console.log(`${triple}: renders`);
'
# shellcheck disable=SC2016
INSTALL='mkdir v && cd v && npm init -y > /dev/null && npm install --silent "$SPEC" && node -e "$CHECK"'

for platform in amd64 arm64; do
  docker run --rm --platform "linux/$platform" -e SPEC="$SPEC" -e CHECK="$CHECK" "$IMAGE" bash -c "$INSTALL"
done

work="$(mktemp -d)"
(cd "$work" && SPEC="$SPEC" CHECK="$CHECK" bash -c "$INSTALL")
rm -rf "$work"
