// 仅用于本机界面、按键和坐标；连接、凭据与文件系统由 Rust 按目标平台处理。
export const isWindows = navigator.userAgent.includes('Windows');
export const credentialStore = isWindows ? 'Windows 凭据管理器' : 'macOS 钥匙串';
export const pasteLabel = isWindows ? '粘贴本机剪贴板文字' : '粘贴 Mac 剪贴板文字';
