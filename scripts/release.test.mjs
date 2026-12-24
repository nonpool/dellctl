import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { archiveName, releaseVersion, verifyArtifacts } from './release.mjs';

test('release tags must match the Cargo package version', () => {
  assert.equal(releaseVersion('v0.3.0', '0.3.0'), '0.3.0');
  assert.equal(releaseVersion('v0.4.0-rc.1', '0.4.0-rc.1'), '0.4.0-rc.1');
  assert.equal(releaseVersion('v0.4.0+build.1'), '0.4.0+build.1');
  assert.throws(() => releaseVersion('v0.4.0', '0.3.0'), /does not match/);
  for (const tag of ['latest', '0.3.0', 'v1', 'v1.2.3/evil', 'v1.2.3\n', 'v1.2.3;echo']) {
    assert.throws(() => releaseVersion(tag));
  }
});

test('only supported platform archives are named', () => {
  assert.equal(archiveName('0.3.0', 'aarch64-apple-darwin'), 'dellctl-0.3.0-aarch64-apple-darwin.tar.gz');
  assert.equal(archiveName('0.3.0', 'x86_64-pc-windows-msvc'), 'dellctl-0.3.0-x86_64-pc-windows-msvc.zip');
  assert.throws(() => archiveName('0.3.0', 'x86_64-apple-darwin'));
});

function fixture(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'dellctl-release-test-'));
  const names = ['aarch64-apple-darwin', 'x86_64-pc-windows-msvc'].map(t => archiveName('0.3.0', t));
  try {
    for (const name of names) {
      const bytes = Buffer.from(`fixture: ${name}`);
      writeFileSync(join(dir, name), bytes);
      writeFileSync(join(dir, `${name}.sha256`), `${createHash('sha256').update(bytes).digest('hex')}  ${name}\n`);
    }
    fn(dir, names);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('both platform checksums are verified before publishing', () => fixture((dir, names) => {
  assert.deepEqual(verifyArtifacts(dir, 'v0.3.0'), names.sort());
  assert.equal(readFileSync(join(dir, 'SHA256SUMS'), 'utf8').trim().split('\n').length, 2);
  verifyArtifacts(dir, 'v0.3.0'); // Draft-release retries can regenerate the manifest.
}));

test('missing, corrupted, or unexpected artifacts block publishing', () => {
  fixture((dir, names) => {
    rmSync(join(dir, names[0]));
    assert.throws(() => verifyArtifacts(dir, 'v0.3.0'));
  });
  fixture((dir, names) => {
    writeFileSync(join(dir, names[0]), 'corrupted');
    assert.throws(() => verifyArtifacts(dir, 'v0.3.0'), /Checksum mismatch/);
  });
  fixture(dir => {
    writeFileSync(join(dir, 'unexpected.exe'), 'unexpected');
    assert.throws(() => verifyArtifacts(dir, 'v0.3.0'), /Unexpected/);
  });
});
