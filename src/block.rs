//! 列编辑（矩形块选择）的文本操作。
//!
//! 这里只做「按行列算出字符位置 → 改文本」的纯逻辑，不碰 UI。
//!
//! 坐标系：`line` 和 `col` 都是 0 基；行范围是闭区间 `[l0, l1]`，
//! 列范围是半开区间 `[c0, c1)`——列按**字符**计，不是显示列，
//! 所以一个汉字占一列。制表符也按一个字符算，块边界在含制表符的行上
//! 会和屏幕上的矩形有些许偏差（epaint 排版时把 \t 展开了）。
//!
//! 交互模型：选区在编辑后**不收掉**，而是塌缩成同一列的零宽选区，
//! 于是连续敲键等于「在每一行的这一列同时输入」，退格 / Delete 也逐行生效。
//! 退出列选只有三种方式：Esc、方向键、以及不带 Alt 的点击。

use crate::document::Document;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockSel {
    /// 拖拽起点
    pub anchor_line: usize,
    pub anchor_col: usize,
    /// 拖拽终点
    pub caret_line: usize,
    pub caret_col: usize,
}

impl BlockSel {
    pub fn new(line: usize, col: usize) -> Self {
        Self {
            anchor_line: line,
            anchor_col: col,
            caret_line: line,
            caret_col: col,
        }
    }

    pub fn set_caret(&mut self, line: usize, col: usize) {
        self.caret_line = line;
        self.caret_col = col;
    }

    pub fn l0(&self) -> usize {
        self.anchor_line.min(self.caret_line)
    }
    pub fn l1(&self) -> usize {
        self.anchor_line.max(self.caret_line)
    }
    pub fn c0(&self) -> usize {
        self.anchor_col.min(self.caret_col)
    }
    pub fn c1(&self) -> usize {
        self.anchor_col.max(self.caret_col)
    }

    /// 宽度为 0：没有选中字符，只是一个「多行插入点」
    pub fn is_empty(&self) -> bool {
        self.c0() == self.c1()
    }

    pub fn line_count(&self) -> usize {
        self.l1() - self.l0() + 1
    }

    pub fn col_count(&self) -> usize {
        self.c1() - self.c0()
    }

    fn collapse_to(&mut self, col: usize) {
        self.anchor_col = col;
        self.caret_col = col;
    }
}

/// 每行起始字节下标
fn line_starts(text: &str) -> Vec<usize> {
    let mut v = Vec::with_capacity(text.len() / 40 + 2);
    v.push(0);
    for (b, c) in text.char_indices() {
        if c == '\n' {
            v.push(b + 1);
        }
    }
    v
}

/// 第 line 行（0 基）内容的字节区间，不含行尾的 \n 与 \r
fn line_bounds(text: &str, starts: &[usize], line: usize) -> (usize, usize) {
    if starts.is_empty() {
        return (0, 0);
    }
    let li = line.min(starts.len() - 1);
    let start = starts[li];
    let mut end = if li + 1 < starts.len() {
        starts[li + 1] - 1
    } else {
        text.len()
    };
    if end > start && text.as_bytes()[end - 1] == b'\r' {
        end -= 1;
    }
    (start, end.max(start))
}

/// 列 → 字节下标。列超出该行长度时落到行尾。
fn col_byte(text: &str, starts: &[usize], line: usize, col: usize) -> usize {
    let (s, e) = line_bounds(text, starts, line);
    let slice = &text[s..e];
    s + slice
        .char_indices()
        .nth(col)
        .map(|(i, _)| i)
        .unwrap_or(slice.len())
}

fn byte_to_char(text: &str, byte: usize) -> usize {
    let b = byte.min(text.len());
    text[..b].chars().count()
}

/// 改完之后重新数一遍行首（改前面的行会让后面的字节下标失效）
fn caret_byte_at(text: &str, line: usize, col: usize) -> usize {
    let starts = line_starts(text);
    col_byte(text, &starts, line, col)
}

impl BlockSel {
    /// 把行范围收进文档实际行数内
    fn clamp_lines(&self, doc: &Document) -> (usize, usize) {
        let last = doc.text.matches('\n').count();
        (self.l0().min(last), self.l1().min(last))
    }
}

