# VNC 客户端 · macOS / Windows → Linux

在 Mac 或 Windows 上连接 Linux。需要图形界面时用 SSH 隧道访问 VNC 桌面；只需要命令行时可打开独立的多标签 SSH 终端。两种窗口都能按需使用 SFTP 上传、下载文件夹。只想传文件时，在主机页直接点击「文件」，不必先打开桌面或命令行。

> **[v0.4.0](https://github.com/liliangshan/vnc-client/releases/tag/v0.4.0)** 新增多标签 SSH 终端、终端查找与外观设置、独立 SFTP 文件窗口，以及按主机开关 VNC 远程桌面的选项。见 [发行说明](CHANGELOG.md) 和 [验收记录](SSH终端实施方案.md)。

[下载安装包](https://github.com/liliangshan/vnc-client/releases/latest) · [GitHub 仓库](https://github.com/liliangshan/vnc-client) · [反馈问题](https://github.com/liliangshan/vnc-client/issues) · [MIT 许可](LICENSE)

> **认识我们 · [www.zhineng.dev](https://www.zhineng.dev/)**
>
> 我们做这款客户端，是想把远程桌面和文件传输放在同一个窗口里。如果它也帮你省去了来回切换工具的麻烦，欢迎给项目点个 Star，或到我们的官网看看其他作品。

## 下载与安装

在 [GitHub Releases](https://github.com/liliangshan/vnc-client/releases/latest) 中按系统选择安装包。

| 系统 | 文件 | 使用方式 |
| --- | --- | --- |
| Windows 10/11 x64 | `VNC-Client-Windows-x64-Setup.exe` | 运行安装程序 |
| Windows 10/11 x64 | `VNC-Client-Windows-x64-Portable.zip` | 全部解压，双击 `vnc-client.exe` |
| macOS 13+，Apple 芯片 | `VNC-Client-macOS-arm64.zip` | 解压，将应用移入「应用程序」 |

Windows 需要 [WebView2 Evergreen x64 运行时](https://developer.microsoft.com/microsoft-edge/webview2/)。发行包未经商业证书签名，macOS 仅做 ad-hoc 签名，未公证。下载后可用 Windows PowerShell 的 `Get-FileHash` 或 macOS 的 `shasum -a 256` 与 `SHA256SUMS.txt` 比对。原生打包和单元测试不等同于实际连接桌面验收。

终端要求服务器允许 SSH 登录、分配 PTY 并启动 Shell，不依赖桌面、VNC、端口转发或 SFTP。图形桌面需要 SSH 本地转发和 VNC，传输文件时才需要 SFTP。无需对外开放 VNC 端口。不同系统不自动共享主机列表或密码。Windows 的 SSH Agent 使用本机 OpenSSH Authentication Agent 服务，也可直接选密码或密钥文件。

## 首次连接

1. 打开 `VNC 客户端.app` 或 `vnc-client.exe`，在「新主机」填写服务器地址、SSH 端口和 Linux 用户名，选择密码、私钥文件或本机 SSH Agent。SSH 密码或私钥口令可先填，也可等连接时再输入。
2. **命令行**：点击「保存并打开终端」或「终端」，不需要 VNC 密码。只用 SSH 和文件传输时，可以关闭「VNC 远程桌面」，隐藏桌面配置和连接按钮。开关按主机保存，不会删除原有桌面配置和密码，也不会关闭服务器上的 VNC 服务。
3. **图形桌面**：VNC 地址固定为 **127.0.0.1**（服务器自身）。新主机默认 **5901**，通常对应 `:1`。使用自定义端口时请填实际 RFB 端口，不要填显示编号。可同时填写 VNC 密码，点击「保存并连接桌面」或「桌面连接」。
4. **只传文件**：点击主机页的「文件」，打开独立 SFTP 窗口，从远端用户主目录开始浏览。不申请 PTY、不启动 Shell、不建立 VNC 隧道，适合仅允许 SFTP 的账号。「终端」和「文件」会保存 SSH 字段及远程桌面开关。若要修改桌面参数或自定义上传目录，请在开关开启时先点「保存」。
5. 首次连接前，通过可信服务器控制台独立核对 SSH 指纹，例如 `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`。指纹变更会拒绝连接，请先联系管理员核实，不要直接删除记录重试。

勾选「记住新输入的密码」并连接时，SSH 和 VNC 各自验证成功后才存入 macOS 钥匙串或 Windows 凭据管理器（仅本机）。单独点击「保存」会直接保存输入的密码，不连接服务器。不勾选时，本次输入的密码不会写入系统凭据存储，也不会删除旧密码。可勾选「清除已保存的密码」后保存来移除旧密码。更新本地签名的应用后，macOS 可能要求重新授权。

配置文件位于 macOS 的 `~/Library/Application Support/com.liliangshan.vnc/` 或 Windows 的 `%APPDATA%\com.liliangshan.vnc\`，主机和信任记录只保存连接配置、已确认的公钥及凭据标记，不存明文密码。终端外观单独存放在同目录的 `terminal-preferences.json`。客户端不读取开发工具的 SSH 配置。

## 同时连接多台主机

- 主机列表的桌面、终端和文件按钮分别打开新窗口。双击主机或按回车默认打开桌面；关闭该主机的「VNC 远程桌面」后改为打开终端，不影响已打开的窗口。终端内点 `+` 可从已保存主机新建标签，同一主机也可打开多个独立 Shell。
- 点击「已打开的会话」定位窗口和具体标签；点窗口左上角「主机」返回列表（Mac 也可按 `⌘L`）。有业务窗口时关闭主窗口仅隐藏，最后一个业务窗口关闭后自动恢复。
- 终端「断开」只结束当前 Shell，仍可查看输出和使用文件面板。断线后不会重放输入；手动重新连接会创建新 Shell，不会恢复之前的进程。需要持久会话可自行在服务器上使用已有的 `tmux`。
- 关闭标签、关闭窗口或退出应用时，会按对应范围汇总活动 Shell 和未完成的传输并确认。确认后取消相应任务；取消关闭不会中断任务。修改主机连接信息、清除密码或删除主机前，需先关闭它的所有会话。

### SSH 终端快捷键

| 操作 | macOS | Windows |
| --- | --- | --- |
| 新建 / 关闭标签 | `⌘T` / `⌘W` | `Ctrl+Shift+T` / `Ctrl+Shift+W` |
| 复制选区 / 粘贴 | `⌘C` / `⌘V` | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| 中断前台程序 | `Ctrl+C` | `Ctrl+C` |
| 查找当前标签 | `⌘F` | `Ctrl+Shift+F` |
| 查找下一个 / 上一个 / 关闭查找 | `Enter` / `Shift+Enter` / `Esc` | `Enter` / `Shift+Enter` / `Esc` |
| 放大 / 缩小 / 重置字号 | `⌘+` / `⌘-` / `⌘0` | 工具栏 `+` / `−` / 字号数字 |

点击放大镜可查找当前标签的本地缓冲区，包括已滚出视野的内容。查找按文字匹配，不向 Shell 发命令，也不保存查找历史。切换标签会关闭查找并清除搜索词。最多同时高亮 500 个匹配项。

终端工具栏的 `−`、数字和 `+` 调整或重置字号（10–28，默认 14），半圆图标切换深浅主题。设置在本机各终端窗口间同步，重新计算可见区的 PTY 尺寸，不重新连接。偏好文件只包含 `fontSize` 和 `theme`。

粘贴含换行、控制字符或超过 4 KiB 的文字前会显示预览，确认时请核对目标主机。单次最多粘贴 1 MiB（按 UTF-8 字节计算），更大内容请使用文件上传。切换标签不会截断已交给原会话的粘贴；断开或关闭会停止发送，不会自动重发。不会主动替你按回车，但原文中的换行可能立即执行命令。远端不能通过 OSC 52 改写本机剪贴板。终端历史只保留在当前标签内存中，最多 5,000 行滚动历史。

## 传输与控制

- 拖到 **SSH 终端**：先核对主机和目标目录，再确认上传。默认用已配置的上传目录，未设置则用远端主目录。SFTP 浏览位置和 Shell 工作目录彼此独立，不会把路径作为命令输入。切换标签不改变已经选定的目标，收起面板不会暂停传输。
- 从访达或文件资源管理器拖到 **VNC 画面**：传到主机默认上传目录。留空时优先识别 Linux 的 XDG 桌面目录，然后尝试 `~/桌面`、`~/Desktop`，最后回退到主目录。自定义目录需要已存在。
- 拖到**文件面板**：上传到当前打开的远端目录。也可以选择上传文件或文件夹。点击下载按钮将文件或文件夹保存到本机的「下载」。上传和下载都不会递归跟随符号链接。Windows 下还会跳过重解析点（包括目录联接和部分云盘占位符）。Linux 文件名如含反斜杠、冒号或 Windows 保留设备名，需在远端改名后再下载。
- 手动修改远端路径后，按 `Enter` 打开目录或按 `Esc` 还原路径。路径尚未确认时不能上传或新建文件夹；打开失败会恢复上次路径，请刷新或重新打开目录后再操作。
- 同名可选跳过、保留两份或覆盖。覆盖文件夹时合并目录，不会清空目标。覆盖远端文件需要服务器支持 OpenSSH 原子改名扩展。传输中断不会把半个文件当成完整文件；已完成的子文件会保留。意外退出后可能有隐藏的 `.vncpart` 临时文件，不支持断点续传。
- Windows 的 `Ctrl+C` / `Ctrl+V` 直接作用于远程桌面，VNC 画面里的 Linux 终端需加 `Shift`。从本机粘贴文字可点击工具栏的粘贴按钮；Mac 还可按 `⌘V`，VNC 画面里的终端使用 `⌘⇧V`。剪贴板仅支持文字，传文件请用文件面板。
- 双向文字同步默认关闭，可从工具栏键盘菜单为当前会话开启；仅在画面获得焦点时工作，macOS 上自动读取受剪贴板隐私设置限制。开启后避免复制敏感内容。
- 网络断开后桌面最多自动重连五次。桌面连接需允许 SSH 本地端口转发，且 VNC 支持 noVNC 兼容的认证。已验证的组合为 TigerVNC 虚拟桌面 + XFCE + OpenSSH。SSH 和 VNC 桌面最好使用同一 Linux 用户。建议确认 SSH 隧道可用后，让 VNC 只监听回环地址，在防火墙或云安全组关闭其公网入口。

## ZoneCode 海报

主机列表左下角和桌面连接等待页展示 [ZoneCode](https://code.hlwidc.com/) 海报。图片随客户端打包，显示时无需访问网站；点击海报才会用系统浏览器打开官网。输入密码、确认主机指纹和操作远程桌面时，连接页不会显示海报。

## 源码与许可

项目仓库：[github.com/liliangshan/vnc-client](https://github.com/liliangshan/vnc-client)。在客户端的主机列表左下角点击 **GitHub**，也可以用系统浏览器打开仓库。

项目自有代码采用 [MIT 许可证](LICENSE)，允许使用、修改和商用，分发时须保留版权及许可声明。第三方组件仍适用各自的许可证。例如 [noVNC 1.7.0](https://github.com/novnc/noVNC/tree/v1.7.0) 的核心代码采用 MPL-2.0，本地打包的 `@xterm/xterm` 6.0.0、`@xterm/addon-fit` 0.11.0、`@xterm/addon-search` 0.16.0 均采用 MIT，详见 [第三方声明](src-tauri/NOTICE.txt)。

## GitHub Actions 构建与发布

工作流位于 `.github/workflows/release.yml`。在 Actions → Build and release → Run workflow 选择分支，只生成供测试下载的构建产物，不发布。手动触发即使选择了标签也不执行发布任务。只有推送经授权的 `v主版本.次版本.修订号` 标签才会触发正式发布。标签须与 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock` 和 `src-tauri/tauri.conf.json` 一致。

Windows MSVC 与 Apple 芯片 macOS 分别在原生 GitHub 托管运行器上编译并测试。工作流运行锁定安装、前端队列测试、格式、严格 Clippy、release 单测及包内容检查。分支构建产物存放在各自的 `packages-*` Artifact 中，保留 7 天。仅在标签推送且两平台都成功后，独立发布任务才生成校验文件并创建 Release；不上传本机的预编译包、配置或凭据。发布使用本次工作流的临时 `GITHUB_TOKEN`，无需配置个人令牌。已有 Release 不会被自动覆盖。

## 本地构建与测试

### 在 Windows 构建安装包

安装 Visual Studio Build Tools（含 C++ 桌面开发和 Windows SDK）、WebView2 Runtime、Node.js 22.13+ 和 Rust x64 MSVC。项目根目录运行：

```powershell
npm ci
$env:CARGO_ENCODED_RUSTFLAGS = node scripts/build-paths.mjs --value
npm run tauri -- build --ci --bundles nsis --target x86_64-pc-windows-msvc -- --locked
```

NSIS 安装包输出目录为 `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`。

### 在 Mac 交叉编译 Windows 免安装包

安装 Node.js、Rust、Python 3 和与主机匹配的 [LLVM MinGW UCRT](https://github.com/mstorsjo/llvm-mingw/releases) 工具链，核对发行包校验值后解压。`LLVM_MINGW` 指向含 `bin` 目录的绝对路径。

```sh
npm ci
rustup target add x86_64-pc-windows-gnullvm
LLVM_MINGW=/path/to/llvm-mingw bash scripts/windows-portable.sh
```

这个脚本与 GitHub 上的 MSVC 原生构建不同：它将程序、配套 DLL、许可和说明打包到项目根目录，解压时必须保留两个 DLL。同版本 ZIP 已存在时需先将旧包移走。Windows 实机验收应覆盖双窗口连接、重连、保存及删除凭据、中文剪贴板、150% 显示缩放下的拖放、中文文件夹往返和资源管理器定位。

### macOS 构建与本地集成测试

需要 Apple 芯片 Mac、Xcode 命令行工具、Node.js（建议 22.13+）和 Rust。终端进入项目根目录：

```sh
npm ci
npm run tauri -- dev
```

开发模式使用本机 Vite，正式版只加载打包的静态资源。正式构建示例：

```sh
CARGO_ENCODED_RUSTFLAGS="$(node scripts/build-paths.mjs --value)" \
  RUSTUP_TOOLCHAIN=1.99.1 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=none \
  CARGO_TARGET_DIR="$PWD/src-tauri/target/macos-dist" \
  npm run tauri -- build --ci --bundles app --target aarch64-apple-darwin -- --locked
node scripts/verify-release.mjs macos "src-tauri/target/macos-dist/aarch64-apple-darwin/release/bundle/macos/VNC 客户端.app"
```

本地 ad-hoc 签名仅用于自用，未做 Developer ID 签名和公证。发布给他人前应配置证书、公证并复核第三方许可证。云端使用官方依赖源。本机可按需在 `src-tauri/.cargo/config.toml` 配置镜像，该文件不提交。

### macOS 隔离验收

需 Docker Desktop、Python 3、OpenSSH 客户端工具及 `timeout`。首次创建镜像可访问公共镜像源，运行客户端测试时只使用本机回环地址上的临时服务器。先构建双桌面基础镜像，再从它提取不含 VNC 的纯 SSH 镜像。

```sh
npm ci
npm run build
node --experimental-strip-types --test scripts/terminal-queue.test.mjs scripts/terminal-shortcuts.test.mjs
(cd src-tauri && cargo fmt --check && cargo test --lib --locked && cargo clippy --all-targets --locked -- -D warnings)
docker build -t vnc-client-test-env scripts/test-env
docker build --network=none --pull=false -t vnc-client-terminal-env scripts/terminal-env
(cd src-tauri && cargo build --locked --features 'e2e,tauri/custom-protocol')
bash scripts/smoke-terminal.sh
bash scripts/smoke-terminal.sh --multi --stress
bash scripts/smoke-terminal.sh --files
bash scripts/smoke-terminal.sh --idle
bash scripts/smoke.sh
# 独立 P1 回归，不是 P0 发布前置条件
bash scripts/smoke-terminal.sh --p1
```

- `--multi --stress` 仅重启临时容器 B 以断开 SSH，检查重连、后台输出和 20 次开关。`--files` 仅切换测试容器的 PTY/SFTP 策略，覆盖目录比对、冲突、并发下载和关闭汇总。
- `--p1` 检查本地查找、字号、主题、偏好文件以及独立文件窗口。用允许 PTY 的 A 作为日志对照，在禁止 PTY 的 B 上验证仅有 SFTP 请求、文件往返和关闭回收。
- `--idle` 真实空闲 30 分钟，再暂停、恢复临时容器以测试无响应与手动重连。`--idle-short` 只空闲 35 秒，不能替代长测。不会更改本机网络或让电脑休眠。
- `bash scripts/smoke.sh` 同时打开两个桌面和一个独立终端。保持解锁并让客户端在前台；`--parallel` 子集不含前台剪贴板和全屏测试。请串行执行需要剪贴板的用例。
- 测试使用一次性身份、隔离配置、测试钥匙串和剪贴板。测试数据和截图保存在 `.LLSOAI/ssh-test.*`、`.LLSOAI/vnc-test.*`，不得随发行包分发。自动化模拟拖放、组合输入和确认响应，不能替代原生 GUI 及睡眠唤醒实测。`e2e` 仅供测试，正式构建不得启用。
