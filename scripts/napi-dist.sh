#!/usr/bin/env bash
# Builds and tests @mjmx-rs/node for its five targets on this Mac (docs/releasing.md).
#
#   scripts/napi-dist.sh build <triple>...   build into dist/napi/<triple>/
#   scripts/napi-dist.sh test <triple>...    test a built binary where it can run
#
# Triples: darwin-arm64 darwin-x64 linux-x64-gnu linux-arm64-gnu win32-x64-msvc.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$ROOT/dist/napi"
NODE_X64="$ROOT/dist/node-x64"
GLIBC_CEILING=2.17
NODE_INDEX=https://nodejs.org/dist/index.json
NODE_MAJOR=v22

die() {
  echo "napi-dist: $*" >&2
  exit 1
}

# The rust target for a napi triple.
rust_target() {
  case "$1" in
    darwin-arm64) echo aarch64-apple-darwin ;;
    darwin-x64) echo x86_64-apple-darwin ;;
    linux-x64-gnu) echo x86_64-unknown-linux-gnu ;;
    linux-arm64-gnu) echo aarch64-unknown-linux-gnu ;;
    win32-x64-msvc) echo x86_64-pc-windows-msvc ;;
    *) die "unknown triple $1" ;;
  esac
}

# The cdylib cargo writes for a napi triple.
cdylib() {
  case "$1" in
    darwin-*) echo libmjmx_napi.dylib ;;
    linux-*) echo libmjmx_napi.so ;;
    win32-*) echo mjmx_napi.dll ;;
  esac
}

binary() {
  echo "$DIST/$1/mjmx.$1.node"
}

build() {
  local triple="$1" target
  target="$(rust_target "$triple")"
  case "$triple" in
    darwin-*)
      cargo build -p mjmx-napi --release --target "$target"
      ;;
    linux-*)
      command -v cargo-zigbuild > /dev/null || die "cargo-zigbuild not found; install with: cargo install cargo-zigbuild (and brew install zig)"
      # The .2.17 suffix pins the glibc floor; cargo still writes target/<target>/.
      cargo zigbuild -p mjmx-napi --release --target "$target.$GLIBC_CEILING"
      ;;
    win32-*)
      command -v cargo-xwin > /dev/null || die "cargo-xwin not found; see docs/releasing.md (cargo install cargo-xwin, brew install llvm, XWIN_ACCEPT_LICENSE)"
      cargo xwin build -p mjmx-napi --release --target "$target"
      ;;
  esac
  mkdir -p "$DIST/$triple"
  cp "$ROOT/target/$target/release/$(cdylib "$triple")" "$(binary "$triple")"
  echo "napi-dist: built $(binary "$triple")"
}

# Run the smoke test with `node` against a binary staged in a scratch copy of the
# package, so nothing installed can stand in for it.
smoke_local() {
  local triple="$1" node="$2" work status=0
  work="$(mktemp -d)"
  mkdir -p "$work/crates"
  rsync -a --exclude '*.node' --exclude node_modules "$ROOT/crates/mjmx-napi" "$work/crates/"
  rsync -a --exclude plugins "$ROOT/fixtures" "$work/"
  cp "$(binary "$triple")" "$work/crates/mjmx-napi/mjmx.$triple.node"
  (cd "$work" && NODE_PATH='' "$node" crates/mjmx-napi/test/smoke.mjs | tail -1) || status=$?
  rm -rf "$work"
  [ "$status" -eq 0 ] || die "$triple: smoke test failed"
}

# An x86_64 Node for darwin-x64, the newest v22, checksum checked.
node_x64() {
  if [ -x "$NODE_X64/bin/node" ]; then
    echo "$NODE_X64/bin/node"
    return
  fi
  local version tarball sums
  version="$(curl -fsSL "$NODE_INDEX" | node -e "
    const index = JSON.parse(require('fs').readFileSync(0, 'utf8'));
    process.stdout.write(index.find((r) => r.version.startsWith('$NODE_MAJOR.')).version);
  ")"
  tarball="node-$version-darwin-x64.tar.gz"
  mkdir -p "$NODE_X64"
  curl -fsSL -o "$NODE_X64/$tarball" "https://nodejs.org/dist/$version/$tarball"
  sums="$(curl -fsSL "https://nodejs.org/dist/$version/SHASUMS256.txt")"
  (cd "$NODE_X64" && grep " $tarball\$" <<< "$sums" | shasum -a 256 -c - > /dev/null) || die "checksum mismatch for $tarball"
  tar -xzf "$NODE_X64/$tarball" -C "$NODE_X64" --strip-components 1
  rm "$NODE_X64/$tarball"
  echo "$NODE_X64/bin/node"
}

run_test() {
  local triple="$1"
  [ -f "$(binary "$triple")" ] || die "$(binary "$triple") missing; run: scripts/napi-dist.sh build $triple"
  case "$triple" in
    darwin-arm64)
      smoke_local "$triple" node
      ;;
    darwin-x64)
      arch -x86_64 /usr/bin/true 2> /dev/null || die "Rosetta is not installed; run: softwareupdate --install-rosetta"
      smoke_local "$triple" "$(node_x64)"
      ;;
    linux-x64-gnu | linux-arm64-gnu)
      local platform
      platform="$([ "$triple" = linux-x64-gnu ] && echo amd64 || echo arm64)"
      node "$ROOT/scripts/release-check.mjs" glibc "$(binary "$triple")" "$GLIBC_CEILING"
      for image in node:18-buster node:22-bookworm; do
        "$ROOT/scripts/napi-docker-smoke.sh" "$platform" "$triple" "$image"
      done
      ;;
    win32-x64-msvc)
      # No Windows here: check the file type only (docs/releasing.md states the risk).
      local kind
      kind="$(file -b "$(binary "$triple")")"
      case "$kind" in
        *PE32+*x86-64*DLL*) echo "napi-dist: $triple is a PE32+ x86-64 DLL (not run: no Windows here)" ;;
        *) die "$triple: unexpected file type: $kind" ;;
      esac
      ;;
  esac
}

main() {
  local command="${1:-}"
  [ "$#" -ge 2 ] || die "usage: $0 build|test <triple>..."
  shift
  for triple in "$@"; do
    case "$command" in
      build) build "$triple" ;;
      test) run_test "$triple" ;;
      *) die "unknown command $command" ;;
    esac
  done
}

main "$@"
