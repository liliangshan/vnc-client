//! 仅编入 e2e 构建。只加载固定的测试流程，不开放调试端口。
use crate::lifecycle::{Activity, Scope};
use objc2_app_kit::NSImage;
use objc2_foundation::NSError;
use objc2_web_kit::WKWebView;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, path::PathBuf, time::Duration};
use tauri::{App, Emitter, Listener, Manager, WebviewWindow};

// Track task lifetime independently of the window registry, including cancellation cleanup.
static SHELL_TASKS: AtomicUsize = AtomicUsize::new(0);
pub struct ShellTask;
impl ShellTask {
    pub fn start() -> Self {
        SHELL_TASKS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for ShellTask {
    fn drop(&mut self) {
        SHELL_TASKS.fetch_sub(1, Ordering::SeqCst);
    }
}

// The test build substitutes only the native dialog response. All activity
// accounting, gates, window events and cleanup run on the production path.
static CONFIRMATION: AtomicUsize = AtomicUsize::new(0);
pub fn close_answer(app: &tauri::AppHandle, scope: &Scope, a: Activity) -> Option<bool> {
    let p1 = std::env::var_os("VNC_E2E_P1").is_some();
    if p1 && !matches!(scope, Scope::Window(label) if label.starts_with("files-")) {
        return Some(true);
    }
    if !p1 && std::env::var_os("VNC_E2E_FILES").is_none() {
        return matches!(scope, Scope::Tab(_, _)).then_some(true);
    }
    let kind = match scope {
        Scope::Tab(_, _) => "tab",
        Scope::Window(_) => "window",
        Scope::Application => "app",
    };
    let index = CONFIRMATION.fetch_add(1, Ordering::SeqCst);
    let yes = if p1 {
        index == 1
    } else {
        matches!(index, 3..=5)
    };
    let mark = format!("close {index} {kind} {} {} {yes}", a.shells, a.transfers);
    println!("SMOKE {mark}");
    for view in app.webview_windows().values() {
        let _ = view.eval(format!(
            "(window.milestones??=new Set()).add('{mark}');void 0"
        ));
    }
    Some(yes)
}

pub fn check_quit(app: &tauri::AppHandle) {
    if std::env::var_os("VNC_E2E_FILES").is_none() {
        return;
    }
    let state = app.state::<crate::commands::App>();
    if state.has_sessions()
        || !state.lifecycle.tasks.is_empty()
        || SHELL_TASKS.load(Ordering::SeqCst) != 0
        || CONFIRMATION.load(Ordering::SeqCst) != 6
    {
        println!("SMOKE ERROR: unexpected shutdown state");
    } else {
        println!("SMOKE shell and file tasks remaining: 0");
        println!("SMOKE OK");
    }
}

pub fn start(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::var("VNC_E2E_CONFIG")?);
    app.add_capability(
        tauri::ipc::CapabilityBuilder::new("terminal-smoke")
            .window("terminal-*")
            .window("files-*")
            .permission("core:event:allow-emit"),
    )?;
    let win = app.get_webview_window("main").unwrap();
    let exit = app.handle().clone();
    app.listen("smoke", move |event| {
        let Ok((label, step)) = serde_json::from_str::<(String, String)>(event.payload()) else {
            return;
        };
        let Some(target) = exit.get_webview_window(&label) else {
            return;
        };
        match step.as_str() {
            "shrink-pty" | "restore-pty" if label.starts_with("terminal-") => {
                let (w, h) = if step == "shrink-pty" {
                    (820., 530.)
                } else {
                    (1100., 700.)
                };
                std::thread::spawn(move || {
                    if target.set_size(tauri::LogicalSize::new(w, h)).is_ok() {
                        println!("SMOKE: native resize delivered");
                    }
                });
            }
            "rotate-fixture" | "interrupt-fixture" | "switch-subsystem" | "pause-fixture"
            | "resume-fixture"
                if std::env::var_os("VNC_E2E_TERMINAL").is_some() =>
            {
                let (request, completed, callback) = if step == "pause-fixture" {
                    ("pause", "paused", "window.fixturePaused=true;void 0")
                } else if step == "resume-fixture" {
                    ("resume", "resumed", "window.fixtureResumed=true;void 0")
                } else if step == "switch-subsystem" {
                    ("change", "changed", "window.fixtureChanged=true;void 0")
                } else if step == "interrupt-fixture" {
                    (
                        "interrupt",
                        "restarted",
                        "window.fixtureRestarted=true;void 0",
                    )
                } else {
                    ("rotate", "rotated", "window.fixtureRotated=true;void 0")
                };
                let _ = fs::write(dir.join(request), b"ready");
                let dir = dir.clone();
                std::thread::spawn(move || {
                    for _ in 0..260 {
                        if dir.join(completed).exists() {
                            let _ = target.eval(callback);
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                });
            }
            "hide-terminal" if label.starts_with("terminal-") => {
                std::thread::spawn(move || {
                    if target.hide().is_ok() && matches!(target.is_visible(), Ok(false)) {
                        let _ = target.eval("window.testHidden=true;void 0");
                    }
                });
            }
            "verify-restored" if label.starts_with("terminal-") => {
                std::thread::spawn(move || {
                    if target.is_visible().unwrap_or(false)
                        && !target.is_minimized().unwrap_or(true)
                    {
                        let _ = target.eval("window.testRestored=true;void 0");
                    }
                });
            }
            "close-menu-tab" if label.starts_with("terminal-") => {
                crate::menu::close_active(&target)
            }
            "destroy-terminal" if label.starts_with("terminal-") => {
                std::thread::spawn(move || {
                    let _ = target.destroy();
                });
            }
            "check_clipboard" => {
                let _ = fs::write(dir.join("check"), b"ready");
            }
            "interrupt" => exit
                .state::<crate::commands::App>()
                .interrupt_desktop(&label),
            "try-quit" => crate::request_quit(&exit),
            "main-hidden" | "main-restored" => {
                let main = exit.get_webview_window("main").unwrap();
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        if main.is_visible().ok() == Some(step == "main-restored") {
                            let _ = target.eval(format!(
                                "(window.milestones??=new Set()).add('{step}');void 0"
                            ));
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(40));
                    }
                });
            }
            "drop" | "drop_large" | "panel-large" | "panel-folder" => {
                let x = if step.starts_with("panel-") {
                    1090
                } else {
                    140
                };
                let name = if step == "drop" || step == "panel-folder" {
                    "资料"
                } else {
                    "cancel.bin"
                };
                let _ = target.emit_to(
                    label.as_str(),
                    "tauri://drag-drop",
                    serde_json::json!({
                        "paths":[dir.join(name)],"position":{"x":x,"y":200}
                    }),
                );
            }
            "home" | "ssh-only" | "desktop" | "both" | "connecting" | "terminal" | "vim"
            | "tabs" | "picker" | "sessions" | "files" | "conflict" | "search-p1" | "file-only" => {
                snapshot(&target, dir.join(format!("{step}.tiff")))
            }
            "close_native" => {
                let _ = target.close();
            }
            "done" => {
                if exit.state::<crate::commands::App>().has_sessions() {
                    println!("SMOKE ERROR: session still registered");
                    exit.exit(1);
                    return;
                }
                let handle = exit.clone();
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        if SHELL_TASKS.load(Ordering::SeqCst) == 0
                            && handle
                                .state::<crate::commands::App>()
                                .lifecycle
                                .tasks
                                .is_empty()
                        {
                            println!("SMOKE shell tasks remaining: 0");
                            println!("SMOKE OK");
                            handle.exit(0);
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    println!("SMOKE ERROR: shell task did not terminate");
                    handle.exit(1);
                });
            }
            _ => {
                println!("SMOKE {label}: {step}");
                if step.starts_with("ERROR") {
                    exit.exit(1);
                    return;
                }
                let key = serde_json::to_string(&step).unwrap();
                for view in exit.webview_windows().values() {
                    let _ = view.eval(format!("(window.milestones??=new Set()).add({key});void 0"));
                }
            }
        }
    });
    drive(win);
    Ok(())
}

