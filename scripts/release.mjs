import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import {
  chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync,
  readFileSync, readdirSync, rmSync, writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const targets = {
  'aarch64-apple-darwin': { platform: 'darwin', binary: 'dellctl', extension: 'tar.gz' },
  'x86_64-pc-windows-msvc': { platform: 'win32', binary: 'dellctl.exe', extension: 'zip' },
};
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');

export function releaseVersion(tag, packageVersion) {
  // Cargo validates SemVer; this also keeps tag-derived filenames and arguments bounded.
  if (!/^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/.test(tag)) {
    throw new Error(`Expected a version tag such as v0.3.0, got ${tag}`);
  }
  const version = tag.slice(1);
  if (packageVersion !== undefined && version !== packageVersion) {
    throw new Error(`Tag ${tag} does not match Cargo.toml version ${packageVersion}`);
  }
  return version;
}

function packageVersion() {
  const metadata = JSON.parse(execFileSync(process.env.CARGO || 'cargo',
    ['metadata', '--no-deps', '--format-version', '1', '--locked'],
    { cwd: root, encoding: 'utf8' }));
  const pkg = metadata.packages.find(p => p.name === 'dellctl');
  if (!pkg) throw new Error('Cannot find dellctl in cargo metadata');
  if (process.env.GITHUB_REF_TYPE === 'tag') {
    releaseVersion(process.env.GITHUB_REF_NAME || '', pkg.version);
  }
  return pkg.version;
}

export function archiveName(version, target) {
  if (!targets[target]) throw new Error(`Unsupported release target: ${target}`);
  releaseVersion(`v${version}`);
  return `dellctl-${version}-${target}.${targets[target].extension}`;
}
function hash(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

export function verifyArtifacts(directory, tag) {
  const version = releaseVersion(tag);
  const archives = Object.keys(targets).map(target => archiveName(version, target)).sort();
  const allowed = new Set([...archives, ...archives.map(name => `${name}.sha256`), 'SHA256SUMS']);
  for (const file of readdirSync(directory)) {
    if (!allowed.has(file)) throw new Error(`Unexpected release artifact: ${file}`);
  }
  const lines = archives.map(name => {
    const line = `${hash(join(directory, name))}  ${name}\n`;
    if (readFileSync(join(directory, `${name}.sha256`), 'utf8') !== line) {
      throw new Error(`Checksum mismatch: ${name}`);
    }
    return line;
  });
  writeFileSync(join(directory, 'SHA256SUMS'), lines.join(''));
  return archives;
}

function run(command, args, options = {}) {
  execFileSync(command, args, { cwd: root, stdio: 'inherit', ...options });
}

function packageBinary(target) {
  const spec = targets[target];
  if (!spec || spec.platform !== process.platform) {
    throw new Error(`Package ${target} on its native OS, not ${process.platform}`);
  }
  const version = packageVersion();
  const binary = join(root, 'target', target, 'release', spec.binary);
  const output = execFileSync(binary, ['--version'], { encoding: 'utf8' }).trim();
  if (output !== `dellctl ${version}`) throw new Error(`Unexpected binary version: ${output}`);
  execFileSync(binary, ['--help'], { stdio: 'ignore' });
  if (process.platform === 'darwin') {
    const architecture = execFileSync('lipo', ['-archs', binary], { encoding: 'utf8' }).trim();
    if (architecture !== 'arm64') throw new Error(`Unexpected Mach-O architecture: ${architecture}`);
  } else {
    const bytes = readFileSync(binary);
    const pe = bytes.readUInt32LE(0x3c);
    if (bytes.toString('ascii', pe, pe + 4) !== 'PE\0\0' || bytes.readUInt16LE(pe + 4) !== 0x8664) {
      throw new Error('Expected a Windows x64 PE executable');
    }
  }
  const dist = join(root, 'dist');
  mkdirSync(dist, { recursive: true });
  const archive = join(dist, archiveName(version, target));
  const temp = mkdtempSync(join(tmpdir(), 'dellctl-release-'));
  const folder = `dellctl-${version}-${target}`;
  const stage = join(temp, folder);
  try {
    mkdirSync(stage);
    copyFileSync(binary, join(stage, spec.binary));
    chmodSync(join(stage, spec.binary), 0o755);
    for (const file of [
      'README.md', 'research/WINDOWS.md', 'docs/DOWNLOADS.md',
      'scripts/hardware-check.sh', 'scripts/hardware-check.ps1',
    ]) {
      const destination = join(stage, file);
      mkdirSync(dirname(destination), { recursive: true });
      copyFileSync(join(root, file), destination);
    }
    rmSync(archive, { force: true });
    if (process.platform === 'darwin') {
      run('tar', ['-czf', archive, '-C', temp, folder], {
        env: { ...process.env, COPYFILE_DISABLE: '1' },
      });
    } else {
      run('pwsh', ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
        'Compress-Archive -LiteralPath $env:RELEASE_STAGE -DestinationPath $env:RELEASE_ARCHIVE -Force'],
      { env: { ...process.env, RELEASE_STAGE: stage, RELEASE_ARCHIVE: archive } });
    }
    // Test the executable extracted from the actual download, not only the build tree.
    const unpack = join(temp, 'unpack');
    mkdirSync(unpack);
    if (process.platform === 'darwin') {
      run('tar', ['-xzf', archive, '-C', unpack]);
    } else {
      run('pwsh', ['-NoLogo', '-NoProfile', '-NonInteractive', '-Command',
        'Expand-Archive -LiteralPath $env:RELEASE_ARCHIVE -DestinationPath $env:RELEASE_UNPACK'],
      { env: { ...process.env, RELEASE_ARCHIVE: archive, RELEASE_UNPACK: unpack } });
    }
    const extracted = join(unpack, folder, spec.binary);
    if (!existsSync(extracted) || hash(extracted) !== hash(binary)) throw new Error('Archive binary mismatch');
    const extractedVersion = execFileSync(extracted, ['--version'], { encoding: 'utf8' }).trim();
    if (extractedVersion !== output) throw new Error('Extracted binary smoke test failed');
    writeFileSync(`${archive}.sha256`, `${hash(archive)}  ${basename(archive)}\n`);
    console.log(`Packaged and verified ${archive}`);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const [command, argument] = process.argv.slice(2);
    if (command === 'validate') console.log(`Validated dellctl ${packageVersion()}`);
    else if (command === 'package') packageBinary(argument);
    else if (command === 'verify') console.log(verifyArtifacts(join(root, 'dist'), argument).join('\n'));
    else throw new Error('Usage: node scripts/release.mjs validate|package TARGET|verify TAG');
  } catch (error) {
    console.error(`Release error: ${error.message}`);
    process.exitCode = 1;
  }
}
