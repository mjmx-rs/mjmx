# Local release of @mjmx-rs/node

Implementation plan. Status: implemented (local design, round 2) (a GitHub
Actions design was reviewed first and dropped: the project runs no CI on GitHub
or GitLab; see `release-node-review.md`).

As built: `scripts/napi-verify.sh` holds the verify commands; `make
napi-pack-check` gates `napi-publish`, because `npm publish --dry-run` does not
check that `files` exist (a dry run passed with the Windows binary missing).
The darwin-arm64 and both Linux targets were built and tested here; darwin-x64
and win32 wait on Rosetta and the xwin license.

## Goal

Build `@mjmx-rs/node` for its five targets on this Mac, test every binary that
can run here, and publish the five platform packages and the root package from
this machine, with npm's own 2FA prompt. Today only the wasm package is on npm.

## Facts

Verified on this machine and in the repo:

- `crates/mjmx-napi/package.json`: `@mjmx-rs/node` 0.1.1, five `napi.targets`,
  `optionalDependencies` on each `@mjmx-rs/node-<triple>` at the same version;
  `npm/<triple>/` holds `package.json` (`main`, `files`: `mjmx.<triple>.node`)
  and `README.md`. `index.js` loads the platform package first, then
  `mjmx.<triple>.node` next to itself.
- Workspace, napi and wasm package versions are all 0.1.1.
- Installed: Rust targets for all five triples, zig 0.17.1, `cargo-zigbuild`,
  Docker 29.8.2 (runs `linux/arm64` natively and `linux/amd64` emulated; both
  `node:18` images start).
- Not installed: Rosetta (x86_64 macOS binaries do not run: "Bad CPU type"),
  `cargo-xwin`, Wine.
- `@napi-rs/cli`'s `napi artifacts --cwd crates/mjmx-napi -d artifacts` copies
  `artifacts/**/mjmx.<triple>.node` into `npm/<triple>/` (tried with dummy
  files; it also copies them next to `package.json`, which the root package's
  `files` list excludes).
- `npm view <name>@<version> version --json` exits 1 with `{"error":{"code":
  "E404"}}` when the package or version is absent (tried).
