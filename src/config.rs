//! 配置与会话持久化。文件位置：%APPDATA%\NotepadRS\settings.json

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 深色主题
    pub dark: bool,
    /// 编辑器字号
    pub font_size: f32,
    /// 显示行号
    pub show_line_numbers: bool,
    /// 自动折行（长行按窗口宽度换行显示）
    pub word_wrap: bool,
    /// 显示工具栏
    pub show_toolbar: bool,
    /// 启动时恢复上次打开的标签
    pub restore_session: bool,
    /// 最近打开的文件
    pub recent: Vec<String>,
    /// 本次会话打开的文件（退出时写入）
    pub session: Vec<String>,
    /// 会话中激活的标签下标
    pub session_active: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: true,
            font_size: 14.0,
            show_line_numbers: true,
            word_wrap: false,
            show_toolbar: true,
            restore_session: true,
            recent: Vec::new(),
            session: Vec::new(),
            session_active: 0,
        }
    }
}

pub fn config_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("NotepadRS");
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(home).join(".notepad-rs");
    }
    PathBuf::from(".")
}

impl Settings {
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        match std::fs::read_to_string(Self::path()) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config_dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), s);
        }
    }

    pub fn push_recent(&mut self, path: &Path) {
        let s = path.to_string_lossy().to_string();
        self.recent.retain(|x| x != &s);
        self.recent.insert(0, s);
        self.recent.truncate(20);
        self.save();
    }
}
