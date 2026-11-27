//! 编辑区渲染：行号槽 + 语法高亮文本框 + 当前行指示 + 列选（矩形块）。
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
//! 列选（Alt+拖拽）：
//!   TextEdit 自己只会做「线性」选择，做不了矩形块，所以列选由本模块接管：
//!     · 拖拽期间把 TextEdit 的选区/光标颜色临时设为透明（它内部的选区照样在动，
//!       只是不画出来），这样不会和自绘的矩形叠在一起；
//!     · 矩形用画笔画在文本之上（半透明），几何来自 galley 的 row rect；
//!     · 键盘在进入 TextEdit 之前被摘掉，改走 `block::BlockSel` 的逐行编辑。

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke};

use crate::block::BlockSel;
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
    /// 列选矩形（半透明，盖在文字之上）
    pub block_sel: Color32,
    /// 零宽列选的插入点竖条
    pub block_caret: Color32,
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
                block_sel: Color32::from_rgba_unmultiplied(0x46, 0x74, 0xB4, 110),
                block_caret: Color32::from_rgb(0x7A, 0xB0, 0xEA),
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
                block_sel: Color32::from_rgba_unmultiplied(0x6E, 0x9E, 0xD8, 110),
                block_caret: Color32::from_rgb(0x2F, 0x6F, 0xB8),
            }
        }
    }
}

/// 列选状态，跨帧保存（放在 App 里）
#[derive(Default)]
pub struct BlockState {
    pub sel: Option<BlockSel>,
    /// 正在拖拽（鼠标按住中）
    pub dragging: bool,
    /// 选区属于哪个文档，切标签时据此丢弃
    pub doc: Option<u64>,
}

impl BlockState {
    pub fn clear(&mut self) {
        self.sel = None;
        self.dragging = false;
        self.doc = None;
    }
}

#[derive(Default)]
pub struct EditorOut {
    pub changed: bool,
    /// Ctrl + 滚轮累加值，交给上层换算成字号
    pub zoom_delta: f32,
}

/// 一个渲染行（折行后的一段）的几何信息
#[derive(Clone, Copy)]
struct RowGeo {
    top: f32,
    bot: f32,
    /// 0 基逻辑行号
    line: usize,
    /// 该段在逻辑行内的起始列（折行的续段不是 0）
    base: usize,
}

/// 屏幕坐标 → (逻辑行, 列)，都 0 基。落在所有行之外时取最近的一行。
fn pos_to_line_col(rows: &[RowGeo], p: Pos2, text_left: f32, char_w: f32) -> Option<(usize, usize)> {
    if rows.is_empty() {
        return None;
    }
    let hit = rows
        .iter()
        .find(|r| p.y >= r.top && p.y < r.bot)
        .or_else(|| rows.iter().rev().find(|r| p.y >= r.bot))
        .unwrap_or(&rows[0]);
    let local = ((p.x - text_left) / char_w).round().max(0.0) as usize;
    Some((hit.line, hit.base + local))
}

/// 这个事件是不是列选要自己处理的（处理掉就不给 TextEdit 了）
fn block_takes(ev: &egui::Event) -> bool {
    match ev {
        egui::Event::Copy | egui::Event::Cut => true,
        egui::Event::Paste(_) | egui::Event::Text(_) => true,
        egui::Event::Key {
            key,
            pressed: true,
            ..
        } => matches!(*key, egui::Key::Backspace | egui::Key::Delete),
        _ => false,
    }
}

