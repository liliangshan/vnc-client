//! Mac 菜单栏。
//!
//! 光标在远程画面里时，Cmd 组合键先到页面，页面不处理的才会触发这里的菜单。

use tauri::{
    menu::{Menu, MenuBuilder, MenuEvent, MenuItemBuilder, SubmenuBuilder, WINDOW_SUBMENU_ID},
    AppHandle, Manager, WebviewWindow, Wry,
};

const QUIT: &str = "quit";

pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    // 不用系统自带的退出项：它会直接结束进程，来不及提醒还有文件没传完。
    let quit = MenuItemBuilder::with_id(QUIT, "退出 VNC 客户端")
        .accelerator("Cmd+Q")
        .build(app)?;
    let application = SubmenuBuilder::new(app, "VNC 客户端")
        .about_with_text("关于 VNC 客户端", None)
        .separator()
        .hide_with_text("隐藏 VNC 客户端")
        .hide_others_with_text("隐藏其他")
        .show_all_with_text("全部显示")
        .separator()
        .item(&quit)
        .build()?;
    // 输入框里的 Cmd+C、Cmd+V 要靠这组菜单才能生效。
    let edit = SubmenuBuilder::new(app, "编辑")
        .undo_with_text("撤销")
        .redo_with_text("重做")
        .separator()
        .cut_with_text("剪切")
        .copy_with_text("拷贝")
        .paste_with_text("粘贴")
        .select_all_with_text("全选")
        .build()?;
    let view = SubmenuBuilder::new(app, "显示")
        .fullscreen_with_text("切换全屏幕")
        .build()?;
    let library = MenuItemBuilder::with_id("library", "显示主机列表")
        .accelerator("Cmd+L")
        .build(app)?;
    let close = MenuItemBuilder::with_id("close-current", "关闭当前标签或窗口")
        .accelerator("Cmd+W")
        .build(app)?;
    let window = SubmenuBuilder::with_id(app, WINDOW_SUBMENU_ID, "窗口")
        .item(&library)
        .item(&close)
        .minimize_with_text("最小化")
        .build()?;
    MenuBuilder::new(app)
        .items(&[&application, &edit, &view, &window])
        .build()
}

// Native menu actions are local to this webview, never broadcast on the app event bus.
pub(crate) fn close_active(win: &WebviewWindow) {
    if win.label().starts_with("terminal-") {
        let _ = win.eval("window.dispatchEvent(new Event('terminal-close-active'));void 0");
    } else {
        let _ = win.close();
    }
}

pub fn on_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        QUIT => crate::request_quit(app),
        "close-current" => {
            if let Some(win) = app
                .webview_windows()
                .values()
                .find(|win| win.is_focused().unwrap_or(false))
            {
                close_active(win);
            }
        }
        "library" => {
            let _ = crate::focus(app, "main");
        }
        _ => {}
    }
}
