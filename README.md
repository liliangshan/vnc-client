# VNC 客户端 · macOS / Windows → Linux

在 Mac 或 Windows 上同时连接多台 Linux 桌面。每台主机独立开窗，桌面连接走 SSH 隧道，文件可直接拖入上传，也能通过 SFTP 下载整个文件夹。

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

Linux 服务器沿用现有 SSH、VNC 和 SFTP，不需改用 RDP，也无需对外开放 VNC 端口。不同系统不自动共享主机列表或密码。Windows 的 SSH Agent 使用本机 OpenSSH Authentication Agent 服务，也可直接选密码或密钥文件。

## 首次连接

1. 打开 `VNC 客户端.app` 或 `vnc-client.exe`，在「新主机」中填写服务器地址、SSH 端口和 Linux 用户名。认证可选密码、私钥文件或本机 SSH Agent。在同一页填写 SSH 密码（或私钥口令）和下方的 VNC 密码。
2. VNC 地址固定为 **127.0.0.1**，表示从 SSH 服务器自身访问桌面。新主机默认使用 **5901**（通常对应显示编号 `:1`）。如果服务器使用自定义端口，请填写实际的 RFB 端口，不要填显示编号。已有主机保留原端口。点击「保存并连接」。
3. 首次连接时，在可信的服务器控制台核对 SSH 主机指纹后再确认。ED25519 指纹可在控制台用 `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` 查看。指纹变更时应用会拒绝连接，不要在未核实前重建主机记录。
4. 两项密码都填好时无需再分步输入。留空会沿用已保存的密码；没有保存的，连接时只询问需要的那一项。

勾选「记住新输入的密码」并连接时，SSH 和 VNC 各自验证成功后才存入 macOS 钥匙串或 Windows 凭据管理器（仅本机）。单独点击「保存」会直接保存输入的密码，不连接服务器。不勾选时，本次输入的密码不会写入系统凭据存储，也不会删除旧密码。可勾选「清除已保存的密码」后保存来移除旧密码。更新本地签名的应用后，macOS 可能要求重新授权。