/// 列选期间的键盘接管。返回 (是否改了文本, 要写回 TextEdit 的光标区间)。
///
/// 顺序上必须在 `TextEdit::show` 之前调用：TextEdit 用 `filtered_events`
/// 读同一份 `i.events`，这里先 `retain` 掉被接管的事件，它就看不见了。
fn handle_block_keys(
    ctx: &egui::Context,
    doc: &mut Document,
    state: &mut BlockState,
) -> (bool, Option<(usize, usize)>) {
    if state.sel.is_none() {
        return (false, None);
    }

    let events = ctx.input(|i| i.events.clone());
    let mut typed = String::new();
    let mut back = 0usize;
    let mut del = false;
    let mut copy = false;
    let mut cut = false;
    let mut paste: Option<String> = None;
    let mut cancel = false;

    for ev in &events {
        match ev {
            egui::Event::Copy => copy = true,
            egui::Event::Cut => cut = true,
            egui::Event::Paste(s) => paste = Some(s.clone()),
            egui::Event::Text(t) => typed.push_str(t),
            egui::Event::Key {
                key,
                pressed: true,
                ..
            } => match key {
                egui::Key::Backspace => back += 1,
                egui::Key::Delete => del = true,
                // 方向键、Esc、Enter、Tab 等：退出列选，事件照常给 TextEdit
                _ => cancel = true,
            },
            _ => {}
        }
    }

    if !copy && !cut && paste.is_none() && typed.is_empty() && back == 0 && !del {
        if cancel {
            state.clear();
            ctx.request_repaint();
        }
        return (false, None);
    }

    ctx.input_mut(|i| i.events.retain(|e| !block_takes(e)));

    let mut changed = false;
    if let Some(sel) = state.sel.as_mut() {
        if copy || cut {
            let payload = sel.extract(&doc.text);
            if !payload.is_empty() {
                ctx.copy_text(payload);
            }
        }
        if cut {
            changed |= sel.delete_block(doc);
        }
        if let Some(s) = paste {
            changed |= sel.paste(doc, &s);
        }
        if !typed.is_empty() {
            changed |= sel.type_text(doc, &typed);
        }
        for _ in 0..back {
            changed |= sel.backspace(doc);
        }
        if del {
            changed |= sel.delete_forward(doc);
        }
    }

    if changed {
        ctx.request_repaint();
    }
    (changed, Some((doc.caret, doc.caret)))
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
    block: &mut BlockState,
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

    let doc_id = doc.id;
    let editor_id = egui::Id::new(("notepad-rs-editor", doc_id));

    // 换了文档就把列选丢掉，行号是相对的，留着会改错文件
    if block.sel.is_some() && block.doc != Some(doc_id) {
        block.clear();
    }
    // 外部要求重新选（全选、查找跳转）时，列选让位
    if pending_select.is_some() && block.sel.is_some() {
        block.clear();
    }

    // ---- 列选键盘接管（必须在 TextEdit 之前）----
    let mut want_cursor: Option<(usize, usize)> = None;
    let mut changed_by_block = false;
    if block.sel.is_some() && ui.ctx().memory(|m| m.has_focus(editor_id)) {
        let (c, cur) = handle_block_keys(ui.ctx(), doc, block);
        changed_by_block = c;
        want_cursor = cur;
    }

    // 折行时内容高度事先不可知，行号槽先按一行高占位，稍后按 galley 实际高度补画。
    let gutter_h = if wrap { row_h } else { content_h };

    let syntax = doc.syntax.clone();
    let revision = doc.revision;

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
    let block_visible = block.sel.is_some();

    scroll.auto_shrink([false, false]).show(ui, |ui| {
        let mut zoom_delta = 0.0f32;

        let inner = ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;

            let (gutter_rect, _) =
                ui.allocate_exact_size(egui::vec2(gutter_w, gutter_h), egui::Sense::hover());

            // 行号槽占完之后剩下的宽度，就是文本可以用的宽度。
            // 实测（1920x1080 @100%）：clip 右边界 1240，折行边界 1224，
            // 文字确实收在边距内，不会顶到窗口边缘。
            let wrap_w = if wrap {
                (ui.available_width() - 8.0).max(120.0)
            } else {
                f32::INFINITY
            };

            let mut layouter = |ui: &egui::Ui, text: &str, wrap_width: f32| {
                let mut job = hl.layout_job(text, &syntax, dark, revision, font_size);
                // 注意：不可折行时 TextEdit 传进来的 wrap_width 是「可用宽度」，
                // 直接用它就会强制折行，所以必须显式覆盖成无限。
                job.wrap.max_width = if wrap { wrap_width.max(1.0) } else { f32::INFINITY };
                ui.fonts(|f| f.layout_job(job))
            };

            let text_out = ui
                .scope(|ui| {
                    // 列选期间把 TextEdit 自己的选区与光标涂成透明：它内部仍在
                    // 跟随拖拽更新选区，但不会画出来，避免和自绘的矩形叠在一起。
                    if block_visible {
                        let v = ui.visuals_mut();
                        v.selection.bg_fill = Color32::TRANSPARENT;
                        v.text_cursor.stroke = Stroke::NONE;
                    }
                    egui::TextEdit::multiline(&mut doc.text)
                        .id(editor_id)
                        .font(font.clone())
                        .code_editor()
                        .desired_width(wrap_w)
                        .frame(false)
                        .layouter(&mut layouter)
                        .show(ui)
                })
                .inner;

            (gutter_rect, text_out)
        });

        let (gutter_rect, text_out) = inner.inner;

        // galley 是 Arc，clone 一下避免后面 move text_out.state 时的借用冲突
        let galley = text_out.galley.clone();
        let text_left = text_out.galley_pos.x;
        let text_top = text_out.galley_pos.y;
        let galley_bottom = text_top + galley.size().y;
        let changed = text_out.response.changed() || changed_by_block;
        if text_out.response.hovered() {
            let (ctrl, delta) = ui.input(|i| (i.modifiers.ctrl, i.smooth_scroll_delta.y));
            if ctrl {
                zoom_delta = delta;
            }
        }

        // ---- 光标 / 选区 ----
        // 列选期间 TextEdit 的光标是隐藏的，不要把它同步到文档上
        if want_cursor.is_none() && block.sel.is_none() {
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
        }

        // ---- 内容变化后的记账 ----
        if changed {
            doc.dirty = true;
            doc.revision = doc.revision.wrapping_add(1);
            doc.recount();
        }

        // ---- 逐渲染行扫描：逻辑行号 / 当前行范围 / 目标行 y / 列选几何 ----
        // 一遍走完：折行时一个逻辑行有多个 Row，靠 ends_with_newline 划分。
        let clip = ui.clip_rect();
        let mut numbers: Vec<(f32, usize)> = Vec::with_capacity(64);
        let mut rows: Vec<RowGeo> = Vec::with_capacity(64);
        let mut band: Option<(f32, f32)> = None;
        let mut reveal_y: Option<f32> = None;
        let mut line_no = 1usize;
        let mut prev_ended = true;
        let mut base_col = 0usize;

        for row in galley.rows.iter() {
            let top = text_top + row.rect.top();
            let bot = text_top + row.rect.bottom();

            if line_no == doc.caret_line {
                // 折行时当前行跨多段：第一段定上边界，后续段不断压低边界
                band = Some(match band {
                    Some((s, _)) => (s, bot),
                    None => (top, bot),
                });
            }

            if prev_ended {
                base_col = 0;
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

            // 折行续段从上一段末尾接着数，用于把屏幕 x 换算成逻辑列
            let row_chars = (row.rect.width() / char_w).round().max(0.0) as usize;
            if bot >= clip.top() - row_h && top <= clip.bottom() + row_h {
                rows.push(RowGeo {
                    top,
                    bot,
                    line: line_no - 1,
                    base: base_col,
                });
            }
            base_col += row_chars;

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

        // ---- 列选：鼠标 ----
        let hit = Rect::from_min_max(
            egui::pos2(text_left, text_top),
            egui::pos2(
                clip.right().max(text_left + char_w),
                clip.bottom().max(galley_bottom),
            ),
        );
        let (alt, down, pressed, pointer) = ui.input(|i| {
            (
                i.modifiers.alt,
                i.pointer.primary_down(),
                i.pointer.primary_pressed(),
                i.pointer.interact_pos(),
            )
        });

        if let Some(p) = pointer {
            if pressed && alt && hit.contains(p) {
                if let Some((line, col)) = pos_to_line_col(&rows, p, text_left, char_w) {
                    block.sel = Some(BlockSel::new(line, col));
                    block.dragging = true;
                    block.doc = Some(doc_id);
                    // 列选的键盘接管要求编辑器有焦点，这里主动要一次
                    ui.ctx().memory_mut(|m| m.request_focus(editor_id));
                    ui.ctx().request_repaint();
                }
            } else if block.dragging && down {
                if let Some((line, col)) = pos_to_line_col(&rows, p, text_left, char_w) {
                    if let Some(sel) = block.sel.as_mut() {
                        sel.set_caret(line, col);
                    }
                }
            } else if pressed && !alt && block.sel.is_some() {
                // 不带 Alt 的普通点击：退出列选，交还给 TextEdit
                block.clear();
            }
        }
        if block.dragging && !down {
            block.dragging = false;
        }

        // ---- 列选：矩形 / 插入点 ----
        if let Some(sel) = block.sel {
            let painter = ui.painter();
            let l0 = sel.l0();
            let l1 = sel.l1();
            if sel.is_empty() {
                // 零宽块 = 多行插入点，画一条竖条，否则用户看不到位置
                let x = text_left + sel.c0() as f32 * char_w;
                for g in &rows {
                    if g.line < l0 || g.line > l1 {
                        continue;
                    }
                    painter.rect_filled(
                        Rect::from_min_max(egui::pos2(x, g.top), egui::pos2(x + 2.0, g.bot)),
                        0.0,
                        pal.block_caret,
                    );
                }
            } else {
                for g in &rows {
                    if g.line < l0 || g.line > l1 {
                        continue;
                    }
                    let a = sel.c0().saturating_sub(g.base);
                    let b = sel.c1().saturating_sub(g.base);
                    if b == 0 {
                        continue;
                    }
                    let x0 = text_left + a as f32 * char_w;
                    let x1 = text_left + b as f32 * char_w;
                    painter.rect_filled(
                        Rect::from_min_max(egui::pos2(x0, g.top), egui::pos2(x1, g.bot)),
                        0.0,
                        pal.block_sel,
                    );
                }
            }
        }

        // ---- 行号槽 ----
        if show_numbers && gutter_w > 0.0 {
            let painter = ui.painter();

            // 折行时内容比占位高度长，槽底要跟着 galley 走，否则下半截露底色
            let bottom = gutter_rect.bottom().max(galley_bottom);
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

        // ---- 外部要求设置选区（查找 / 转到行 / 列编辑后的光标）----
        let apply = want_cursor.take().or_else(|| pending_select.take());
        if let Some((a, b)) = apply {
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

        EditorOut {
            changed,
            zoom_delta,
        }
    })
    .inner
}
