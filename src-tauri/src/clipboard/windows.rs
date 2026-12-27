//! 只读取 Unicode 文本，不把复制的文件路径当作文字发送。

use clipboard_win::{formats, Clipboard as OpenClipboard};

use super::Clipboard;
use crate::error::{AppError, Result};

pub fn count() -> isize {
    clipboard_win::seq_num().map_or(0, |n| n.get() as isize)
}

pub fn read(since: Option<isize>, automatic: bool) -> Result<Clipboard> {
    let current = count();
    if since == Some(current) {
        return Ok(Clipboard {
            count: current,
            text: None,
        });
    }
    let _open = match OpenClipboard::new_attempts(10) {
        Ok(open) => open,
        // 其他应用正在写入，下次轮询再读。
        Err(_) if automatic => {
            return Ok(Clipboard {
                count: since.unwrap_or(current),
                text: None,
            })
        }
        Err(_) => return Err(AppError::other("无法打开剪贴板，请稍后重试")),
    };
    let text = if !clipboard_win::is_format_avail(formats::CF_HDROP)
        && clipboard_win::is_format_avail(formats::CF_UNICODETEXT)
    {
        let text: String = clipboard_win::get(formats::Unicode)
            .map_err(|_| AppError::other("无法读取剪贴板文字"))?;
        Some(text.replace("\r\n", "\n"))
    } else {
        None
    };
    Ok(Clipboard {
        count: count(),
        text,
    })
}

pub fn write(window: &tauri::WebviewWindow, text: &str) -> Result<isize> {
    // EmptyClipboard 后，写入方需要提供有效的剪贴板所有者。
    let owner = window
        .hwnd()
        .map_err(|_| AppError::other("桌面窗口已关闭"))?;
    let _open = OpenClipboard::new_attempts_for(owner.0, 10)
        .map_err(|_| AppError::other("无法打开剪贴板，请稍后重试"))?;
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    clipboard_win::set(formats::Unicode, text.as_str())
        .map_err(|_| AppError::other("无法写入剪贴板文字"))?;
    Ok(count())
}
