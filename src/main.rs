#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Notepad-RS —— 用 Rust + egui 写的 Windows 文本/代码编辑器。
//!
//! 模块划分：
//!   document  —— 文档模型（文本、编码、换行符、光标、脏标记）
//!   block     —— 列编辑（矩形块选择）的文本操作
//!   highlight —— syntect 语法高亮，输出 egui 的 LayoutJob（带缓存）
//!   editor    —— 编辑区渲染（行号槽 + 高亮文本框 + 光标行指示）
//!   search    —— 查找/替换状态与正则构建
//!   config    —— 配置与会话持久化（%APPDATA%\NotepadRS\settings.json）
//!   fonts     —— 加载系统等宽字体与中文回退字体
//!   app       —— 主窗口：菜单、标签页、状态栏、对话框

mod app;
mod block;
mod config;
mod document;
mod editor;
mod fonts;
mod highlight;
mod search;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([720.0, 460.0])
            .with_title("Notepad-RS"),
        ..Default::default()
    };

    eframe::run_native(
        "Notepad-RS",
        options,
        Box::new(|cc| Ok(Box::new(app::NotepadApp::new(cc)))),
    )
}
