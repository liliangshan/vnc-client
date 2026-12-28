//! 仅编入 e2e 构建。只加载固定的测试流程，不开放调试端口。
use objc2_app_kit::NSImage;
use objc2_foundation::NSError;
use objc2_web_kit::WKWebView;
use std::{fs, path::PathBuf, time::Duration};
use tauri::{App, Emitter, Listener, Manager, WebviewWindow};

pub fn start(app: &mut App) -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::var("VNC_E2E_CONFIG")?);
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
            "check_clipboard" => {
                let _ = fs::write(dir.join("check"), b"ready");
            }
            "interrupt" => exit
                .state::<crate::commands::App>()
                .interrupt_desktop(&label),
            "drop" | "drop_large" => {
                let name = if step == "drop" {
                    "资料"
                } else {
                    "cancel.bin"
                };
                let _ = target.emit_to(
                    label.as_str(),
                    "tauri://drag-drop",
                    serde_json::json!({
                        "paths":[dir.join(name)],"position":{"x":140,"y":200}
                    }),
                );
            }
            "home" | "desktop" | "both" | "connecting" => {
                snapshot(&target, dir.join(format!("{step}.tiff")))
            }
            "close_native" => {
                let _ = target.close();
            }
            "done" => {
                println!("SMOKE OK");
                exit.exit(0);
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
    let fixture = |prefix: &str| {
        let var = |name: &str| std::env::var(format!("VNC_{prefix}_{name}")).unwrap();
        serde_json::json!({"fingerprint":var("FINGERPRINT"),"port":var("PORT"),"ssh":var("SSH"),"vnc":var("DESKTOP")})
    };
    let args = serde_json::json!([win.label(), fixture("TEST"), fixture("SECOND")]);
    std::thread::spawn(move || {
        let script = format!("if(document.querySelector('.editor,.viewer') && !window.testStarted) {{ window.testStarted=true; ({})(...{args}); }}",include_str!("../../scripts/smoke.js"));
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
