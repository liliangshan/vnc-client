#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{count, read, write};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{count, read, write};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clipboard {
    /// 剪贴板每变一次，这个数字就会变。
    pub count: isize,
    /// 和上次相比没有变化、内容不是文字，或系统不允许读取时为空。
    pub text: Option<String>,
}
