mod clipboard;
mod commands;
#[cfg(all(feature = "e2e", target_os = "macos"))]
mod e2e;
mod error;
mod files;
mod hosts;
mod lifecycle;
#[cfg(target_os = "macos")]
mod menu;
mod secrets;
mod sftp;
mod ssh;
mod terminal;
mod transfer;
mod tunnel;

use lifecycle::{request_quit, Scope};
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};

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
                    if state.has_sessions() {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    lifecycle::close_window(window);
                }
                WindowEvent::Destroyed if window.label() != "main" => {
                    state.drop_desktop(window.label());
                    state.drop_file_window(window.label());
                    state.terminals.remove(window.label());
                    state
                        .lifecycle
                        .release(&Scope::Window(window.label().into()));
                    commands::refresh_library(window.app_handle());
                    if !state.has_sessions() {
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
            commands::file_window::open_files,
            commands::file_window::files_info,
            commands::file_window::files_connect,
            commands::file_window::close_files,
            terminal::commands::open_terminal,
            terminal::commands::terminal_info,
            terminal::preferences::terminal_preferences,
            terminal::preferences::change_terminal_preferences,
            terminal::commands::terminal_hosts,
            terminal::commands::terminal_new_tab,
            terminal::commands::terminal_activate,
            terminal::commands::terminal_connect,
            terminal::commands::terminal_answer,
            terminal::commands::terminal_write,
            terminal::commands::terminal_ack,
            terminal::commands::terminal_resize,
            terminal::commands::terminal_disconnect,
            terminal::commands::terminal_close_tab,
            commands::desktop_info,
            commands::focus_window,
            commands::close_desktop,
            commands::save_host,
            commands::save_ssh_host,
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
        } if app.state::<commands::App>().has_sessions()
            || !app.state::<commands::App>().lifecycle.tasks.is_empty() =>
        {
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
