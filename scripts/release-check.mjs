#!/usr/bin/env node
// Release checks for publishing @mjmx-rs/node from this machine (docs/releasing.md).
//
//   node scripts/release-check.mjs versions <version>   every package at <version>
//   node scripts/release-check.mjs pack <npm/triple dir> the platform tarball's contents
//   node scripts/release-check.mjs glibc <binary> <max> the binary's glibc floor
//   node scripts/release-check.mjs publish <version> <tag|--dry-run>
//                                                       publish the six packages in order
//   node scripts/release-check.mjs promote <version>    move `latest` to <version>
//
// Each check is a pure function (tested in scripts/test) behind a thin CLI that exits
// non zero with one line per problem.

import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const NAPI_DIR = 'crates/mjmx-napi';
const WASM_PACKAGE = 'crates/mjmx-wasm/package.json';
const PLATFORM_PREFIX = '@mjmx-rs/node-';
// Every platform tarball holds these beside the binary its `main` names.
const PACK_BASE = ['README.md', 'package.json'];

const readJson = (path) => JSON.parse(readFileSync(path, 'utf8'));

/// The `[workspace.package] version` of a Cargo.toml.
function cargoVersion(text) {
  const section = text.split(/^\[workspace\.package\]\s*$/m)[1] ?? '';
  const body = section.split(/^\[/m)[0];
  return body.match(/^version\s*=\s*"([^"]+)"/m)?.[1] ?? null;
}

/// Every place a release version lives that is not `version`, as one line each.
export function versionMismatches(root, version) {
  const problems = [];
  const expect = (where, found) => {
    if (found !== version) {
      problems.push(`${where}: ${found} (expected ${version})`);
    }
  };

  expect('Cargo.toml [workspace.package] version', cargoVersion(readFileSync(join(root, 'Cargo.toml'), 'utf8')));

  const napiPackage = `${NAPI_DIR}/package.json`;
  const napi = readJson(join(root, napiPackage));
  expect(napiPackage, napi.version);
  for (const [name, pinned] of Object.entries(napi.optionalDependencies ?? {})) {
    if (name.startsWith(PLATFORM_PREFIX)) {
      expect(`${napiPackage} optionalDependencies ${name}`, pinned);
    }
  }

  const npmDir = join(root, NAPI_DIR, 'npm');
  for (const triple of readdirSync(npmDir).sort()) {
    const path = `${NAPI_DIR}/npm/${triple}/package.json`;
    expect(path, readJson(join(root, path)).version);
  }

  expect(WASM_PACKAGE, readJson(join(root, WASM_PACKAGE)).version);
  return problems;
}

/// What is wrong with a platform tarball, from `npm pack --dry-run --json` output:
/// it must hold exactly the README, package.json and the binary `main` names.
export function packProblems(listing, pkg) {
  const files = (listing[0]?.files ?? []).map((file) => file.path);
  const wanted = [...PACK_BASE, pkg.main];
  const problems = [];
  for (const path of wanted) {
    if (!files.includes(path)) {
      problems.push(`${pkg.name}: missing ${path}`);
    }
  }
  for (const path of files) {
    if (!wanted.includes(path)) {
      problems.push(`${pkg.name}: unexpected ${path}`);
    }
  }
  return problems;
}

/// A dotted version as numbers, so 2.4 sorts below 2.34.
const parts = (version) => version.split('.').map(Number);

function compare(a, b) {
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i += 1) {
    const diff = (x[i] ?? 0) - (y[i] ?? 0);
    if (diff !== 0) {
      return diff;
    }
  }
  return 0;
}

/// The highest `GLIBC_x.y` version in `objdump -T` output, or null.
export function glibcMax(objdump) {
  const versions = [...objdump.matchAll(/GLIBC_(\d+(?:\.\d+)+)/g)].map((m) => m[1]);
  return versions.sort(compare).at(-1) ?? null;
}

/// A problem when the measured glibc floor is above `ceiling`.
export function glibcProblems(measured, ceiling) {
  return compare(measured, ceiling) > 0
    ? [`needs glibc ${measured}, above the ${ceiling} ceiling`]
    : [];
}

/// Whether `npm view <name>@<version> version --json` says the version is published:
/// `true`, `false` (an E404, the package or the version is absent), or an Error for
/// anything else, which must stop the release rather than read as absent.
export function publishedState(status, stdout) {
  if (status === 0) {
    return true;
  }
  let code = null;
  try {
    code = JSON.parse(stdout)?.error?.code ?? null;
  } catch {
    // not JSON: an unknown failure
  }
  return code === 'E404' ? false : new Error(`npm view failed (${code ?? `status ${status}`})`);
}