impl BlockSel {
    /// 复制成剪贴板文本：每行取 `[c0, c1)`，短行右补空格对齐，
    /// 行间用 CRLF（Windows 剪贴板的习惯）。
    pub fn extract(&self, text: &str) -> String {
        let starts = line_starts(text);
        let last = starts.len().saturating_sub(1);
        let l0 = self.l0().min(last);
        let l1 = self.l1().min(last);
        let width = self.col_count();
        let mut out = String::new();
        for line in l0..=l1 {
            let a = col_byte(text, &starts, line, self.c0());
            let b = col_byte(text, &starts, line, self.c1());
            let piece = &text[a..b];
            out.push_str(piece);
            let got = piece.chars().count();
            for _ in got..width {
                out.push(' ');
            }
            if line < l1 {
                out.push_str("\r\n");
            }
        }
        out
    }

    /// 打字：块内每行同一段换成 `s`，然后把选区收成插入点右侧。
    pub fn type_text(&mut self, doc: &mut Document, s: &str) -> bool {
        let cursor = self.c0() + s.chars().count();
        let changed = self.rewrite(doc, self.c0(), self.c1(), Some(s), cursor);
        self.collapse_to(cursor);
        changed
    }

    /// 删除块；块是零宽时删掉左边一个字符（多行同时退格）
    pub fn backspace(&mut self, doc: &mut Document) -> bool {
        if self.is_empty() {
            if self.c0() == 0 {
                return false;
            }
            let (c0, c1) = (self.c0() - 1, self.c0());
            let changed = self.rewrite(doc, c0, c1, None, c0);
            self.collapse_to(c0);
            changed
        } else {
            self.delete_block(doc)
        }
    }

    /// 删除块；块是零宽时删掉右边一个字符
    pub fn delete_forward(&mut self, doc: &mut Document) -> bool {
        if self.is_empty() {
            let c0 = self.c0();
            self.rewrite(doc, c0, c0 + 1, None, c0)
        } else {
            self.delete_block(doc)
        }
    }

    /// 删掉块内容，选区塌缩到块左边界
    pub fn delete_block(&mut self, doc: &mut Document) -> bool {
        let c0 = self.c0();
        let changed = self.rewrite(doc, self.c0(), self.c1(), None, c0);
        self.collapse_to(c0);
        changed
    }

    /// 粘贴：剪贴板多行时逐行贴进块内各行；单行则贴到每行同一位置。
    pub fn paste(&mut self, doc: &mut Document, clip: &str) -> bool {
        let normalized = clip.replace("\r\n", "\n").replace('\r', "\n");
        let mut parts: Vec<&str> = normalized.split('\n').collect();
        if parts.len() > 1 && parts.last() == Some(&"") {
            parts.pop();
        }

        if parts.len() <= 1 {
            let s = parts.first().copied().unwrap_or("").to_string();
            return self.type_text(doc, &s);
        }

        let (l0, l1) = self.clamp_lines(doc);
        let starts = line_starts(&doc.text);
        let mut text = std::mem::take(&mut doc.text);
        let mut changed = false;
        // 从下往上改：下面的编辑不会让上面的字节下标失效
        for line in (l0..=l1).rev() {
            let Some(part) = parts.get(line - l0).copied() else {
                continue;
            };
            let a = col_byte(&text, &starts, line, self.c0());
            let b = col_byte(&text, &starts, line, self.c1());
            text.replace_range(a..b, part);
            changed = true;
        }
        let caret_byte = caret_byte_at(&text, l0, self.c0());
        let changed = finish(doc, text, caret_byte, changed);
        let c0 = self.c0();
        self.collapse_to(c0);
        changed
    }

    /// 逐行把 `[c0, c1)` 换成 `repl`（None 即删除），光标落到 (l0, cursor_col)
    fn rewrite(
        &self,
        doc: &mut Document,
        c0: usize,
        c1: usize,
        repl: Option<&str>,
        cursor_col: usize,
    ) -> bool {
        let (l0, l1) = self.clamp_lines(doc);
        let starts = line_starts(&doc.text);
        let mut text = std::mem::take(&mut doc.text);
        let mut changed = false;
        // 从下往上改：下面的编辑不会让上面的字节下标失效
        for line in (l0..=l1).rev() {
            let a = col_byte(&text, &starts, line, c0);
            let b = col_byte(&text, &starts, line, c1);
            if a == b && repl.is_none() {
                continue;
            }
            text.replace_range(a..b, repl.unwrap_or(""));
            changed = true;
        }
        let caret_byte = caret_byte_at(&text, l0, cursor_col);
        finish(doc, text, caret_byte, changed)
    }
}

