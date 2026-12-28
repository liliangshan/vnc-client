mod clipboard;
mod commands;
#[cfg(all(feature = "e2e", target_os = "macos"))]
mod e2e;
mod error;
mod hosts;
#[cfg(target_os = "macos")]
mod menu;
mod secrets;
mod sftp;
mod ssh;
mod transfer;
mod tunnel;

use tauri::{AppHandle, Manager, RunEvent, Window, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

pub fn run() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_dialog::init());
    #[cfg(target_os = "macos")]
    let builder = builder.menu(menu::build).on_menu_event(menu::on_event);
    let app = builder
        .setup(|app| {
            app.manage(commands::App::new(app.handle())?);
            #[cfg(all(feature = "e2e", target_os = "macos"))]
            e2e::start(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            let Some(state) = window.try_state::<commands::App>() else {
                return;
            };
            match event {
                WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                    // 关闭主机管理器不影响已打开的桌面；仍可从菜单或 Dock 找回。
                    if state.has_desktops() {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                WindowEvent::CloseRequested { api, .. } => {
                    let count = state.active_transfers(Some(window.label()));
                    if count > 0 {
                        api.prevent_close();
                        confirm_close(window, count);
                    }
                }
                WindowEvent::Destroyed if window.label() != "main" => {
                    state.drop_desktop(window.label());
                    commands::refresh_library(window.app_handle());
                    if !state.has_desktops() {
                        let _ = focus(window.app_handle(), "main");
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::library,
            commands::open_repository,
            commands::open_zonecode,
            commands::open_desktop,
            commands::desktop_info,
            commands::focus_window,
            commands::close_desktop,
            commands::save_host,
            commands::delete_host,
            commands::trust_host_key,
            commands::connect,
            commands::connection_password,
            commands::save_connection_password,
            commands::remote_places,
            commands::list_remote_dir,
            commands::create_remote_dir,
            commands::downloads_dir,
            commands::find_conflicts,
            commands::start_transfer,
            commands::cancel_transfer,
            commands::reveal_file,
            commands::clipboard_count,
            commands::read_clipboard,
            commands::write_clipboard,
        ])
        .build(tauri::generate_context!())
        .expect("应用启动失败");

    app.run(|app, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            let _ = focus(app, "main");
        }
        RunEvent::ExitRequested {
            code: None, api, ..
        } if app.state::<commands::App>().active_transfers(None) > 0 => {
            api.prevent_exit();
            request_quit(app);
        }
        RunEvent::ExitRequested { .. } => app.state::<commands::App>().shut_down(),
        _ => {}
    });
}

fn focus(app: &AppHandle, label: &str) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(label) {
        window.show()?;
        if window.is_minimized()? {
            window.unminimize()?;
        }
        window.set_focus()?;
    }
    Ok(())
}

/// 单窗口关闭只提示本窗口的传输；退出应用则汇总所有传输。
fn confirm_close(window: &Window, count: usize) {
    let target = window.clone();
    window
        .dialog()
        .message(format!("此窗口还有 {count} 项没传完，断开后会中断。"))
        .title("断开此桌面？")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "断开".into(),
            "继续传输".into(),
        ))
        .parent(window)
        .show(move |yes| {
            if yes {
                let _ = target.destroy();
            }
        });
}

fn request_quit(app: &AppHandle) {
    let count = app.state::<commands::App>().active_transfers(None);
    if count == 0 {
        app.exit(0);
        return;
    }
    let target = app.clone();
    app.dialog()
        .message(format!("所有窗口共 {count} 项没传完，退出后会中断。"))
        .title("退出 VNC 客户端？")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "退出".into(),
            "继续传输".into(),
        ))
        .show(move |yes| {
            if yes {
                target.exit(0);
            }
        });
}