配置文件位于 macOS 的 `~/Library/Application Support/com.liliangshan.vnc/` 或 Windows 的 `%APPDATA%\com.liliangshan.vnc\`，只记录主机、已确认的公钥及哪些密码已保存，不存明文密码。客户端不读取开发工具的 SSH 配置。

## 同时连接多台主机

- 点击「连接」「保存并连接」或双击主机，每次都在新的原生窗口里连接。主机列表保持打开，可继续选择下一台。每个桌面显示主机名称和窗口编号。
- 点击主窗口左下方「已打开的桌面」中的条目切换窗口，或在桌面窗口点击左上角「主机」返回列表（Mac 也可按 `⌘L`）。还有桌面运行时，关闭主窗口会隐藏列表，不会断开桌面。
- 「断开」或关闭桌面窗口只结束该窗口的连接。若该窗口正在传输文件，关闭前会要求确认。Mac 上 `⌘Q` 退出整个应用，关闭所有会话；Windows 上关闭所有桌面后再关闭主机列表即可退出。
- 修改服务器地址、认证信息或删除主机前，需先关闭这台主机的桌面窗口。其他主机不受影响。若同时打开多个同步剪贴板的窗口，切换焦点不会自动向另一台主机转发先前复制的文字；如需跨主机粘贴，请点击工具栏粘贴按钮。

## 传输与控制

- 从访达或文件资源管理器拖到**画面**：传到主机默认上传目录。留空时优先识别 Linux 的 XDG 桌面目录，然后尝试 `~/桌面`、`~/Desktop`，最后回退到主目录。自定义目录需要已存在。
- 拖到**文件面板**：上传到当前打开的远端目录。也可以选择上传文件或文件夹。点击下载按钮将文件或文件夹保存到本机的「下载」。上传和下载都不会递归跟随符号链接。Windows 下还会跳过重解析点（包括目录联接和部分云盘占位符）。Linux 文件名如含反斜杠、冒号或 Windows 保留设备名，需在远端改名后再下载。
- 同名可选跳过、保留两份或覆盖。覆盖文件夹时合并目录，不会清空目标。覆盖远端文件需要服务器支持 OpenSSH 原子改名扩展。传输中断不会把半个文件当成完整文件；已完成的子文件会保留。意外退出后可能有隐藏的 `.vncpart` 临时文件，不支持断点续传。
- Windows 的 `Ctrl+C` / `Ctrl+V` 直接作用于远程桌面，Linux 终端需加 `Shift`。从本机粘贴文字可点击工具栏的粘贴按钮；Mac 还可按 `⌘V`，终端使用 `⌘⇧V`。剪贴板仅支持文字，传文件请用文件面板。
- 双向文字同步默认关闭，可从工具栏键盘菜单为当前会话开启；仅在画面获得焦点时工作，macOS 上自动读取受剪贴板隐私设置限制。开启后避免复制敏感内容。
- 网络断开后桌面最多自动重连五次。服务端需允许 SSH 本地端口转发、SFTP，且 VNC 支持 noVNC 兼容的认证。已验证的组合为 TigerVNC 虚拟桌面 + XFCE + OpenSSH。SSH 和 VNC 桌面最好使用同一 Linux 用户。建议确认 SSH 隧道可用后，让 VNC 只监听回环地址，在防火墙或云安全组关闭其公网入口。

## ZoneCode 海报

主机列表左下角和桌面连接等待页展示 [ZoneCode](https://code.hlwidc.com/) 海报。图片随客户端打包，显示时无需访问网站；点击海报才会用系统浏览器打开官网。输入密码、确认主机指纹和操作远程桌面时，连接页不会显示海报。

## 源码与许可

项目仓库：[github.com/liliangshan/vnc-client](https://github.com/liliangshan/vnc-client)。在客户端的主机列表左下角点击 **GitHub**，也可以用系统浏览器打开仓库。

项目自有代码采用 [MIT 许可证](LICENSE)，允许使用、修改和商用，分发时须保留版权及许可声明。第三方组件仍适用各自的许可证。例如 [noVNC 1.7.0](https://github.com/novnc/noVNC/tree/v1.7.0) 的核心代码采用 MPL-2.0，详见 [第三方声明](src-tauri/NOTICE.txt)。

## GitHub Actions 构建与发布

工作流位于 `.github/workflows/release.yml`。在 Actions → Build and release → Run workflow 选择分支，只生成供测试下载的构建产物，不发布。推送 `v主版本.次版本.修订号` 标签会触发正式发布，例如 `git push origin v0.3.2`。标签须与 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock` 和 `src-tauri/tauri.conf.json` 一致。

Windows MSVC 与 Apple 芯片 macOS 分别在原生 GitHub 托管运行器上编译并测试。两者都成功后，单独的发布任务生成校验文件并创建 Release；不上传本机的预编译包、配置或凭据。发布使用本次工作流的临时 `GITHUB_TOKEN`，无需配置个人令牌。已有 Release 不会被自动覆盖。

## 本地构建与测试

### 在 Windows 构建安装包

安装 Visual Studio Build Tools（含 C++ 桌面开发和 Windows SDK）、WebView2 Runtime、Node.js 22.13+ 和 Rust x64 MSVC。项目根目录运行：

```powershell
npm ci
npm run tauri -- build --ci --bundles nsis --target x86_64-pc-windows-msvc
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
RUSTUP_TOOLCHAIN=1.99.1 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=none \
  CARGO_TARGET_DIR="$PWD/src-tauri/target/macos-dist" \
  npm run tauri -- build --ci --bundles app --target aarch64-apple-darwin
```

本地 ad-hoc 签名仅用于自用，未做 Developer ID 签名和公证。发布给他人前应配置证书、公证并复核第三方许可证。云端使用官方依赖源。本机可按需在 `src-tauri/.cargo/config.toml` 配置镜像，该文件不提交。

```sh
npm run build
(cd src-tauri && cargo test --lib && cargo clippy --all-targets -- -D warnings)
# 可选：在本机 Docker 中创建两台临时测试桌面，由 Docker 分配两个只绑定回环地址的随机端口。
docker build -t vnc-client-test-env scripts/test-env
(cd src-tauri && cargo build --features 'e2e,tauri/custom-protocol')
bash scripts/smoke.sh
```

测试使用一次性凭证、独立测试钥匙串和剪贴板，在 `.LLSOAI/vnc-test.*` 下生成测试数据及窗口截图。请保持测试窗口处于前台。测试模拟原生拖入事件，不操作真实服务器。`e2e` 功能仅用于测试，正式构建请勿开启。
