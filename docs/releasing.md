# Releasing @mjmx-rs/node

The native npm package is built and published from a maintainer's Apple Silicon
Mac. The project runs no CI on GitHub or GitLab, releases included. The design
and its review are in `docs/design/release-node.md`.

## One time setup

- Rust targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin
  x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc`.
- Linux: `brew install zig` and `cargo install cargo-zigbuild`. zig pins the
  glibc floor to 2.17.
- Linux tests: Docker (runs `linux/arm64` natively and `linux/amd64` under
  emulation).
- macOS Intel tests: Rosetta, `softwareupdate --install-rosetta`. The x86_64
  Node the test needs is downloaded into `dist/node-x64/` on first use, its
  checksum checked against nodejs.org.
- Windows: `cargo install cargo-xwin` and `brew install llvm` (for `clang-cl`
  and `lld-link`). xwin downloads Microsoft's CRT and Windows SDK only after you
  accept Microsoft's license by setting `XWIN_ACCEPT_LICENSE=1`.
- npm: an account with publish rights on the `@mjmx-rs` scope. The account
  enforces 2FA; npm prompts for it on every publish and dist tag change.

## A release

1. Bump every version in one commit: the workspace `Cargo.toml`,
   `crates/mjmx-wasm/package.json`, and the napi packages with
   `cd crates/mjmx-napi && npx -p @napi-rs/cli@3.7.4 napi version` after
   editing its `package.json`. `make release-check` (part of `make preflight`)
   fails until all of them match.
2. `make napi-dist`: builds the five targets into `dist/napi/<triple>/`.
3. `make napi-dist-test`: runs the napi smoke test on this Mac, on both Linux
   targets in Docker (Debian 10 with glibc 2.28, and Debian 12), and on macOS
   Intel under Rosetta; checks the Linux glibc floor; checks the Windows file
   type.
4. `make napi-stage`: copies the binaries into `crates/mjmx-napi/npm/<triple>/`
   and checks each tarball holds its binary.
5. `make napi-publish DRY_RUN=1`, then `make napi-publish`: publishes the five
   platform packages, then the root, under the `next` dist tag. A version
   already on npm is skipped, so a rerun finishes a partial publish; the first
   failure stops it. Run it in a terminal (`! make napi-publish` in a Claude Code
   session), since npm prompts for 2FA up to six times.
6. `make napi-verify`: installs `@mjmx-rs/node@next` from npm in Docker on Linux
   x64 and arm64 and on this Mac, and renders a line through the platform
   package.
7. `make napi-promote`: moves `latest` to the new version on all six packages.

## Risks

- **Windows is never run before it ships.** There is no Windows machine and no
  Wine here, so the Windows binary is only checked to be a PE32+ x86-64 DLL. A
  Windows user's first install is its real test.
- **The first release is live at once.** npm points `latest` at a new package's
  first version whatever dist tag it was published under, so the `next` then
  `latest` safety only applies from the second release on.
- Releases carry no npm provenance: provenance needs a CI identity.

## A bad release

Deprecate it (`npm deprecate @mjmx-rs/node@<version> "<reason>"`, and the same
for the platform packages) and ship a patch release. Versions are never
unpublished or reused.
