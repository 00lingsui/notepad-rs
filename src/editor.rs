//! 编辑区渲染：行号槽 + 语法高亮文本框 + 当前行指示。
//!
//! 布局说明（为什么这样写）：
//!   行号槽和文本框都放在 `horizontal_top` 里，两者顶部对齐。
//!
//!   行号**不再**假设「逻辑行 i = 第 i 个渲染行」——开了自动折行之后，
//!   一个逻辑行会占多个渲染行，那个假设会直接错位。现在的做法是遍历
//!   `Galley.rows`：一个 `Row` 就是折行后的一段可见行，`ends_with_newline`
//!   为 true 说明这段是该逻辑行的最后一段。于是：
//!     · 行号只画在逻辑行的第一段上（`prev_ended` 为真时）；
//!     · 当前行高亮从该行第一段的 top 画到最后一段的 bottom；
//!     · 转到行需要滚动时，取该行第一段的 top。
//!   这套映射对「折行 / 不折行」是同一条路径，不会出现两套逻辑各错一半。
//!
//!   这也意味着不再需要自己按 `i * row_h` 算 y：行高直接从 `Row.rect` 拿，
//!   将来行高不等（比如混排行内公式）也不会崩。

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

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    doc: &mut Document,
    hl: &Highlighter,
    dark: bool,
    font_size: f32,
    show_numbers: bool,
    wrap: bool,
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

    // 折行时内容高度事先不可知，行号槽先按一行高占位，稍后按 galley 实际高度补画。
    let gutter_h = if wrap { row_h } else { content_h };

    let syntax = doc.syntax.clone();
    let revision = doc.revision;
    let doc_id = doc.id;

    // 面板底色（在滚动区之外画，避免滚动时露出白底）
    ui.painter().rect_filled(ui.max_rect(), 0.0, pal.bg);

    // 折行时必须用「仅纵向」的滚动区：横向滚动区给内容区的可用宽度是无限的，
    // 任何基于 available_width 的折算都只能靠猜，实测差几十像素就会把行尾裁掉。
    // 只开纵向滚动后，available_width 就等于真正的可见宽度，折行宽度自然准确。
    let scroll = if wrap {
        egui::ScrollArea::vertical()
    } else {
        egui::ScrollArea::both()
    };

    scroll
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut zoom_delta = 0.0f32;

            let inner = ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;

                let (gutter_rect, _) =
                    ui.allocate_exact_size(egui::vec2(gutter_w, gutter_h), egui::Sense::hover());

                // 行号槽占完之后剩下的宽度，就是文本可以用的宽度。
                let wrap_w = if wrap {
                    (ui.available_width() - 8.0).max(120.0)
                } else {
                    f32::INFINITY
                };

                // 诊断：把真实几何写到 %TEMP%，并在界面画出折行边界线。
                if wrap && std::env::var_os("NOTEPAD_RS_DIAG").is_some() {
                    let txt = format!(
                        "frame ui.max_rect={:?}\nui.available_width={:.2}\nclip={:?}\ngutter={:?}\ngutter_w={:.2}\nwrap_w={:.2}\ndesired_right={:.2}\n",
                        ui.max_rect(),
                        ui.available_width(),
                        ui.clip_rect(),
                        gutter_rect,
                        gutter_w,
                        wrap_w,
                        gutter_rect.right() + wrap_w
                    );
                    if let Some(tmp) = std::env::var_os("TEMP") {
                        let _ = std::fs::write(
                            std::path::Path::new(&tmp).join("notepad-rs-diag.txt"),
                            txt,
                        );
                    }
                    let x = gutter_rect.right() + wrap_w;
                    ui.painter().line_segment(
                        [
                            egui::pos2(x, gutter_rect.top()),
                            egui::pos2(x, gutter_rect.top() + 400.0),
                        ],
                        Stroke::new(2.0, Color32::from_rgb(255, 60, 60)),
                    );
                }

                let mut layouter = |ui: &egui::Ui, text: &str, wrap_width: f32| {
                    let mut job = hl.layout_job(text, &syntax, dark, revision, font_size);
                    // 注意：不可折行时 TextEdit 传进来的 wrap_width 是「可用宽度」，
                    // 直接用它就会强制折行，所以必须显式覆盖成无限。
                    job.wrap.max_width = if wrap { wrap_width.max(1.0) } else { f32::INFINITY };
                    ui.fonts(|f| f.layout_job(job))
                };

                let text_out = egui::TextEdit::multiline(&mut doc.text)
                    .id(egui::Id::new(("notepad-rs-editor", doc_id)))
                    .font(font.clone())
                    .code_editor()
                    .desired_width(wrap_w)
                    .frame(false)
                    .layouter(&mut layouter)
                    .show(ui);

                (gutter_rect, text_out)
            });

            let (gutter_rect, text_out) = inner.inner;

            // galley 是 Arc，clone 一下避免后面 move text_out.state 时的借用冲突
            let galley = text_out.galley.clone();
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

            // ---- 逐渲染行扫描：逻辑行号 / 当前行范围 / 目标行 y ----
            // 一遍走完：折行时一个逻辑行有多个 Row，靠 ends_with_newline 划分。
            let clip = ui.clip_rect();
            let mut numbers: Vec<(f32, usize)> = Vec::with_capacity(64);
            let mut band: Option<(f32, f32)> = None;
            let mut reveal_y: Option<f32> = None;
            let mut line_no = 1usize;
            let mut prev_ended = true;

            for row in galley.rows.iter() {
                let top = galley_top + row.rect.top();
                let bot = galley_top + row.rect.bottom();

                if line_no == doc.caret_line {
                    // 折行时当前行跨多段：第一段定上边界，后续段不断压低边界
                    band = Some(match band {
                        Some((s, _)) => (s, bot),
                        None => (top, bot),
                    });
                }

                if prev_ended {
                    if let Some(target) = reveal {
                        if reveal_y.is_none() && line_no == target + 1 {
                            reveal_y = Some(top);
                        }
                    }
                    // 只收集视口内的行号，10 万行的文件也不会卡在画字上
                    if show_numbers && bot >= clip.top() && top <= clip.bottom() {
                        numbers.push((top, line_no));
                    }
                }

                if row.ends_with_newline {
                    line_no += 1;
                }
                prev_ended = row.ends_with_newline;
            }

            // ---- 滚动到指定行 ----
            if let Some(y) = reveal_y {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(gutter_rect.left(), y),
                    egui::vec2(ui.clip_rect().width().max(400.0), row_h),
                );
                ui.scroll_to_rect(rect, Some(egui::Align::Center));
            }

            // ---- 行号槽 ----
            if show_numbers && gutter_w > 0.0 {
                let painter = ui.painter();

                // 折行时内容比占位高度长，槽底要跟着 galley 走，否则下半截露底色
                let bottom = gutter_rect.bottom().max(galley_top + galley.size().y);
                let full = egui::Rect::from_min_max(
                    gutter_rect.min,
                    egui::pos2(gutter_rect.right(), bottom),
                );
                painter.rect_filled(full, 0.0, pal.gutter_bg);

                if let Some((top, bot)) = band {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(full.left(), top),
                            egui::pos2(full.right(), bot),
                        ),
                        0.0,
                        pal.active_line,
                    );
                }

                painter.line_segment(
                    [
                        egui::pos2(full.right() - 0.5, full.top()),
                        egui::pos2(full.right() - 0.5, full.bottom()),
                    ],
                    Stroke::new(1.0, pal.border),
                );

                let num_font = FontId::monospace(font_size * 0.9);
                for (top, n) in numbers {
                    let color = if n == doc.caret_line {
                        pal.gutter_active
                    } else {
                        pal.gutter_fg
                    };
                    painter.text(
                        egui::pos2(full.right() - 7.0, top),
                        Align2::RIGHT_TOP,
                        format!("{}", n),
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
