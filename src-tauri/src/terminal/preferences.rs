//! Only two non-sensitive settings. Never accept arbitrary JSON or a path from the webview.
use crate::{
    commands::App,
    error::{AppError, Result},
};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State, WebviewWindow};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    font_size: u8,
    theme: Theme,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            font_size: 14,
            theme: Theme::Dark,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Change {
    Larger {},
    Smaller {},
    ResetSize {},
    Theme { value: Theme },
}

impl Preferences {
    fn validate(self) -> Result<Self> {
        if !(10..=28).contains(&self.font_size) {
            return Err(AppError::other("终端字号应为 10–28"));
        }
        Ok(self)
    }

    fn apply(&mut self, change: Change) -> Result<()> {
        self.validate()?;
        match change {
            Change::Larger {} => self.font_size = (self.font_size + 1).min(28),
            Change::Smaller {} => self.font_size = (self.font_size - 1).max(10),
            Change::ResetSize {} => self.font_size = Self::default().font_size,
            Change::Theme { value } => self.theme = value,
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn terminal_preferences(
    window: WebviewWindow,
    app: State<'_, App>,
) -> Result<Preferences> {
    app.terminals.window(window.label(), |_| Ok(()))?;
    app.preferences
        .get()
        .and_then(Preferences::validate)
        .map_err(|_| AppError::other("无法读取终端外观配置，使用默认外观"))
}

#[tauri::command]
pub async fn change_terminal_preferences(
    window: WebviewWindow,
    app: State<'_, App>,
    change: Change,
) -> Result<()> {
    app.terminals.window(window.label(), |_| Ok(()))?;
    // Relative changes are serialized by JsonFile, even for simultaneous updates in two windows.
    app.preferences
        .update(|p| p.apply(change))
        .map_err(|_| AppError::other("无法保存终端外观，请检查外观配置文件"))?;
    for (label, view) in window.app_handle().webview_windows() {
        if label.starts_with("terminal-") {
            let _ = view.emit_to(label.as_str(), "terminal-appearance-changed", ());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn bounded_appearance_cannot_persist_search_or_credentials() {
        let mut p = Preferences::default();
        assert_eq!(json!(p), json!({"fontSize":14,"theme":"dark"}));
        for _ in 0..32 {
            p.apply(Change::Larger {}).unwrap();
        }
        assert_eq!(p.font_size, 28);
        for _ in 0..32 {
            p.apply(Change::Smaller {}).unwrap();
        }
        assert_eq!(p.font_size, 10);
        p.apply(Change::Theme {
            value: Theme::Light,
        })
        .unwrap();
        p.apply(Change::ResetSize {}).unwrap();
        assert_eq!(json!(p), json!({"fontSize":14,"theme":"light"}));
        for bad in [
            json!({"kind":"theme","value":"other"}),
            json!({"kind":"larger","query":"x"}),
            json!({"kind":"theme","value":"dark","password":"x"}),
        ] {
            assert!(serde_json::from_value::<Change>(bad).is_err());
        }
        assert!(serde_json::from_value::<Preferences>(
            json!({"theme":"dark","fontSize":14,"host":"x"})
        )
        .is_err());
        assert!(Preferences { font_size: 0, ..p }.validate().is_err());
    }
}
