//! 编辑区渲染：行号槽 + 语法高亮文本框 + 当前行指示。
//!
//! 布局说明（为什么这样写）：
//!   行号槽和文本框都放在 `horizontal_top` 里，两者顶部对齐；行号用
//!   `galley_pos.y + i * row_h` 定位，因此不需要依赖 Galley 的内部行结构。
//!   前提是文本不自动折行（desired_width = ∞），这也正是 Notepad++ 的默认行为。

use eframe::egui::{self, Align2, Color32, FontId, Stroke};

use crate::document::Document;
use crate::highlight::Highlighter;

pub struct Palette {
    pub bg: Color32,
    pub gutter_bg: Color32,
    pub gutter_fg: Color32,
    pub gutter_active: Color32,
    pub active_line: Color32,
    pub border: Color32,
    pub selection: Color32,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                bg: Color32::from_rgb(0x1E, 0x22, 0x28),
                gutter_bg: Color32::from_rgb(0x18, 0x1B, 0x21),
                gutter_fg: Color32::from_rgb(0x5E, 0x66, 0x72),
                gutter_active: Color32::from_rgb(0xDC, 0xE2, 0xEC),
                active_line: Color32::from_rgb(0x26, 0x2C, 0x35),
                border: Color32::from_rgb(0x2C, 0x32, 0x3B),
                selection: Color32::from_rgb(0x2F, 0x4A, 0x6B),
            }
        } else {
            Self {
                bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                gutter_bg: Color32::from_rgb(0xF4, 0xF4, 0xF4),
                gutter_fg: Color32::from_rgb(0xA0, 0xA4, 0xAA),
                gutter_active: Color32::from_rgb(0x1F, 0x23, 0x28),
                active_line: Color32::from_rgb(0xEE, 0xF0, 0xF3),
                border: Color32::from_rgb(0xDD, 0xDF, 0xE3),
                selection: Color32::from_rgb(0xB4, 0xD3, 0xF5),
            }
        }
    }
}

#[derive(Default)]
pub struct EditorOut {
    pub changed: bool,
    /// Ctrl + 滚轮累加值，交给上层换算成字号
    pub zoom_delta: f32,
}

pub fn show(
    ui: &mut egui::Ui,
    doc: &mut Document,
    hl: &Highlighter,
    dark: bool,
    font_size: f32,
    show_numbers: bool,
    pending_select: &mut Option<(usize, usize)>,
    reveal: Option<usize>,
) -> EditorOut {
    let pal = Palette::new(dark);
    let font = FontId::monospace(font_size);

    let row_h = ui.fonts(|f| f.row_height(&font)).max(1.0);
    let char_w = ui.fonts(|f| f.glyph_width(&font, '0')).max(1.0);
    let lines = doc.line_count.max(1);
    let digits = format!("{lines}").len().max(3);
    let gutter_w = if show_numbers {
        char_w * digits as f32 + 16.0
    } else {
        0.0
    };
    let content_h = lines as f32 * row_h + row_h;

    let syntax = doc.syntax.clone();
    let revision = doc.revision;
    let doc_id = doc.id;

    // 面板底色（在滚动区之外画，避免滚动时露出白底）
    ui.painter().rect_filled(ui.max_rect(), 0.0, pal.bg);

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut zoom_delta = 0.0f32;

            let inner = ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;

                let (gutter_rect, _) =
                    ui.allocate_exact_size(egui::vec2(gutter_w, content_h), egui::Sense::hover());

                let mut layouter = |ui: &egui::Ui, text: &str, _wrap_width: f32| {
                    let job = hl.layout_job(text, &syntax, dark, revision, font_size);
                    ui.fonts(|f| f.layout_job(job))
                };

                let text_out = egui::TextEdit::multiline(&mut doc.text)
                    .id(egui::Id::new(("notepad-rs-editor", doc_id)))
                    .font(font.clone())
                    .code_editor()
                    .desired_width(f32::INFINITY)
                    .frame(false)
                    .layouter(&mut layouter)
                    .show(ui);

                (gutter_rect, text_out)
            });

            let (gutter_rect, text_out) = inner.inner;

            let galley_top = text_out.galley_pos.y;
            let editor_id = text_out.response.id;
            let changed = text_out.response.changed();
            if text_out.response.hovered() {
                let (ctrl, delta) = ui.input(|i| (i.modifiers.ctrl, i.smooth_scroll_delta.y));
                if ctrl {
                    zoom_delta = delta;
                }
            }

            // ---- 光标 / 选区 ----
            if let Some(range) = text_out.cursor_range {
                let sorted = range.as_sorted_char_range();
                let caret = range.primary.ccursor.index.min(doc.char_count);
                if caret != doc.caret {
                    doc.caret = caret;
                    doc.refresh_caret_pos();
                }
                doc.sel_start = sorted.start.min(doc.char_count);
                doc.sel_end = sorted.end.min(doc.char_count);
            }

            // ---- 内容变化后的记账 ----
            if changed {
                doc.dirty = true;
                doc.revision = doc.revision.wrapping_add(1);
                doc.recount();
            }

            // ---- 外部要求设置选区（查找 / 转到行）----
            if let Some((a, b)) = pending_select.take() {
                let a = a.min(doc.char_count);
                let b = b.min(doc.char_count);
                let mut state = text_out.state;
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(a),
                        egui::text::CCursor::new(b),
                    )));
                state.store(ui.ctx(), editor_id);
                doc.caret = b;
                doc.sel_start = a;
                doc.sel_end = b;
                doc.refresh_caret_pos();
                ui.ctx().request_repaint();
            }

            // ---- 滚动到指定行 ----
            if let Some(line0) = reveal {
                let y = galley_top + line0 as f32 * row_h;
                let rect = egui::Rect::from_min_size(
                    egui::pos2(gutter_rect.left(), y),
                    egui::vec2(ui.available_width().max(400.0), row_h),
                );
                ui.scroll_to_rect(rect, Some(egui::Align::Center));
            }

            // ---- 行号槽 ----
            if show_numbers && gutter_w > 0.0 {
                let painter = ui.painter();
                painter.rect_filled(gutter_rect, 0.0, pal.gutter_bg);

                let band_y = galley_top + doc.caret_line.saturating_sub(1) as f32 * row_h;
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(gutter_rect.left(), band_y),
                        egui::vec2(gutter_w, row_h),
                    ),
                    0.0,
                    pal.active_line,
                );

                painter.line_segment(
                    [
                        egui::pos2(gutter_rect.right() - 0.5, gutter_rect.top()),
                        egui::pos2(gutter_rect.right() - 0.5, gutter_rect.bottom()),
                    ],
                    Stroke::new(1.0, pal.border),
                );

                // 只画视口内的行号，10 万行的文件也不会卡
                let clip = ui.clip_rect();
                let first = (((clip.top() - galley_top) / row_h).floor() as isize).max(0) as usize;
                let last = ((((clip.bottom() - galley_top) / row_h).ceil() as isize).max(0) as usize)
                    .min(lines.saturating_sub(1));
                let num_font = FontId::monospace(font_size * 0.9);
                for i in first..=last {
                    let y = galley_top + i as f32 * row_h;
                    let color = if i + 1 == doc.caret_line {
                        pal.gutter_active
                    } else {
                        pal.gutter_fg
                    };
                    painter.text(
                        egui::pos2(gutter_rect.right() - 7.0, y),
                        Align2::RIGHT_TOP,
                        format!("{}", i + 1),
                        num_font.clone(),
                        color,
                    );
                }
            }

            EditorOut {
                changed,
                zoom_delta,
            }
        })
        .inner
}
