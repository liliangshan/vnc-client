VNC 客户端 · Windows x64 免安装版 → Linux 桌面

1. 在 Windows 10/11 x64 上将整个 ZIP 解压到一个单独的文件夹。
   双击 vnc-client.exe。若包内含 DLL，请与 EXE 放在一起。GitHub 原生 MSVC 版不需要另找 DLL。
   如提示缺少 Microsoft Edge WebView2 Runtime，请从微软官网下载 Evergreen x64 运行时：
   https://developer.microsoft.com/microsoft-edge/webview2/
   此包未做代码签名。仅使用来源可信的完整包。

2. 在「新主机」中填 Linux 服务器的 IP 或域名、SSH 端口、用户名和登录凭据。
   VNC 地址保持 127.0.0.1（指 Linux 服务器本机），填实际 VNC 端口和 VNC 密码。
   通过 SSH 隧道连接，无需向公网开放 VNC 端口。首次连接请核对 SSH 主机指纹。
   勾选记住密码后使用当前 Windows 用户的凭据管理器，不会从 Mac 自动导入密码。

3. 每次连接打开新窗口。点击「主机」返回列表。关闭一个桌面不影响其他桌面。
   从资源管理器拖到远程画面上传，或点「文件」管理远端目录。点文件右侧向下箭头下载到本机「下载」。
   Ctrl+C / Ctrl+V 用于远端内部复制粘贴。要发送本机文字，点工具栏「粘贴本机剪贴板文字」。
   双向文字同步在键盘菜单中开启，默认关闭。不支持用剪贴板传文件。

4. 配置位于 %APPDATA%\com.liliangshan.vnc\。删除程序文件夹不会清除配置和已记住的密码。
   如不再使用，请先在主机列表清除已保存的密码或删除对应主机。