/// 把改好的文本装回文档，并把光标放到指定位置
fn finish(doc: &mut Document, text: String, caret_byte: usize, changed: bool) -> bool {
    doc.text = text;
    if changed {
        doc.dirty = true;
        doc.revision = doc.revision.wrapping_add(1);
    }
    doc.caret = byte_to_char(&doc.text, caret_byte);
    doc.sel_start = doc.caret;
    doc.sel_end = doc.caret;
    doc.recount();
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(al: usize, ac: usize, cl: usize, cc: usize) -> BlockSel {
        BlockSel {
            anchor_line: al,
            anchor_col: ac,
            caret_line: cl,
            caret_col: cc,
        }
    }

    fn doc(text: &str) -> Document {
        let mut d = Document::untitled(1, 1);
        d.text = text.to_string();
        d.recount();
        d
    }

    #[test]
    fn extract_pads_short_lines() {
        let s = sel(0, 1, 2, 4);
        assert_eq!(s.extract("abcdef\nab\nabcd"), "bcd\r\nb  \r\nbcd");
    }

    #[test]
    fn column_order_does_not_matter() {
        let a = sel(0, 1, 2, 4);
        let b = sel(2, 4, 0, 1);
        assert_eq!(a.extract("abcdef\nab\nabcd"), b.extract("abcdef\nab\nabcd"));
    }

    #[test]
    fn col_byte_counts_chars_not_bytes() {
        let text = "中文abc\nx";
        let starts = line_starts(text);
        assert_eq!(col_byte(text, &starts, 0, 0), 0);
        assert_eq!(col_byte(text, &starts, 0, 2), "中文".len());
        assert_eq!(col_byte(text, &starts, 1, 5), text.len());
    }

    #[test]
    fn delete_block_keeps_rest() {
        let mut d = doc("abcdef\nabcdef\nabcdef");
        let mut s = sel(0, 2, 2, 4);
        assert!(s.delete_block(&mut d));
        assert_eq!(d.text, "abef\nabef\nabef");
        assert_eq!(d.caret, 2);
        assert!(s.is_empty());
        assert_eq!(s.c0(), 2);
    }

    #[test]
    fn delete_beyond_line_end_is_noop() {
        let mut d = doc("ab\nabcd");
        let mut s = sel(0, 5, 1, 8);
        assert!(!s.delete_block(&mut d));
        assert_eq!(d.text, "ab\nabcd");
    }

    #[test]
    fn typing_keeps_block_alive_at_next_column() {
        let mut d = doc("a1\nb2\nc3");
        let mut s = sel(0, 1, 2, 2);
        assert!(s.type_text(&mut d, "o"));
        assert_eq!(d.text, "ao\nbo\nco");
        // 选区塌缩到第 2 列，继续打字仍然是逐行插入
        assert_eq!(s.c0(), 2);
        assert!(s.is_empty());
        assert!(s.type_text(&mut d, "k"));
        assert_eq!(d.text, "aok\nbok\ncok");
    }

    #[test]
    fn backspace_on_collapsed_block_deletes_one_column() {
        let mut d = doc("ax\nbx");
        let mut s = sel(0, 2, 1, 2);
        assert!(s.is_empty());
        assert!(s.backspace(&mut d));
        assert_eq!(d.text, "a\nb");
        assert_eq!(s.c0(), 1);
    }

    #[test]
    fn backspace_at_column_zero_does_nothing() {
        let mut d = doc("ax\nbx");
        let mut s = sel(0, 0, 1, 0);
        assert!(!s.backspace(&mut d));
        assert_eq!(d.text, "ax\nbx");
    }

    #[test]
    fn delete_forward_removes_one_column() {
        let mut d = doc("abc\nxyz");
        let mut s = sel(0, 1, 1, 1);
        assert!(s.delete_forward(&mut d));
        assert_eq!(d.text, "ac\nxz");
    }

    #[test]
    fn multi_line_paste_goes_line_by_line() {
        let mut d = doc("a\nb\nc");
        let mut s = sel(0, 1, 2, 1);
        assert!(s.paste(&mut d, "1\r\n2\r\n3\r\n"));
        assert_eq!(d.text, "a1\nb2\nc3");
    }

    #[test]
    fn single_line_paste_hits_every_line() {
        let mut d = doc("a\nb");
        let mut s = sel(0, 1, 1, 1);
        assert!(s.paste(&mut d, "XY"));
        assert_eq!(d.text, "aXY\nbXY");
    }

    #[test]
    fn trailing_cr_is_not_part_of_line() {
        let text = "abc\r\ndef";
        let starts = line_starts(text);
        let (s, e) = line_bounds(text, &starts, 0);
        assert_eq!(&text[s..e], "abc");
    }

    #[test]
    fn block_beyond_last_line_is_clamped() {
        let mut d = doc("a\nb");
        let mut s = sel(0, 1, 9, 1);
        assert!(s.type_text(&mut d, "!"));
        assert_eq!(d.text, "a!\nb!");
    }
}
