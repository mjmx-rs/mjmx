// Tests for scripts/release-check.mjs: run with `node --test scripts/test`.

import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import {
  glibcMax,
  glibcProblems,
  packProblems,
  promoteAll,
  publishAll,
  publishedState,
  versionMismatches,
} from '../release-check.mjs';

const TRIPLES = ['linux-x64-gnu', 'darwin-arm64'];

/// A throwaway repo with the files the version check reads, all at `version`.
function fakeRepo(version, overrides = {}) {
  const root = mkdtempSync(join(tmpdir(), 'mjmx-release-check-'));
  const write = (path, text) => {
    mkdirSync(join(root, path, '..'), { recursive: true });
    writeFileSync(join(root, path), text);
  };
  const v = (key) => overrides[key] ?? version;
  write('Cargo.toml', `[workspace]\n\n[workspace.package]\nversion = "${v('cargo')}"\nedition = "2024"\n`);
  const optional = Object.fromEntries(
    TRIPLES.map((t) => [`@mjmx-rs/node-${t}`, overrides[`optional:${t}`] ?? version]),
  );
  write(
    'crates/mjmx-napi/package.json',
    JSON.stringify({ name: '@mjmx-rs/node', version: v('root'), optionalDependencies: optional }),
  );
  for (const t of TRIPLES) {
    write(
      `crates/mjmx-napi/npm/${t}/package.json`,
      JSON.stringify({ name: `@mjmx-rs/node-${t}`, version: overrides[`platform:${t}`] ?? version }),
    );
  }
  write('crates/mjmx-wasm/package.json', JSON.stringify({ name: '@mjmx-rs/mjmx', version: v('wasm') }));
  return root;
}

