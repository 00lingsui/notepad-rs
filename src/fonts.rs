//! 字体：从系统字体目录加载 Consolas 与中文回退字体。
//!
//! egui 自带字体没有中文字形，不加载的话中文全是豆腐块。
//! Windows 上 msyh.ttc（微软雅黑）一定存在，用 FontData 的 index 字段取第 0 个字面。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};

fn fonts_dir() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    root.join("Fonts")
}

fn read_first(dir: &Path, names: &[&str]) -> Option<Vec<u8>> {
    for name in names {
        let p = dir.join(name);
        if let Ok(bytes) = std::fs::read(&p) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = fonts_dir();

    // 等宽：Consolas 是 Windows 上最舒服的代码字体
    if let Some(bytes) = read_first(&dir, &["consola.ttf", "cour.ttf", "lucon.ttf"]) {
        fonts
            .font_data
            .insert("mono_system".to_owned(), Arc::new(FontData::from_owned(bytes)));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
            list.insert(0, "mono_system".to_owned());
        }
    }

    // 中文回退（同时也补全拉丁字母里的缺字）
    if let Some(bytes) = read_first(&dir, &["msyh.ttc", "Deng.ttf", "simhei.ttf", "simsun.ttc"]) {
        let mut data = FontData::from_owned(bytes);
        data.index = 0;
        fonts.font_data.insert("cjk".to_owned(), Arc::new(data));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&family) {
                if !list.iter().any(|f| f == "cjk") {
                    list.push("cjk".to_owned());
                }
            }
        }
    }

    ctx.set_fonts(fonts);
}