pub fn drive(win: WebviewWindow) {
    let terminal = std::env::var_os("VNC_E2E_TERMINAL").is_some();
    let fixture = |prefix: &str| {
        let var = |name: &str| std::env::var(format!("VNC_{prefix}_{name}")).unwrap();
        if terminal {
            serde_json::json!({"fingerprint": var("FINGERPRINT"), "port":var("PORT"), "ssh":var("SSH")})
        } else {
            serde_json::json!({"fingerprint":var("FINGERPRINT"),"port":var("PORT"),"ssh":var("SSH"),"vnc":var("DESKTOP")})
        }
    };
    let (driver, args) = if terminal {
        let key = std::env::var("VNC_E2E_CONFIG").unwrap() + "/fixture";
        (
            if std::env::var_os("VNC_E2E_P1").is_some() {
                include_str!("../../scripts/smoke-terminal-p1.js")
            } else if std::env::var_os("VNC_E2E_IDLE").is_some() {
                include_str!("../../scripts/smoke-terminal-idle.js")
            } else if std::env::var_os("VNC_E2E_FILES").is_some() {
                include_str!("../../scripts/smoke-terminal-files.js")
            } else if std::env::var_os("VNC_E2E_MULTI").is_some() {
                include_str!("../../scripts/smoke-terminal-multi.js")
            } else {
                include_str!("../../scripts/smoke-terminal.js")
            },
            serde_json::json!([
                win.label(),
                fixture("TEST"),
                fixture("SECOND"),
                key,
                std::env::var_os("VNC_E2E_STRESS").is_some(),
                std::env::var("VNC_E2E_IDLE")
                    .ok()
                    .and_then(|s| s.parse::<u32>().ok())
            ]),
        )
    } else {
        (
            include_str!("../../scripts/smoke.js"),
            if win.label().starts_with("terminal-") {
                serde_json::json!([win.label()])
            } else {
                serde_json::json!([
                    win.label(),
                    fixture("TEST"),
                    fixture("SECOND"),
                    std::env::var_os("VNC_E2E_PARALLEL").is_some()
                ])
            },
        )
    };
    std::thread::spawn(move || {
        let script = format!("if(document.querySelector('.editor,.viewer,.terminal,.file-window') && !window.testStarted) {{ window.testStarted=true; ({driver})(...{args}); }}");
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(400));
            let _ = win.eval(&script);
        }
    });
}

fn snapshot(win: &WebviewWindow, path: PathBuf) {
    let _ = win.with_webview(move |view| {
        // macOS 的 inner() 在此回调期间是主线程上的 WKWebView。
        let webview = unsafe { &*view.inner().cast::<WKWebView>() };
        let done = block2::RcBlock::new(move |image: *mut NSImage, _: *mut NSError| {
            if let Some(data) = unsafe { image.as_ref() }.and_then(|i| i.TIFFRepresentation()) {
                let _ = fs::write(&path, data.to_vec());
            }
        });
        unsafe { webview.takeSnapshotWithConfiguration_completionHandler(None, &done) };
    });
}
