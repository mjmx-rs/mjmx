# Review log: release workflow for @mjmx-rs/node

# Plan, round 1

Target: `docs/design/release-node.md`. Reviewers: implementation readiness and
zoom out (2 blockers, 10 major, 6 nits).

Blockers: the tarball check missed the README npm always packs; a 2FA bypass
token was treated as setup detail, not a decision. Major: a manual dispatch
could publish untagged; the smoke test could load a registry binary; build
paths, Windows names and shell open; artifact handoff and npm auth wiring
missing; publish loop error handling and recovery; reimplementing
`@napi-rs/cli`; repo facts mixed with external claims; glibc floor inferred;
no files table, phases, verify retry. Nits: version lockstep, preflight
relationship, workflow hygiene, toolchain extras, Node 18 coverage, detail
level.

## Resolution

Status: resolved, all fixes accepted (auto accept). The user chose a manual
first publish with `--otp` from the CI artifacts, then trusted publishing (no
stored token ever). Round 2: pack check includes `README.md`; dispatch is
always a dry run; no `node_modules` and empty `NODE_PATH` before the smoke
test; a build matrix table with paths and `shell: bash`; artifacts named
`bindings-<triple>` placed by `napi artifacts`; `registry-url` and a current
npm; an exact publish loop (E404 only means absent, stop at first failure),
publish under `next`, verify with retries, then promote to `latest`; recovery
by deprecate and patch; `napi version` for syncing; facts split from external
claims; measured glibc ceiling; files table, phases, lockstep including wasm,
workflow hygiene, Node 18 and 22 smoke legs.

# Local design, round 1

The user ruled out CI on GitHub or GitLab; the workflow was deleted and the
plan rewritten for local cross builds (zig for Linux, xwin for Windows, Docker
and Rosetta for tests, publishing from the user's terminal). Reviewer: one
implementation readiness instance (2 blockers, 5 important, 5 minor).

Blockers: the npm runner ignored stdin, so 2FA could not prompt; cargo output
paths and renames were missing. Important: `objdump` versus `llvm-objdump`;
Docker smoke details; xwin prerequisites; a first publish under `next` may
still set `latest`; darwin x64 linking unproven and the x64 Node download
unpinned. Minor: the `napi artifacts` directory, a redundant gitignore entry,
stale workflow text, `napi-verify` commands.

## Resolution

Status: resolved, all fixes accepted (auto accept). Probed locally before
round 2: darwin x64 links; zigbuild's output paths; Xcode's `objdump` reads
ELF (glibc 2.14 needed); both Linux binaries pass the smoke test on glibc 2.28
in Docker. Round 2: two npm runners with a test; the output table; Docker,
xwin and Node download details; first release caveat on `latest`; the minors.
