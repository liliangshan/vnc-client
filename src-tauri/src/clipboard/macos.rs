//! 读写 Mac 的文字剪贴板。只能在主线程调用。

use super::Clipboard;
use crate::error::Result;
use objc2::sel;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

/// 读取剪贴板。内容和 `since` 时一样就不读。
///
/// 新版 macOS 会在应用自行读取剪贴板时弹窗询问，
/// 所以 `automatic` 为真时，只有用户在系统设置里允许过才读。
pub fn read(since: Option<isize>, automatic: bool) -> Result<Clipboard> {
    let pasteboard = board();
    let count = pasteboard.changeCount();
    if since == Some(count) || (automatic && !can_read_silently(&pasteboard)) {
        return Ok(Clipboard { count, text: None });
    }
    let text = pasteboard
        .stringForType(unsafe { NSPasteboardTypeString })
        .map(|text| text.to_string());
    Ok(Clipboard { count, text })
}

/// 写入剪贴板，返回写入后的变化计数。
pub fn write(_window: &tauri::WebviewWindow, text: &str) -> Result<isize> {
    let pasteboard = board();
    pasteboard.clearContents();
    pasteboard.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    Ok(pasteboard.changeCount())
}

/// 变化计数。只看计数不算读取内容，系统不会询问。
pub fn count() -> isize {
    board().changeCount()
}

fn can_read_silently(pasteboard: &NSPasteboard) -> bool {
    use objc2::{msg_send, runtime::NSObjectProtocol};
    // macOS 15.4 之前没有这个限制，也没有这个方法。
    if !pasteboard.respondsToSelector(sel!(accessBehavior)) {
        return true;
    }
    const ALWAYS_ALLOW: isize = 2;
    let behavior: isize = unsafe { msg_send![pasteboard, accessBehavior] };
    behavior == ALWAYS_ALLOW
}

fn board() -> objc2::rc::Retained<NSPasteboard> {
    #[cfg(not(feature = "e2e"))]
    {
        NSPasteboard::generalPasteboard()
    }
    #[cfg(feature = "e2e")]
    {
        NSPasteboard::pasteboardWithName(&NSString::from_str("vnc-client.test"))
    }
}
