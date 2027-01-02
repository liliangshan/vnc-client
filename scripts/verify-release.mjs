// Offline checks for the exact inputs of the two native packages. No app launch,
// account access, remote API calls or printing of matched bytes.
import { strict as assert } from 'node:assert';
import { lstatSync, readFileSync, readdirSync } from 'node:fs';
import { basename, join, relative } from 'node:path';
import { homedir } from 'node:os';

const text = path => readFileSync(path, 'utf8');
const json = path => JSON.parse(text(path));
const normalize = s => s.replaceAll('\r\n', '\n').trim();
const pkg = json('package.json');
const lock = json('package-lock.json');
const conf = json('src-tauri/tauri.conf.json');
const manifest = text('src-tauri/Cargo.toml');
const version = pkg.version;
assert.match(version, /^\d+\.\d+\.\d+$/);
for (const value of [lock.version, lock.packages[''].version, conf.version,
  manifest.match(/^version = "([^"]+)"/m)?.[1],
  text('src-tauri/Cargo.lock').match(/^name = "vnc-client"\r?\nversion = "([^"]+)"/m)?.[1]]) {
  assert.equal(value, version, 'Inconsistent package or lock version');
}
assert.equal(pkg.license, 'MIT');
assert.equal(lock.packages[''].license, pkg.license);
assert.match(manifest, /^license = "MIT"/m);
assert.match(text('LICENSE'), /^MIT License/);
for (const key of ['dependencies', 'devDependencies']) assert.deepEqual(lock.packages[''][key], pkg[key]);
assert.deepEqual(conf.bundle.resources, { '../LICENSE': 'LICENSE.txt', 'NOTICE.txt': 'NOTICE.txt' });
if (process.env.GITHUB_REF_TYPE === 'tag') assert.equal(process.env.GITHUB_REF_NAME, `v${version}`);
console.log(`Metadata and lock files agree: ${version}`);

const [platform, directory, runtime] = process.argv.slice(2);
if (!platform) process.exit(0);
const notice = normalize(text('src-tauri/NOTICE.txt'));
for (const name of ['@xterm/xterm', '@xterm/addon-fit', '@xterm/addon-search']) {
  const dep = lock.packages[`node_modules/${name}`];
  assert.equal(dep.version, pkg.dependencies[name]);
  assert.equal(dep.license, 'MIT');
  assert.ok(notice.includes(`${name} ${dep.version}`) && notice.includes(normalize(text(`node_modules/${name}/LICENSE`))), `Missing license for ${name}`);
}
const forbidden = [
  'VNC_E2E_', 'VNC_TEST_', 'VNC_SECOND_', 'SMOKE OK', 'PTY FLOW bytes=', 'smokeTerminal(',
  'terminal-smoke', 'vnc-client.test', 'com.liliangshan.vnc.e2e', 'ssh-test.', 'vnc-test.',
  'p0_idle_marker', 'stale_input_93', '.LLSOAI', '.mcp.json', 'ZoneCode-log.txt', 'test.keychain-db',
  '/Users/', '/home/runner/', '/private/tmp/', '/var/folders/', 'D:\\a\\', 'C:\\Users\\',
  process.cwd(), homedir(), process.env.CARGO_HOME,
].filter(s => s && s.length > 3).flatMap(s => ['utf8', 'utf16le'].map(encoding => Buffer.from(s, encoding)));
function scan(path) {
  const data = readFileSync(path);
  assert.ok(data.length > 0, `Empty file: ${basename(path)}`);
  if (forbidden.some(marker => data.includes(marker))) throw Error(`Test or private marker in ${basename(path)}`);
  // SSH parsers can legitimately contain a PEM label. Require actual encoded material.
  const raw = data.toString('latin1');
  if (/-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----\s+[A-Za-z0-9+/=]{32}/.test(raw) ||
      /(?:github_pat_[a-zA-Z0-9_]{60,}|gh[pousr]_[A-Za-z0-9]{36,})/.test(raw)) {
    throw Error(`Credential-like content in ${basename(path)}`);
  }
  return data;
}
function files(root, dir = root) {
  return readdirSync(dir).flatMap(name => {
    const path = join(dir, name);
    const st = lstatSync(path);
    if (st.isDirectory()) return files(root, path);
    assert.ok(st.isFile(), 'Unexpected non-regular file in bundle');
    scan(path);
    return [relative(root, path).replaceAll('\\', '/')];
  }).sort();
}
// Inspect the uncompressed assets too: a strings scan of the binary alone cannot see them.
const assets = files('dist');
assert.ok(assets.includes('index.html') && assets.some(p => /^assets\/TerminalWindow-.*\.js$/.test(p)));
assert.ok(assets.every(p => p === 'index.html' || /^assets\/[\w.-]+\.(js|css|webp)$/.test(p)), 'Unexpected frontend files');
const windows = platform === 'windows' || platform === 'gnullvm';
assert.ok(windows || platform === 'macos');
const resources = windows ? directory : join(directory, 'Contents', 'Resources');
for (const [name, original] of [['LICENSE.txt', 'LICENSE'], ['NOTICE.txt', 'src-tauri/NOTICE.txt']]) {
  assert.ok(readFileSync(join(resources, name)).equals(readFileSync(original)), `Outdated ${name}`);
}
if (windows) {
  const executable = scan(join(directory, 'vnc-client.exe'));
  assert.equal(executable.toString('ascii', 0, 2), 'MZ');
  const pe = executable.readUInt32LE(0x3c);
  assert.equal(executable.readUInt32LE(pe), 0x4550);
  assert.equal(executable.readUInt16LE(pe + 4), 0x8664, 'Expected AMD64');
  assert.equal(executable.readUInt16LE(pe + 24 + 68), 2, 'Expected GUI subsystem');
  if (platform === 'gnullvm') {
    scan(join(directory, 'WebView2Loader.dll'));
    scan(runtime);
  } else {
    assert.deepEqual(files(directory), ['LICENSE.txt', 'NOTICE.txt', 'README.txt', 'vnc-client.exe']);
    assert.ok(readFileSync(join(directory, 'README.txt')).equals(readFileSync('scripts/windows-readme.txt')));
  }
} else {
  assert.deepEqual(files(directory), ['Contents/Info.plist', 'Contents/MacOS/vnc-client',
    'Contents/Resources/LICENSE.txt', 'Contents/Resources/NOTICE.txt', 'Contents/Resources/icon.icns',
    'Contents/_CodeSignature/CodeResources'].sort());
  assert.ok(text(join(directory, 'Contents/Info.plist')).includes(`<string>${version}</string>`));
}
console.log(`${platform}: ${assets.length} frontend files, package contents, license texts and private/test marker checks passed`);
