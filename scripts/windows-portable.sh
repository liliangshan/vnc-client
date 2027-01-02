#!/bin/bash
# 由 Mac 交叉编译并生成可整体解压的 Windows x64 试用包。
set -euo pipefail
cd "$(dirname "$0")/.."
: "${LLVM_MINGW:?请指定已解压的 LLVM MinGW 根目录}"
export PATH="$LLVM_MINGW/bin:$PATH"
export CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=none
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export AR_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-ar
export TARGET=x86_64-pc-windows-gnullvm
CARGO_ENCODED_RUSTFLAGS=$(node scripts/build-paths.mjs --value)
export CARGO_ENCODED_RUSTFLAGS
npm run build
(
  cd src-tauri
  cargo build --locked --release --target "$TARGET" --features tauri/custom-protocol
)
# 只打包白名单中的程序、运行库和说明，不从项目或 target 目录递归收集文件。
python3 -I - <<'PY'
import json, os, subprocess, tempfile, zipfile
from pathlib import Path

target = os.environ['TARGET']
tools = Path(os.environ['LLVM_MINGW'])
meta = json.loads(subprocess.check_output(
    ['cargo', 'metadata', '--format-version', '1', '--locked', '--filter-platform', target],
    cwd='src-tauri'))
crates = {p['name']: Path(p['manifest_path']).parent for p in meta['packages']}
version = json.loads(Path('package.json').read_text())['version']
out = Path(meta['target_directory']) / target / 'release'
name = f'VNC-Client-{version}-Windows-x64'
files = {
    'vnc-client.exe': out / 'vnc-client.exe',
    'WebView2Loader.dll': out / 'WebView2Loader.dll',
    'libunwind.dll': tools / 'x86_64-w64-mingw32/bin/libunwind.dll',
    'README.txt': Path('scripts/windows-readme.txt'),
    'LICENSE.txt': Path('LICENSE'),
    'NOTICE.txt': Path('src-tauri/NOTICE.txt'),
    'licenses/LLVM.txt': tools / 'LICENSE.TXT',
    'licenses/keyring-core.txt': crates['keyring-core'] / 'LICENSE-MIT',
    'licenses/windows-native-keyring-store.txt': crates['windows-native-keyring-store'] / 'LICENSE-MIT',
    'licenses/clipboard-win-and-error-code.txt': crates['error-code'] / 'LICENSE',
}
# LLVM's prebuilt runtime may include the upstream builder's home in DWARF.
# Strip debug info on a private copy, never edit the toolchain or WebView2 loader.
temp = tempfile.TemporaryDirectory(dir=out)
unwind = Path(temp.name) / 'libunwind.dll'
subprocess.run(['llvm-strip', '--strip-debug', '-o', unwind, files['libunwind.dll']], check=True)
def symbols(dll):
    result = subprocess.check_output(['llvm-readobj', '--coff-exports', '--coff-imports', dll], text=True)
    return [line for line in result.splitlines() if 'Name:' in line or 'Ordinal:' in line]
original = symbols(files['libunwind.dll'])
if not original or original != symbols(unwind):
    raise SystemExit('Runtime import/export mismatch')
files['libunwind.dll'] = unwind
subprocess.run(['node', 'scripts/verify-release.mjs', 'gnullvm', out, unwind], check=True)
for key, path in files.items():
    if not path.is_file():
        raise SystemExit(f'Missing {path}')
    if key.endswith(('.exe', '.dll')):
        info = subprocess.check_output(['llvm-readobj', '--file-headers', '--coff-imports', path], text=True)
        if 'IMAGE_FILE_MACHINE_AMD64' not in info:
            raise SystemExit(f'Wrong architecture: {path}')
        if key.endswith('.exe'):
            if 'IMAGE_SUBSYSTEM_WINDOWS_GUI' not in info:
                raise SystemExit('Not a Windows GUI application')
            if b'VNC_E2E_CONFIG' in path.read_bytes():
                raise SystemExit('Unexpected test build')
archive = Path(name + '.zip')
if archive.exists():
    raise SystemExit(f'已存在 {archive}，请先移走旧包再构建。')
with zipfile.ZipFile(archive, 'x', zipfile.ZIP_DEFLATED) as z:
    for key, path in files.items():
        z.write(path, f'{name}/{key}')
with zipfile.ZipFile(archive) as z:
    if z.testzip() is not None:
        raise SystemExit('ZIP verification failed')
temp.cleanup()
print(archive.resolve())
PY