- Probed for this round: `cargo build --target x86_64-apple-darwin` links on
  this arm64 Mac (a Mach-O x86_64 dylib); `cargo zigbuild --target
  <arch>-unknown-linux-gnu.2.17` writes to `target/<arch>-unknown-linux-gnu/
  release/libmjmx_napi.so` (the `.2.17` suffix is not in the path); both need at
  most glibc 2.14 by `/usr/bin/objdump -T` (Xcode's, llvm based, reads ELF);
  both pass the smoke test in `node:18-buster` (glibc 2.28) under
  `linux/amd64` and `linux/arm64`, 26 checks each.

## Builds (`make napi-dist`)

Every binary lands in `dist/napi/<triple>/mjmx.<triple>.node` (gitignored).

| triple | command | cargo output, copied to `dist/napi/<triple>/mjmx.<triple>.node` |
| --- | --- | --- |
| darwin-arm64 | `cargo build -p mjmx-napi --release --target aarch64-apple-darwin` | `target/aarch64-apple-darwin/release/libmjmx_napi.dylib` |
| darwin-x64 | `cargo build -p mjmx-napi --release --target x86_64-apple-darwin` | `target/x86_64-apple-darwin/release/libmjmx_napi.dylib` |
| linux-x64-gnu | `cargo zigbuild -p mjmx-napi --release --target x86_64-unknown-linux-gnu.2.17` | `target/x86_64-unknown-linux-gnu/release/libmjmx_napi.so` |
| linux-arm64-gnu | `cargo zigbuild -p mjmx-napi --release --target aarch64-unknown-linux-gnu.2.17` | `target/aarch64-unknown-linux-gnu/release/libmjmx_napi.so` |
| win32-x64-msvc | `cargo xwin build -p mjmx-napi --release --target x86_64-pc-windows-msvc` | `target/x86_64-pc-windows-msvc/release/mjmx_napi.dll` (no `lib` prefix) |

Windows prerequisites (needs confirmation in phase 2, asked before): `cargo
install cargo-xwin`; LLVM's `lld-link` and `clang-cl` (`brew install llvm`,
used through cargo-xwin's documented settings); the Microsoft CRT and SDK,
which xwin downloads (several hundred MB, cached under its cache directory)
only after the license is accepted with `XWIN_ACCEPT_LICENSE=1`, which you
decide.

Pinning glibc 2.17 through zig covers every glibc distribution still in use
(RHEL 7 and later, Amazon Linux 2 and 2023, Debian 9 and later).

## Tests (`make napi-dist-test`)

- darwin-arm64: the existing smoke test (`test/smoke.mjs`) with the binary
  staged as `crates/mjmx-napi/mjmx.darwin-arm64.node`.
- linux-x64-gnu and linux-arm64-gnu (`scripts/napi-docker-smoke.sh <platform>
  <arch> <triple> <image>`, the command probed above): `docker run --rm
  --platform linux/<platform> -v "$PWD":/src:ro <image> bash -c …`, which copies
  `/src/crates/mjmx-napi` (minus any `*.node`) and `/src/fixtures` (minus
  `fixtures/plugins`) into `/work`, copies the binary to
  `/work/crates/mjmx-napi/mjmx.<triple>.node`, and runs `NODE_PATH= node
  crates/mjmx-napi/test/smoke.mjs`; no `node_modules` exists in `/work`, so
  nothing installed can stand in. Images: `node:18-buster` (glibc 2.28, the
  oldest glibc with a `node:18` image) and `node:22-bookworm`.
- glibc floor: `scripts/release-check.mjs glibc` runs `/usr/bin/objdump -T`
  (Xcode's), ceiling 2.17.
- darwin-x64: needs Rosetta (`softwareupdate --install-rosetta`, once, you run
  it) and an x86_64 Node: `scripts/napi-dist.sh` reads the newest v22 from
  `https://nodejs.org/dist/index.json`, downloads
  `node-v<version>-darwin-x64.tar.gz` and `SHASUMS256.txt` from
  `https://nodejs.org/dist/v<version>/`, checks the sum, and unpacks into
  `dist/node-x64/`; then the smoke test runs under it. Without Rosetta the
  target fails with that instruction; it is never skipped silently.
- win32-x64-msvc: **cannot run here** (no Windows, no Wine). Checked only by
  `file` output containing `PE32+ executable` and `x86-64` and `DLL`, and by
  the pack check. The risk
  is stated in `docs/releasing.md`; a Windows user's first install is the real
  test, and the `next` dist tag (below) keeps it off `latest` until then.

## Publish (you run these; npm prompts for 2FA)

- `make napi-stage`: `napi artifacts --cwd crates/mjmx-napi -d ../../dist/napi`
  into `npm/<triple>/`, then `release-check.mjs pack` on each platform dir.
- `make napi-publish`: `release-check.mjs publish <version> next`, platform
  packages first, the root last, skipping versions already on npm, stopping at
  the first failure. Two npm runners: `npm view` with stdout piped (the script
  parses its JSON) and stdin ignored; `npm publish` and `npm dist-tag` with
  stdin, stdout and stderr inherited, so npm's own 2FA prompt (an OTP prompt or
  its browser flow) reaches your terminal. Up to six prompts per release (npm's
  web flow may offer to skip 2FA for a few minutes; otherwise one per package).
  A unit test asserts which runner each npm command uses. No `--provenance`
  (it needs a CI identity). `make napi-publish DRY_RUN=1` passes `--dry-run`.
- `make napi-verify`: per platform, `docker run --rm --platform linux/<p>
  node:22-bookworm bash -c 'mkdir v && cd v && npm init -y >/dev/null && npm
  install @mjmx-rs/node@next && node -e "<check>"'`, and the same on the host,
  where `<check>` resolves `@mjmx-rs/node-<triple>` and renders one line.
- `make napi-promote`: `npm dist-tag add <name>@<version> latest` for all six
  (2FA prompts).

Run them with `! make …` in the session, or in your own terminal.

## Versioning

All packages move together (workspace `Cargo.toml`, the root and platform napi
packages, the wasm package); `napi version` syncs the napi packages, the rest
by hand; `release-check.mjs versions` enforces it (and runs in `preflight`).

## Recovery

A bad release is deprecated (`npm deprecate`) and fixed by a patch release.
Publishing under `next` and promoting after `napi-verify` keeps a broken build
off the default install, **from the second release on**: the registry points
`latest` at a new package's first version whatever tag it was published under
(needs confirmation; assume it), so the first release is live on publish. A
rerun of `napi-publish` finishes a partial publish.

## Files

| file | change |
| --- | --- |
| `scripts/release-check.mjs` | already written: `versions`, `pack`, `glibc`, `publish`; split the npm runner (piped for `view`, inherited for `publish`), drop `--provenance`, a `promote` subcommand for `dist-tag`, and the header no longer mentions a workflow |
| `scripts/test/release-check.test.mjs` | already written; the fake npm records which runner each call used; drop the provenance assertion; a `promote` test |
| `scripts/napi-dist.sh` | create: the builds and the darwin-x64 Node download (shell, so the Makefile stays readable) |
| `scripts/napi-docker-smoke.sh` | create: one platform and image per call |
| `Makefile` | `release-check` (in `preflight`, done), `napi-dist`, `napi-dist-test`, `napi-stage`, `napi-publish`, `napi-verify`, `napi-promote`; none of the cross targets join `preflight` |
| `.gitignore` | `/dist/` (staged `.node` files are already covered by `*.node`) |
| `docs/releasing.md` | create: one time setup (cargo-xwin and its license, Rosetta), the release steps, the Windows risk |
| `crates/mjmx-napi/README.md` | glibc 2.17 floor |
| `CLAUDE.md` | releases are local, no hosted CI; Planned next item updated |

## Phases

1. Script changes and tests; `make release-check`.
2. `napi-dist` and `napi-dist-test` for the targets that run now (darwin-arm64,
   both Linux); darwin-x64 and win32 once you have installed Rosetta and
   accepted the xwin license (I ask before each).
3. Stage, publish dry run, docs, commit, push.
4. The real publish, verify and promote, when you choose (you run them).

## Out of scope

Hosted CI of any kind; musl, Windows arm64 and FreeBSD targets; npm provenance
and trusted publishing (both need a CI identity); crates.io.