/// The packages in publish order: every platform package, then the root, so the
/// root's optional dependencies exist when it lands.
export function publishOrder(napiDir) {
  const platforms = readdirSync(join(napiDir, 'npm'))
    .sort()
    .map((triple) => join(napiDir, 'npm', triple));
  return [...platforms, napiDir];
}

/// How npm runs: `piped` captures stdout for parsing; `tty` hands npm the terminal,
/// so its 2FA prompt (an OTP prompt or its browser flow) reaches the user.
const PIPED = 'piped';
const TTY = 'tty';

/// Publish every package not yet at `version`, in order, stopping at the first
/// failure. `npm(args, cwd, mode) -> { status, stdout }` runs npm; `distTag` is the
/// dist tag, or null for a dry run. Returns one line per package.
export function publishAll(napiDir, version, distTag, npm) {
  const lines = [];
  for (const dir of publishOrder(napiDir)) {
    const { name } = readJson(join(dir, 'package.json'));
    const view = npm(['view', `${name}@${version}`, 'version', '--json'], dir, PIPED);
    const state = publishedState(view.status, view.stdout);
    if (state instanceof Error) {
      throw new Error(`${name}@${version}: ${state.message}`);
    }
    if (state) {
      lines.push(`${name}@${version}: already published, skipped`);
      continue;
    }
    const args = ['publish', '--access', 'public'];
    args.push(...(distTag === null ? ['--dry-run'] : ['--tag', distTag]));
    const result = npm(args, dir, TTY);
    if (result.status !== 0) {
      throw new Error(`${name}@${version}: npm publish failed (status ${result.status})`);
    }
    lines.push(`${name}@${version}: ${distTag === null ? 'dry run ok' : `published under ${distTag}`}`);
  }
  return lines;
}

/// Point `latest` at `version` on every package, in publish order, stopping at the
/// first failure.
export function promoteAll(napiDir, version, npm) {
  return publishOrder(napiDir).map((dir) => {
    const { name } = readJson(join(dir, 'package.json'));
    const result = npm(['dist-tag', 'add', `${name}@${version}`, 'latest'], dir, TTY);
    if (result.status !== 0) {
      throw new Error(`${name}@${version}: npm dist-tag failed (status ${result.status})`);
    }
    return `${name}@${version}: latest`;
  });
}

/// npm as a child process: `piped` returns its stdout, `tty` gives it the terminal.
function runNpm(args, cwd, mode) {
  const stdio = mode === TTY ? 'inherit' : ['ignore', 'pipe', 'inherit'];
  const result = spawnSync('npm', args, { cwd, encoding: 'utf8', stdio });
  return { status: result.status, stdout: result.stdout ?? '' };
}

function report(problems, ok) {
  for (const problem of problems) {
    console.error(`release-check: ${problem}`);
  }
  if (problems.length > 0) {
    process.exit(1);
  }
  console.log(`release-check: ${ok}`);
}

function main([command, ...args]) {
  const root = join(dirname(fileURLToPath(import.meta.url)), '..');
  switch (command) {
    case 'versions': {
      const [version] = args;
      report(versionMismatches(root, version), `every package is at ${version}`);
      break;
    }
    case 'pack': {
      const [dir] = args;
      const listing = JSON.parse(execFileSync('npm', ['pack', '--dry-run', '--json'], { cwd: dir, encoding: 'utf8' }));
      const pkg = readJson(join(dir, 'package.json'));
      report(packProblems(listing, pkg), `${pkg.name} packs ${PACK_BASE.length + 1} files`);
      break;
    }
    case 'glibc': {
      const [binary, ceiling] = args;
      const measured = glibcMax(execFileSync('objdump', ['-T', binary], { encoding: 'utf8' }));
      if (measured === null) {
        report([`${binary}: no GLIBC_ symbols found`], '');
      }
      report(glibcProblems(measured, ceiling), `${binary} needs glibc ${measured} (ceiling ${ceiling})`);
      break;
    }
    case 'publish': {
      const [version, tag] = args;
      if (!version || !tag) {
        report(['publish needs <version> and a dist tag or --dry-run'], '');
      }
      try {
        const lines = publishAll(join(root, NAPI_DIR), version, tag === '--dry-run' ? null : tag, runNpm);
        report([], lines.join('\n'));
      } catch (err) {
        report([err.message], '');
      }
      break;
    }
    case 'promote': {
      const [version] = args;
      if (!version) {
        report(['promote needs <version>'], '');
      }
      try {
        report([], promoteAll(join(root, NAPI_DIR), version, runNpm).join('\n'));
      } catch (err) {
        report([err.message], '');
      }
      break;
    }
    default:
      report([`unknown command ${command ?? '(none)'}; use versions, pack, glibc, publish or promote`], '');
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2));
}