function withRepo(version, overrides, check) {
  const root = fakeRepo(version, overrides);
  try {
    check(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test('matching versions have no mismatches', () => {
  withRepo('1.2.3', {}, (root) => assert.deepEqual(versionMismatches(root, '1.2.3'), []));
});

test('each kind of mismatch is named', () => {
  const cases = [
    [{ cargo: '9.9.9' }, 'Cargo.toml'],
    [{ root: '9.9.9' }, 'crates/mjmx-napi/package.json'],
    [{ 'optional:darwin-arm64': '9.9.9' }, 'optionalDependencies @mjmx-rs/node-darwin-arm64'],
    [{ 'platform:linux-x64-gnu': '9.9.9' }, 'crates/mjmx-napi/npm/linux-x64-gnu/package.json'],
    [{ wasm: '9.9.9' }, 'crates/mjmx-wasm/package.json'],
  ];
  for (const [overrides, where] of cases) {
    withRepo('1.2.3', overrides, (root) => {
      const found = versionMismatches(root, '1.2.3');
      assert.equal(found.length, 1, JSON.stringify(found));
      assert.ok(found[0].includes(where) && found[0].includes('9.9.9'), found[0]);
    });
  }
});

const PKG = { name: '@mjmx-rs/node-darwin-arm64', main: 'mjmx.darwin-arm64.node' };
const listing = (...paths) => [{ files: paths.map((path) => ({ path })) }];

test('a valid platform tarball passes', () => {
  assert.deepEqual(packProblems(listing('README.md', 'package.json', 'mjmx.darwin-arm64.node'), PKG), []);
});

test('pack problems are reported', () => {
  const extra = packProblems(listing('README.md', 'package.json', 'mjmx.darwin-arm64.node', 'x.txt'), PKG);
  assert.ok(extra.some((p) => p.includes('x.txt')), JSON.stringify(extra));
  const missing = packProblems(listing('README.md', 'package.json'), PKG);
  assert.ok(missing.some((p) => p.includes('mjmx.darwin-arm64.node')), JSON.stringify(missing));
  const other = packProblems(listing('README.md', 'package.json', 'other.node'), PKG);
  assert.ok(other.some((p) => p.includes('other.node')), JSON.stringify(other));
});

const OBJDUMP = `
0000000000000000      DF *UND*  0000000000000000 (GLIBC_2.2.5) free
0000000000000000      DF *UND*  0000000000000000 (GLIBC_2.34) __libc_start_main
0000000000000000      DF *UND*  0000000000000000 (GLIBC_2.4) __stack_chk_fail
0000000000000000      DF *UND*  0000000000000000  GLIBC_2.18  __cxa_thread_atexit_impl
`;

test('the highest glibc version is found by numeric order', () => {
  assert.equal(glibcMax(OBJDUMP), '2.34');
  assert.equal(glibcMax('no versions here'), null);
});

test('the glibc ceiling compares numerically', () => {
  assert.deepEqual(glibcProblems('2.34', '2.35'), []);
  assert.deepEqual(glibcProblems('2.35', '2.35'), []);
  assert.equal(glibcProblems('2.36', '2.35').length, 1);
  assert.deepEqual(glibcProblems('2.4', '2.34'), []);
});

test('npm view results classify as published, absent or an error', () => {
  assert.equal(publishedState(0, '"1.2.3"'), true);
  assert.equal(publishedState(1, '{"error":{"code":"E404"}}'), false);
  assert.ok(publishedState(1, '{"error":{"code":"ETIMEDOUT"}}') instanceof Error);
  assert.ok(publishedState(1, 'not json') instanceof Error);
});

/// A fake npm: `published` names are already on the registry; `failPublish` makes
/// that package's publish fail; `viewError` makes that package's view time out.
function fakeNpm({ published = [], failPublish = null, viewError = null } = {}) {
  const calls = [];
  const modes = [];
  const npm = (args, cwd, mode) => {
    const name = JSON.parse(readFileSync(join(cwd, 'package.json'), 'utf8')).name;
    calls.push([args[0], name, ...args.slice(1)]);
    modes.push([args[0], mode]);
    if (args[0] === 'view') {
      if (name === viewError) {
        return { status: 1, stdout: '{"error":{"code":"ETIMEDOUT"}}' };
      }
      return published.includes(name)
        ? { status: 0, stdout: '"1.2.3"' }
        : { status: 1, stdout: '{"error":{"code":"E404"}}' };
    }
    return { status: name === failPublish ? 1 : 0, stdout: '' };
  };
  return { npm, calls, modes };
}

const napiDir = (root) => join(root, 'crates/mjmx-napi');
const publishes = (calls) => calls.filter((c) => c[0] === 'publish').map((c) => c[1]);

test('platform packages publish before the root, skipping published ones', () => {
  withRepo('1.2.3', {}, (root) => {
    const { npm, calls } = fakeNpm({ published: ['@mjmx-rs/node-darwin-arm64'] });
    const lines = publishAll(napiDir(root), '1.2.3', 'next', npm);
    assert.deepEqual(publishes(calls), ['@mjmx-rs/node-linux-x64-gnu', '@mjmx-rs/node']);
    assert.ok(lines[0].includes('skipped'), lines[0]);
    const publish = calls.find((c) => c[0] === 'publish');
    assert.ok(publish.includes('next') && !publish.includes('--provenance'), JSON.stringify(publish));
  });
});

test('a dry run publishes nothing for real', () => {
  withRepo('1.2.3', {}, (root) => {
    const { npm, calls } = fakeNpm();
    publishAll(napiDir(root), '1.2.3', null, npm);
    for (const call of calls.filter((c) => c[0] === 'publish')) {
      assert.ok(call.includes('--dry-run'), JSON.stringify(call));
    }
  });
});

test('a failed publish stops before the root', () => {
  withRepo('1.2.3', {}, (root) => {
    const { npm, calls } = fakeNpm({ failPublish: '@mjmx-rs/node-darwin-arm64' });
    assert.throws(() => publishAll(napiDir(root), '1.2.3', 'next', npm), /darwin-arm64.*publish failed/);
    assert.deepEqual(publishes(calls), ['@mjmx-rs/node-darwin-arm64']);
  });
});

test('a registry error stops the release instead of reading as absent', () => {
  withRepo('1.2.3', {}, (root) => {
    const { npm, calls } = fakeNpm({ viewError: '@mjmx-rs/node-darwin-arm64' });
    assert.throws(() => publishAll(napiDir(root), '1.2.3', 'next', npm), /ETIMEDOUT/);
    assert.deepEqual(publishes(calls), []);
  });
});

test('npm view is piped; publish gets the terminal for 2FA', () => {
  withRepo('1.2.3', {}, (root) => {
    const { npm, modes } = fakeNpm();
    publishAll(napiDir(root), '1.2.3', 'next', npm);
    for (const [command, mode] of modes) {
      assert.equal(mode, command === 'view' ? 'piped' : 'tty', `${command}: ${mode}`);
    }
  });
});

test('promote moves latest on every package, on the terminal', () => {
  withRepo('1.2.3', {}, (root) => {
    const { npm, calls, modes } = fakeNpm();
    promoteAll(napiDir(root), '1.2.3', npm);
    assert.deepEqual(
      calls.map((c) => c.join(' ')),
      [
        'dist-tag @mjmx-rs/node-darwin-arm64 add @mjmx-rs/node-darwin-arm64@1.2.3 latest',
        'dist-tag @mjmx-rs/node-linux-x64-gnu add @mjmx-rs/node-linux-x64-gnu@1.2.3 latest',
        'dist-tag @mjmx-rs/node add @mjmx-rs/node@1.2.3 latest',
      ],
    );
    assert.ok(modes.every(([, mode]) => mode === 'tty'));
  });
});

test('a failed promote stops', () => {
  withRepo('1.2.3', {}, (root) => {
    const { npm, calls } = fakeNpm({ failPublish: '@mjmx-rs/node-darwin-arm64' });
    assert.throws(() => promoteAll(napiDir(root), '1.2.3', npm), /darwin-arm64.*dist-tag failed/);
    assert.equal(calls.length, 1);
  });
});
