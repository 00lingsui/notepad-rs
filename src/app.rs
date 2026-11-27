//! 主窗口：菜单栏、工具栏、标签页、查找栏、状态栏、对话框。

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, Key, Modifiers, RichText};

use crate::block::BlockSel;
use crate::config::Settings;
use crate::document::{char_to_byte, encoding_label, to_encoding, Document, Eol};
use crate::editor::{self, Palette};
use crate::highlight::Highlighter;
use crate::search::{self, FindState};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt {
    /// 退出前有未保存文件
    Exit,
    /// 关闭指定标签前确认
    CloseTab(usize),
}

fn shortcut(ctx: &egui::Context, m: Modifiers, k: Key) -> bool {
    ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(m, k)))
}

fn ctrl_shift() -> Modifiers {
    Modifiers {
        alt: false,
        ctrl: true,
        shift: true,
        mac_cmd: false,
        command: true,
    }
}

fn short_path(p: &str) -> String {
    let path = std::path::Path::new(p);
    match (
        path.parent().and_then(|d| d.file_name()),
        path.file_name(),
    ) {
        (Some(dir), Some(name)) => format!(
            "{}\\{}",
            dir.to_string_lossy(),
            name.to_string_lossy()
        ),
        _ => p.to_string(),
    }
}

fn now_string() -> String {
    use time::OffsetDateTime;
    let t = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

pub struct NotepadApp {
    docs: Vec<Document>,
    active: usize,
    next_id: u64,
    untitled_seq: u32,

    settings: Settings,
    saved_snapshot: (bool, u32, bool, bool, bool),
    applied_dark: bool,

    hl: Highlighter,
    find: FindState,
    /// 列选（Alt+拖拽）状态
    block: editor::BlockState,

    // 跨帧的一次性请求
    pending_select: Option<(usize, usize)>,
    pending_reveal: Option<usize>,

    // 对话框状态
    goto_open: bool,
    goto_text: String,
    focus_goto: bool,
    about_open: bool,
    help_open: bool,
    prompt: Option<Prompt>,

    focus_find: bool,
    allow_close: bool,
    want_exit: bool,
    fullscreen: bool,

    message: String,
    message_at: Instant,
}

impl NotepadApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::fonts::install(&cc.egui_ctx);

        let settings = Settings::load();
        let saved_snapshot = (
            settings.dark,
            settings.font_size.to_bits(),
            settings.show_line_numbers,
            settings.show_toolbar,
            settings.restore_session,
        );
        let restore = if settings.restore_session {
            settings.session.clone()
        } else {
            Vec::new()
        };
        let session_active = settings.session_active;

        let mut app = Self {
            docs: Vec::new(),
            active: 0,
            next_id: 1,
            untitled_seq: 0,
            settings,
            saved_snapshot,
            applied_dark: false,
            hl: Highlighter::new(),
            find: FindState::default(),
            block: editor::BlockState::default(),
            pending_select: None,
            pending_reveal: None,
            goto_open: false,
            goto_text: String::new(),
            focus_goto: false,
            about_open: false,
            help_open: false,
            prompt: None,
            focus_find: false,
            allow_close: false,
            want_exit: false,
            fullscreen: false,
            message: String::new(),
            message_at: Instant::now(),
        };

        // 命令行参数里的文件（拖到 exe 图标上也能打开）
        let mut opened = 0usize;
        for arg in std::env::args().skip(1) {
            let p = PathBuf::from(&arg);
            if p.is_file() {
                app.open_path(p);
                opened += 1;
            }
        }

        if opened == 0 {
            for p in restore {
                let path = PathBuf::from(&p);
                if path.is_file() {
                    app.open_path(path);
                }
            }
        }

        if app.docs.is_empty() {
            app.new_doc();
        } else {
            app.active = session_active.min(app.docs.len() - 1);
        }

        app.apply_theme(&cc.egui_ctx);

        // 开发/验证用：预设一个列选，方便截图核对几何（正常使用不会触发）
        //   NOTEPAD_RS_BLOCK_DEMO=1 → 第 2–5 行、第 10–12 列的矩形块
        //   NOTEPAD_RS_BLOCK_DEMO=2 → 同上位置的零宽插入点
        if let Ok(mode) = std::env::var("NOTEPAD_RS_BLOCK_DEMO") {
            if let Some(d) = app.docs.get(app.active) {
                let sel = if mode == "2" {
                    BlockSel {
                        anchor_line: 1,
                        anchor_col: 10,
                        caret_line: 4,
                        caret_col: 10,
                    }
                } else {
                    BlockSel {
                        anchor_line: 1,
                        anchor_col: 9,
                        caret_line: 4,
                        caret_col: 12,
                    }
                };
                app.block.sel = Some(sel);
                app.block.doc = Some(d.id);
            }
        }

        app
    }

    // ---------- 主题 / 配置 ----------

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let dark = self.settings.dark;
        let pal = Palette::new(dark);
        let mut visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.selection.bg_fill = pal.selection;
        visuals.extreme_bg_color = pal.bg;
        visuals.panel_fill = if dark {
            Color32::from_rgb(0x22, 0x27, 0x2E)
        } else {
            Color32::from_rgb(0xF2, 0xF2, 0xF2)
        };
        ctx.set_visuals(visuals);
        self.applied_dark = dark;
    }

    fn persist_if_changed(&mut self) {
        let snap = (
            self.settings.dark,
            self.settings.font_size.to_bits(),
            self.settings.show_line_numbers,
            self.settings.show_toolbar,
            self.settings.restore_session,
        );
        if snap != self.saved_snapshot {
            self.saved_snapshot = snap;
            self.settings.save();
        }
    }

    fn sync_session(&mut self) {
        self.settings.session = self
            .docs
            .iter()
            .filter_map(|d| d.path.as_ref().map(|p| p.to_string_lossy().to_string()))
            .collect();
        self.settings.session_active = self.active;
        self.settings.save();
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.message = msg.into();
        self.message_at = Instant::now();
    }

    // ---------- 文档操作 ----------

    fn new_doc(&mut self) {
        self.untitled_seq += 1;
        let id = self.next_id;
        self.next_id += 1;
        self.docs
            .push(Document::untitled(id, self.untitled_seq.max(1)));
        self.active = self.docs.len() - 1;
        self.sync_session();
    }

    fn open_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("打开文件")
            .add_filter(
                "文本文件",
                &["txt", "md", "log", "ini", "json", "csv", "xml", "html", "css", "js", "rs"],
            )
            .add_filter("所有文件", &["*"])
            .pick_files();
        if let Some(paths) = picked {
            for p in paths {
                self.open_path(p);
            }
        }
    }

    fn open_path(&mut self, path: PathBuf) {
        if let Some(i) = self
            .docs
            .iter()
            .position(|d| d.path.as_deref() == Some(path.as_path()))
        {
            self.active = i;
            return;
        }
        let id = self.next_id;
        let result = Document::from_path(id, &path);
        match result {
            Ok(mut doc) => {
                doc.syntax = self.hl.detect(&path);
                self.next_id += 1;
                self.docs.push(doc);
                self.active = self.docs.len() - 1;
                self.settings.push_recent(&path);
                self.sync_session();
            }
            Err(e) => self.toast(e),
        }
    }

    fn save_doc(&mut self, i: usize) -> bool {
        if i >= self.docs.len() {
            return false;
        }
        let path = match self.docs[i].path.clone() {
            Some(p) => p,
            None => {
                let name = self.docs[i].file_name();
                let picked = rfd::FileDialog::new()
                    .set_title("另存为")
                    .set_file_name(name.as_str())
                    .add_filter("文本文件", &["txt"])
                    .add_filter("所有文件", &["*"])
                    .save_file();
                match picked {
                    Some(p) => p,
                    None => {
                        self.toast("已取消保存");
                        return false;
                    }
                }
            }
        };
        let saved = self.docs[i].save_to(path.clone());
        match saved {
            Ok(()) => {
                self.settings.push_recent(&path);
                self.sync_session();
                self.toast(format!("已保存 {}", path.display()));
                true
            }
            Err(e) => {
                self.toast(e);
                false
            }
        }
    }

    fn save_active(&mut self) {
        let i = self.active;
        self.save_doc(i);
    }

    fn save_as(&mut self) {
        if self.docs.is_empty() {
            return;
        }
        let name = self.docs[self.active].file_name();
        let picked = rfd::FileDialog::new()
            .set_title("另存为")
            .set_file_name(name.as_str())
            .add_filter("文本文件", &["txt"])
            .add_filter("所有文件", &["*"])
            .save_file();
        if let Some(p) = picked {
            let res = self.docs[self.active].save_to(p.clone());
            match res {
                Ok(()) => {
                    self.settings.push_recent(&p);
                    self.sync_session();
                    self.toast(format!("已保存 {}", p.display()));
                }
                Err(e) => self.toast(e),
            }
        }
    }

    fn save_all(&mut self) -> bool {
        for i in 0..self.docs.len() {
            if self.docs[i].dirty && !self.save_doc(i) {
                return false;
            }
        }
        true
    }

    fn reload_active(&mut self) {
        if self.docs.is_empty() {
            return;
        }
        let res = self.docs[self.active].reload();
        match res {
            Ok(()) => self.toast("已重新载入"),
            Err(e) => self.toast(e),
        }
    }

    fn any_dirty(&self) -> bool {
        self.docs.iter().any(|d| d.dirty)
    }

    fn request_close(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        if self.docs[i].dirty {
            self.prompt = Some(Prompt::CloseTab(i));
        } else {
            self.remove_tab(i);
        }
    }

    fn remove_tab(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        self.docs.remove(i);
        if self.docs.is_empty() {
            self.untitled_seq += 1;
            let id = self.next_id;
            self.next_id += 1;
            self.docs
                .push(Document::untitled(id, self.untitled_seq.max(1)));
            self.active = 0;
        } else if self.active >= self.docs.len() {
            self.active = self.docs.len() - 1;
        } else if self.active > i {
            self.active -= 1;
        }
        self.sync_session();
    }

    fn next_tab(&mut self) {
        if self.docs.len() > 1 {
            self.active = (self.active + 1) % self.docs.len();
            self.sync_session();
        }
    }

    fn zoom(&mut self, dir: f32) {
        self.settings.font_size = (self.settings.font_size + dir).clamp(9.0, 48.0);
    }

    fn insert_datetime(&mut self) {
        if self.docs.is_empty() {
            return;
        }
        let s = now_string();
        let caret = self.docs[self.active].insert_at_caret(&s);
        self.pending_select = Some((caret, caret));
    }

    fn goto_line(&mut self, line: usize) {
        if self.docs.is_empty() {
            return;
        }
        let line = line.clamp(1, self.docs[self.active].line_count);
        let ch = self.docs[self.active].char_of_line_start(line);
        self.pending_select = Some((ch, ch));
        self.pending_reveal = Some(line - 1);
    }

    // ---------- 查找 / 替换 ----------

    fn open_find(&mut self, replace_mode: bool) {
        self.find.open = true;
        self.find.replace_mode = replace_mode;
        self.focus_find = true;
        // 把选中的单行文本带进查找框
        if let Some(d) = self.docs.get(self.active) {
            if d.sel_end > d.sel_start {
                let a = char_to_byte(&d.text, d.sel_start);
                let b = char_to_byte(&d.text, d.sel_end);
                if let Some(sel) = d.text.get(a..b) {
                    if !sel.contains('\n') && !sel.is_empty() && sel.chars().count() <= 200 {
                        let owned = sel.to_string();
                        self.find.pattern = owned;
                    }
                }
            }
        }
    }

    fn count_matches(&mut self) {
        let re = match self.find.build() {
            Ok(re) => re,
            Err(e) => {
                self.find.message = e;
                return;
            }
        };
        if let Some(doc) = self.docs.get(self.active) {
            let n = search::all_matches(&re, &doc.text).len();
            self.find.hits = n;
            self.find.message = format!("共 {n} 处匹配");
        }
    }

    fn do_find(&mut self, forward: bool) {
        let re = match self.find.build() {
            Ok(re) => re,
            Err(e) => {
                self.find.message = e;
                return;
            }
        };
        let Some(doc) = self.docs.get(self.active) else {
            return;
        };
        let hits = search::all_matches(&re, &doc.text);
        self.find.hits = hits.len();
        if hits.is_empty() {
            self.find.message = "未找到匹配".to_string();
            return;
        }

        let has_sel = doc.sel_end > doc.sel_start;
        let anchor = if has_sel {
            if forward {
                doc.sel_end
            } else {
                doc.sel_start
            }
        } else {
            doc.caret
        };

        let found = if forward {
            hits.iter().copied().find(|(s, _)| *s >= anchor)
        } else {
            hits.iter()
                .copied()
                .rev()
                .find(|(_, e)| *e <= anchor)
        };

        let picked = match found {
            Some(t) => t,
            None => {
                if self.find.wrap_around {
                    if forward {
                        hits[0]
                    } else {
                        *hits.last().unwrap_or(&hits[0])
                    }
                } else {
                    self.find.message = if forward {
                        "已到文件末尾".to_string()
                    } else {
                        "已到文件开头".to_string()
                    };
                    return;
                }
            }
        };

        let line = self.docs[self.active].line_of_char(picked.0);
        self.pending_select = Some(picked);
        self.pending_reveal = Some(line.saturating_sub(1));
        self.find.message = format!("第 {line} 行 · 共 {} 处", hits.len());
    }

    /// 当前选区正好是一个匹配时替换它，返回是否替换了
    fn replace_selection(&mut self) -> bool {
        let re = match self.find.build() {
            Ok(re) => re,
            Err(e) => {
                self.find.message = e;
                return false;
            }
        };
        let repl = self.find.replacement_literal();
        let Some(doc) = self.docs.get_mut(self.active) else {
            return false;
        };
        let (s, e) = (doc.sel_start, doc.sel_end);
        if e <= s {
            return false;
        }
        let bs = char_to_byte(&doc.text, s);
        let be = char_to_byte(&doc.text, e);
        let slice = doc.text[bs..be].to_string();
        let covers_whole = match re.find(&slice) {
            Some(m) => m.start() == 0 && m.end() == slice.len(),
            None => false,
        };
        if !covers_whole {
            return false;
        }
        let new = re.replace(&slice, repl.as_str()).into_owned();
        let added = new.chars().count();
        doc.text.replace_range(bs..be, &new);
        doc.dirty = true;
        doc.revision = doc.revision.wrapping_add(1);
        doc.caret = s + added;
        doc.sel_start = doc.caret;
        doc.sel_end = doc.caret;
        doc.recount();
        true
    }

    fn do_replace(&mut self) {
        self.replace_selection();
        self.do_find(true);
    }

    fn replace_all(&mut self) {
        let re = match self.find.build() {
            Ok(re) => re,
            Err(e) => {
                self.find.message = e;
                return;
            }
        };
        let repl = self.find.replacement_literal();
        let Some(doc) = self.docs.get_mut(self.active) else {
            return;
        };
        let before = doc.text.clone();
        let n = re.find_iter(&before).count();
        if n == 0 {
            self.find.message = "未找到匹配".to_string();
            return;
        }
        let after = re.replace_all(&before, repl.as_str()).into_owned();
        doc.text = after;
        doc.dirty = true;
        doc.revision = doc.revision.wrapping_add(1);
        doc.caret = 0;
        doc.sel_start = 0;
        doc.sel_end = 0;
        doc.recount();
        self.find.message = format!("已替换 {n} 处");
        self.find.hits = 0;
    }

    // ---------- 快捷键 ----------

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if shortcut(ctx, Modifiers::CTRL, Key::N) {
            self.new_doc();
        }
        if shortcut(ctx, Modifiers::CTRL, Key::O) {
            self.open_dialog();
        }
        if shortcut(ctx, Modifiers::CTRL, Key::S) {
            self.save_active();
        }
        if shortcut(ctx, ctrl_shift(), Key::S) {
            self.save_as();
        }
        if shortcut(ctx, Modifiers::CTRL, Key::W) {
            let i = self.active;
            self.request_close(i);
        }
        if shortcut(ctx, Modifiers::CTRL, Key::F) {
            self.open_find(false);
        }
        if shortcut(ctx, Modifiers::CTRL, Key::H) {
            self.open_find(true);
        }
        if shortcut(ctx, Modifiers::CTRL, Key::G) {
            self.goto_open = true;
            self.focus_goto = true;
        }
        if shortcut(ctx, Modifiers::CTRL, Key::Tab) {
            self.next_tab();
        }
        if shortcut(ctx, Modifiers::CTRL, Key::Equals) {
            self.zoom(1.0);
        }
        if shortcut(ctx, Modifiers::CTRL, Key::Minus) {
            self.zoom(-1.0);
        }
        if shortcut(ctx, Modifiers::CTRL, Key::Num0) {
            self.settings.font_size = 14.0;
        }
        if shortcut(ctx, Modifiers::ALT, Key::Z) {
            self.settings.word_wrap = !self.settings.word_wrap;
        }

        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F3)) {
            self.do_find(true);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F3)) {
            self.do_find(false);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.insert_datetime();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F11)) {
            self.fullscreen = !self.fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.find.open {
                self.find.open = false;
            }
            if self.goto_open {
                self.goto_open = false;
            }
        }
    }

    fn handle_dropped(&mut self, ctx: &egui::Context) {
        let paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for p in paths {
            self.open_path(p);
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.any_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.prompt = Some(Prompt::Exit);
        }
    }

    // ---------- 菜单 ----------

    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.menu_button("文件", |ui| self.file_menu(ui));
                ui.menu_button("编辑", |ui| self.edit_menu(ui));
                ui.menu_button("搜索", |ui| self.search_menu(ui));
                ui.menu_button("视图", |ui| self.view_menu(ui));
                ui.menu_button("编码", |ui| self.encoding_menu(ui));
                ui.menu_button("语言", |ui| self.language_menu(ui));
                ui.menu_button("帮助", |ui| self.help_menu(ui));
            });

            if self.settings.show_toolbar {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui.button("新建").clicked() {
                        self.new_doc();
                    }
                    if ui.button("打开").clicked() {
                        self.open_dialog();
                    }
                    if ui.button("保存").clicked() {
                        self.save_active();
                    }
                    ui.separator();
                    if ui.button("查找").clicked() {
                        self.open_find(false);
                    }
                    if ui.button("替换").clicked() {
                        self.open_find(true);
                    }
                    ui.separator();
                    if ui.button("主题").clicked() {
                        self.settings.dark = !self.settings.dark;
                    }
                    if ui.button("字号 −").clicked() {
                        self.zoom(-1.0);
                    }
                    if ui.button("字号 +").clicked() {
                        self.zoom(1.0);
                    }
                });
            }
        });
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        if ui.button("新建\t\tCtrl+N").clicked() {
            self.new_doc();
            ui.close_menu();
        }
        if ui.button("打开…\t\tCtrl+O").clicked() {
            self.open_dialog();
            ui.close_menu();
        }
        ui.menu_button("打开最近", |ui| {
            let recent = self.settings.recent.clone();
            if recent.is_empty() {
                ui.weak("（暂无）");
            }
            for p in recent {
                if ui.button(short_path(&p)).clicked() {
                    self.open_path(PathBuf::from(p));
                    ui.close_menu();
                }
            }
            ui.separator();
            if ui.button("清空列表").clicked() {
                self.settings.recent.clear();
                self.settings.save();
                ui.close_menu();
            }
        });
        ui.separator();
        if ui.button("保存\t\tCtrl+S").clicked() {
            self.save_active();
            ui.close_menu();
        }
        if ui.button("另存为…\tCtrl+Shift+S").clicked() {
            self.save_as();
            ui.close_menu();
        }
        if ui.button("全部保存").clicked() {
            self.save_all();
            ui.close_menu();
        }
        if ui.button("重新载入").clicked() {
            self.reload_active();
            ui.close_menu();
        }
        ui.separator();
        if ui.button("关闭标签\tCtrl+W").clicked() {
            let i = self.active;
            self.request_close(i);
            ui.close_menu();
        }
        if ui.button("退出").clicked() {
            self.want_exit = true;
            ui.close_menu();
        }
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui) {
        if ui.button("全选\t\tCtrl+A").clicked() {
            let n = self.docs.get(self.active).map(|d| d.char_count).unwrap_or(0);
            self.pending_select = Some((0, n));
            ui.close_menu();
        }
        if ui.button("插入日期时间\tF5").clicked() {
            self.insert_datetime();
            ui.close_menu();
        }
        if ui.button("取消列选\t\tEsc").clicked() {
            self.block.clear();
            ui.close_menu();
        }
        ui.separator();
        ui.weak("撤销/重做、复制/粘贴/剪切用系统快捷键");
        ui.weak("Alt + 拖拽 = 列选（矩形块），选中后可直接键入 / 删除 / 复制粘贴");
    }

    fn search_menu(&mut self, ui: &mut egui::Ui) {
        if ui.button("查找…\t\tCtrl+F").clicked() {
            self.open_find(false);
            ui.close_menu();
        }
        if ui.button("替换…\t\tCtrl+H").clicked() {
            self.open_find(true);
            ui.close_menu();
        }
        ui.separator();
        if ui.button("查找下一个\tF3").clicked() {
            self.do_find(true);
            ui.close_menu();
        }
        if ui.button("查找上一个\tShift+F3").clicked() {
            self.do_find(false);
            ui.close_menu();
        }
        if ui.button("转到行…\tCtrl+G").clicked() {
            self.goto_open = true;
            self.focus_goto = true;
            ui.close_menu();
        }
        if ui.button("统计匹配数").clicked() {
            self.count_matches();
            ui.close_menu();
        }
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.settings.show_line_numbers, "显示行号");
        ui.checkbox(&mut self.settings.word_wrap, "自动折行\tAlt+Z");
        ui.checkbox(&mut self.settings.show_toolbar, "显示工具栏");
        ui.checkbox(&mut self.settings.restore_session, "启动时恢复上次标签");
        ui.separator();
        if ui.button("切换深色/浅色主题").clicked() {
            self.settings.dark = !self.settings.dark;
            ui.close_menu();
        }
        ui.horizontal(|ui| {
            if ui.button("缩小").clicked() {
                self.zoom(-1.0);
            }
            if ui.button("放大").clicked() {
                self.zoom(1.0);
            }
            if ui.button("重置字号").clicked() {
                self.settings.font_size = 14.0;
            }
        });
        ui.separator();
        if ui.button("全屏\t\tF11").clicked() {
            self.fullscreen = !self.fullscreen;
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            ui.close_menu();
        }
    }

    fn encoding_menu(&mut self, ui: &mut egui::Ui) {
        let current = self
            .docs
            .get(self.active)
            .map(|d| format!("{} / {}", encoding_label(d.enc, d.bom), d.eol.label()))
            .unwrap_or_default();
        ui.weak(format!("当前：{current}"));
        ui.separator();

        let items: [(&str, &str, bool); 5] = [
            ("UTF-8", "UTF-8", false),
            ("UTF-8 with BOM", "UTF-8", true),
            ("GB18030（中文）", "GB18030", false),
            ("Big5（繁体）", "Big5", false),
            ("UTF-16 LE", "UTF-16LE", true),
        ];
        for (label, key, bom) in items {
            if ui.button(label).clicked() {
                if let Some(doc) = self.docs.get_mut(self.active) {
                    doc.enc = to_encoding(key);
                    doc.bom = bom;
                }
                self.toast(format!("编码已设为 {label}，保存后生效"));
                ui.close_menu();
            }
        }

        ui.separator();
        ui.weak("换行符（保存时写入）");
        for eol in [Eol::Crlf, Eol::Lf, Eol::Cr] {
            if ui.button(format!("转为 {}", eol.label())).clicked() {
                if let Some(doc) = self.docs.get_mut(self.active) {
                    doc.eol = eol;
                }
                self.toast(format!("换行符已设为 {}", eol.label()));
                ui.close_menu();
            }
        }
    }

    fn language_menu(&mut self, ui: &mut egui::Ui) {
        let names: Vec<String> = self.hl.syntax_names().to_vec();
        let current = self
            .docs
            .get(self.active)
            .map(|d| d.syntax.clone())
            .unwrap_or_default();
        ui.weak(format!("当前：{current}"));
        ui.separator();
        egui::ScrollArea::vertical()
            .max_height(420.0)
            .show(ui, |ui| {
                for name in names {
                    let selected = name == current;
                    if ui.selectable_label(selected, name.as_str()).clicked() {
                        if let Some(doc) = self.docs.get_mut(self.active) {
                            doc.syntax = name.clone();
                        }
                        ui.close_menu();
                    }
                }
            });
    }

    fn help_menu(&mut self, ui: &mut egui::Ui) {
        if ui.button("快捷键一览").clicked() {
            self.help_open = true;
            ui.close_menu();
        }
        if ui.button("关于 Notepad-RS").clicked() {
            self.about_open = true;
            ui.close_menu();
        }
    }

    // ---------- 标签栏 ----------

    fn tab_bar(&mut self, ctx: &egui::Context) {
        let tabs: Vec<(usize, String, bool)> = self
            .docs
            .iter()
            .enumerate()
            .map(|(i, d)| (i, d.tab_title(), i == self.active))
            .collect();

        egui::TopBottomPanel::top("tabs").show(ctx, |ui| {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let mut to_close: Option<usize> = None;
                    for (i, title, is_active) in &tabs {
                        let resp =
                            ui.selectable_label(*is_active, RichText::new(title.as_str()).size(13.0));
                        if resp.clicked() {
                            self.active = *i;
                        }
                        if resp.middle_clicked() {
                            to_close = Some(*i);
                        }
                        if ui.small_button("✕").clicked() {
                            to_close = Some(*i);
                        }
                        ui.separator();
                    }
                    if let Some(i) = to_close {
                        self.request_close(i);
                    }
                });
            });
        });

        if self.active != self.settings.session_active {
            self.sync_session();
        }
    }

    // ---------- 状态栏 ----------

    fn status_bar(&mut self, ctx: &egui::Context) {
        let info = self.docs.get(self.active).map(|d| {
            (
                d.caret_line,
                d.caret_col,
                d.sel_end.saturating_sub(d.sel_start),
                d.char_count,
                d.line_count,
                encoding_label(d.enc, d.bom),
                d.eol.label().to_string(),
                d.syntax.clone(),
            )
        });
        let toast = if self.message_at.elapsed().as_secs_f32() < 4.0 {
            Some(self.message.clone())
        } else {
            None
        };

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                match &info {
                    Some((line, col, sel, chars, lines, enc, eol, syntax)) => {
                        ui.label(format!("行 {line}，列 {col}"));
                        ui.separator();
                        ui.label(format!("选中 {sel}"));
                        ui.separator();
                        ui.label(format!("{chars} 字符"));
                        ui.separator();
                        ui.label(format!("{lines} 行"));
                        ui.separator();
                        ui.label(enc.as_str());
                        ui.separator();
                        ui.label(eol.as_str());
                        ui.separator();
                        ui.label(syntax.as_str());
                    }
                    None => {
                        ui.label("就绪");
                    }
                }

                if let Some(sel) = self.block.sel {
                    let text = if sel.is_empty() {
                        format!("列编辑 {} 行 · 第 {} 列", sel.line_count(), sel.c0() + 1)
                    } else {
                        format!("列选 {} 行 × {} 列", sel.line_count(), sel.col_count())
                    };
                    ui.separator();
                    ui.label(
                        RichText::new(text)
                            .size(12.0)
                            .color(Color32::from_rgb(0x2F, 0x6F, 0xB8)),
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(t) = &toast {
                        ui.label(
                            RichText::new(t.as_str())
                                .size(12.0)
                                .color(Color32::from_rgb(0x3B, 0x9E, 0x5A)),
                        );
                    }
                });
            });
        });
    }

    // ---------- 查找栏 ----------

    fn find_panel(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("find_panel").show(ctx, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label("查找");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.find.pattern)
                        .hint_text("输入要查找的内容")
                        .desired_width(260.0),
                );
                if self.focus_find {
                    resp.request_focus();
                    self.focus_find = false;
                }
                let submitted = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

                ui.checkbox(&mut self.find.match_case, "区分大小写");
                ui.checkbox(&mut self.find.whole_word, "全词");
                ui.checkbox(&mut self.find.use_regex, "正则");
                ui.checkbox(&mut self.find.wrap_around, "循环");

                if ui.button("上一个").clicked() {
                    self.do_find(false);
                }
                if ui.button("下一个").clicked() {
                    self.do_find(true);
                }
                if submitted {
                    self.do_find(true);
                }
                if ui.button("✕").clicked() {
                    self.find.open = false;
                }
            });

            if self.find.replace_mode {
                ui.horizontal(|ui| {
                    ui.label("替换");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.find.replacement)
                            .hint_text("替换为")
                            .desired_width(260.0),
                    );
                    let submitted =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.button("替换").clicked() {
                        self.do_replace();
                    }
                    if ui.button("全部替换").clicked() {
                        self.replace_all();
                    }
                    if ui.button("统计").clicked() {
                        self.count_matches();
                    }
                    if submitted {
                        self.do_replace();
                    }
                });
            }

            ui.horizontal(|ui| {
                if self.find.message.is_empty() {
                    ui.weak("回车 = 下一个　F3 / Shift+F3　Esc 关闭");
                } else {
                    ui.weak(self.find.message.clone());
                }
            });
            ui.add_space(2.0);
        });
    }

    // ---------- 主编辑区 ----------

    fn central(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.docs.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label("没有打开的文件");
                });
                return;
            }
            let i = self.active.min(self.docs.len() - 1);
            self.active = i;
            let reveal = self.pending_reveal.take();
            let out = editor::show(
                ui,
                &mut self.docs[i],
                &self.hl,
                self.settings.dark,
                self.settings.font_size,
                self.settings.show_line_numbers,
                self.settings.word_wrap,
                &mut self.pending_select,
                reveal,
                &mut self.block,
            );
            if out.zoom_delta != 0.0 {
                let size = self.settings.font_size + out.zoom_delta * 0.05;
                self.settings.font_size = size.clamp(9.0, 48.0);
            }
        });
    }

    // ---------- 对话框 ----------

    fn goto_dialog(&mut self, ctx: &egui::Context) {
        if !self.goto_open {
            return;
        }
        let mut open = true;
        let mut jump = false;
        egui::Window::new("转到行")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, -80.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("行号");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.goto_text).desired_width(90.0),
                    );
                    if self.focus_goto {
                        resp.request_focus();
                        self.focus_goto = false;
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        jump = true;
                    }
                });
                let max_line = self.docs.get(self.active).map(|d| d.line_count).unwrap_or(1);
                ui.weak(format!("1 – {max_line}"));
                ui.horizontal(|ui| {
                    if ui.button("跳转").clicked() {
                        jump = true;
                    }
                    if ui.button("取消").clicked() {
                        open = false;
                    }
                });
            });
        if jump {
            if let Ok(n) = self.goto_text.trim().parse::<usize>() {
                self.goto_line(n);
            }
            open = false;
        }
        self.goto_open = open;
    }

    fn about_dialog(&mut self, ctx: &egui::Context) {
        if !self.about_open {
            return;
        }
        let mut open = true;
        egui::Window::new("关于 Notepad-RS")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, -60.0))
            .show(ctx, |ui| {
                ui.heading(format!("Notepad-RS {VERSION}"));
                ui.label("用 Rust + egui 写的 Windows 文本 / 代码编辑器。");
                ui.add_space(6.0);
                ui.label("· 多标签、语法高亮（syntect）、行号");
                ui.label("· 编码识别与转换（UTF-8 / GB18030 / Big5 / UTF-16）");
                ui.label("· 换行符 CRLF / LF / CR");
                ui.label("· 查找替换支持正则、全词、循环");
                ui.add_space(6.0);
                ui.weak(format!("配置目录：{}", crate::config::config_dir().display()));
            });
        self.about_open = open;
    }

    fn help_dialog(&mut self, ctx: &egui::Context) {
        if !self.help_open {
            return;
        }
        let mut open = true;
        let rows = [
            ("Ctrl+N", "新建"),
            ("Ctrl+O", "打开"),
            ("Ctrl+S", "保存"),
            ("Ctrl+Shift+S", "另存为"),
            ("Ctrl+W", "关闭标签"),
            ("Ctrl+Tab", "下一个标签"),
            ("Ctrl+F / Ctrl+H", "查找 / 替换"),
            ("F3 / Shift+F3", "查找下一个 / 上一个"),
            ("Ctrl+G", "转到行"),
            ("Ctrl+A", "全选"),
            ("Ctrl+Z / Ctrl+Y", "撤销 / 重做"),
            ("F5", "插入日期时间"),
            ("Alt+Z", "自动折行"),
            ("Alt+拖拽", "列选（矩形块）"),
            ("F11", "全屏"),
            ("Ctrl+滚轮", "缩放字号"),
            ("Esc", "关闭查找栏 / 对话框"),
        ];
        egui::Window::new("快捷键")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, -40.0))
            .show(ctx, |ui| {
                egui::Grid::new("shortcut-grid")
                    .num_columns(2)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        for (k, v) in rows {
                            ui.monospace(k);
                            ui.label(v);
                            ui.end_row();
                        }
                    });
            });
        self.help_open = open;
    }

    fn prompt_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.prompt else {
            return;
        };
        let title = match prompt {
            Prompt::Exit => "退出前确认".to_string(),
            Prompt::CloseTab(i) => self
                .docs
                .get(i)
                .map(|d| d.file_name())
                .unwrap_or_else(|| "文件".to_string()),
        };

        let mut open = true;
        egui::Window::new("未保存的更改")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, -60.0))
            .show(ctx, |ui| {
                match prompt {
                    Prompt::Exit => {
                        ui.label("还有未保存的文件，退出前要保存吗？");
                    }
                    Prompt::CloseTab(_) => {
                        ui.label(format!("「{title}」已修改，要保存吗？"));
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() {
                        match prompt {
                            Prompt::Exit => {
                                if self.save_all() {
                                    self.allow_close = true;
                                    self.prompt = None;
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            }
                            Prompt::CloseTab(i) => {
                                if self.save_doc(i) {
                                    self.remove_tab(i);
                                    self.prompt = None;
                                }
                            }
                        }
                        open = false;
                    }
                    if ui.button("不保存").clicked() {
                        match prompt {
                            Prompt::Exit => {
                                self.allow_close = true;
                                self.prompt = None;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            Prompt::CloseTab(i) => {
                                self.remove_tab(i);
                                self.prompt = None;
                            }
                        }
                        open = false;
                    }
                    if ui.button("取消").clicked() {
                        self.prompt = None;
                        open = false;
                    }
                });
            });

        if !open && self.prompt == Some(prompt) {
            self.prompt = None;
        }
    }
}

impl eframe::App for NotepadApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.applied_dark != self.settings.dark {
            self.apply_theme(ctx);
        }

        self.handle_shortcuts(ctx);
        self.handle_dropped(ctx);
        self.handle_close_request(ctx);

        if self.want_exit {
            self.want_exit = false;
            if self.any_dirty() {
                self.prompt = Some(Prompt::Exit);
            } else {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        self.menu_bar(ctx);
        self.tab_bar(ctx);
        self.status_bar(ctx);
        if self.find.open {
            self.find_panel(ctx);
        }
        self.central(ctx);

        self.goto_dialog(ctx);
        self.about_dialog(ctx);
        self.help_dialog(ctx);
        self.prompt_dialog(ctx);

        self.persist_if_changed();
    }
}
