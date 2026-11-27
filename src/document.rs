//! 文档模型：一个标签页对应一个 Document。
//!
//! 设计要点：
//! - 内部统一用 "\n" 存储换行，保存时再按 `eol` 还原（Notepad++ 的行为）。
//! - 编码用 encoding_rs 的 `&'static Encoding` 表示，加载时用 chardetng 猜。
//! - `revision` 每次内容变化自增，供语法高亮缓存做失效判断。

use std::path::{Path, PathBuf};

use encoding_rs::{
    Encoding, BIG5, GB18030, SHIFT_JIS, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Crlf,
    Lf,
    Cr,
}

impl Eol {
    pub fn label(self) -> &'static str {
        match self {
            Eol::Crlf => "CRLF",
            Eol::Lf => "LF",
            Eol::Cr => "CR",
        }
    }

    pub fn seq(self) -> &'static str {
        match self {
            Eol::Crlf => "\r\n",
            Eol::Lf => "\n",
            Eol::Cr => "\r",
        }
    }
}

pub struct Document {
    pub id: u64,
    pub path: Option<PathBuf>,
    /// 未保存时的显示名（"新建 1"）
    pub untitled: String,
    pub text: String,
    pub enc: &'static Encoding,
    pub bom: bool,
    pub eol: Eol,
    /// syntect 语法名，如 "Rust" / "Plain Text"
    pub syntax: String,
    pub dirty: bool,
    pub revision: u64,

    pub line_count: usize,
    pub char_count: usize,

    /// 光标所在字符下标
    pub caret: usize,
    pub sel_start: usize,
    pub sel_end: usize,
    pub caret_line: usize,
    pub caret_col: usize,
}

fn bom_bytes(enc: &'static Encoding) -> &'static [u8] {
    if enc == UTF_8 {
        &[0xEF, 0xBB, 0xBF]
    } else if enc == UTF_16LE {
        &[0xFF, 0xFE]
    } else if enc == UTF_16BE {
        &[0xFE, 0xFF]
    } else {
        &[]
    }
}

fn detect_encoding(bytes: &[u8]) -> (&'static Encoding, bool) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return (UTF_8, true);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return (UTF_16LE, true);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return (UTF_16BE, true);
    }
    let mut det = chardetng::EncodingDetector::new();
    det.feed(bytes, true);
    let guessed = det.guess(None, true);
    if guessed == UTF_8 {
        (UTF_8, false)
    } else if guessed == GB18030 {
        (GB18030, false)
    } else if guessed == BIG5 {
        (BIG5, false)
    } else if guessed == SHIFT_JIS {
        (SHIFT_JIS, false)
    } else if guessed == WINDOWS_1252 {
        (WINDOWS_1252, false)
    } else {
        (GB18030, false)
    }
}

/// 菜单里选中的编码名 -> encoding_rs 的静态编码
pub fn to_encoding(name: &str) -> &'static Encoding {
    match name {
        "GB18030" => GB18030,
        "Big5" => BIG5,
        "UTF-16LE" => UTF_16LE,
        "UTF-16BE" => UTF_16BE,
        _ => UTF_8,
    }
}

pub fn encoding_label(enc: &'static Encoding, bom: bool) -> String {
    let name = match enc.name() {
        "UTF-8" => "UTF-8",
        "GB18030" => "GB18030",
        "Big5" => "Big5",
        "UTF-16LE" => "UTF-16 LE",
        "UTF-16BE" => "UTF-16 BE",
        "Shift_JIS" => "Shift_JIS",
        "windows-1252" => "ANSI",
        other => other,
    };
    if bom && enc == UTF_8 {
        format!("{name} BOM")
    } else {
        name.to_string()
    }
}

fn detect_eol(s: &str) -> Eol {
    let crlf = s.matches("\r\n").count();
    let lf = s.matches('\n').count().saturating_sub(crlf);
    let cr = s.matches('\r').count().saturating_sub(crlf);
    if crlf >= lf && crlf >= cr {
        Eol::Crlf
    } else if lf >= cr {
        Eol::Lf
    } else {
        Eol::Cr
    }
}

pub fn char_to_byte(s: &str, ch: usize) -> usize {
    s.char_indices().nth(ch).map(|(b, _)| b).unwrap_or(s.len())
}

impl Document {
    pub fn untitled(id: u64, n: u32) -> Self {
        let mut doc = Self {
            id,
            path: None,
            untitled: format!("新建 {n}"),
            text: String::new(),
            enc: UTF_8,
            bom: false,
            eol: Eol::Crlf,
            syntax: "Plain Text".to_string(),
            dirty: false,
            revision: 1,
            line_count: 1,
            char_count: 0,
            caret: 0,
            sel_start: 0,
            sel_end: 0,
            caret_line: 1,
            caret_col: 1,
        };
        doc.recount();
        doc
    }

    pub fn from_path(id: u64, path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
        let (enc, bom) = detect_encoding(&bytes);
        let (decoded, _, _had_errors) = enc.decode(&bytes);
        let raw = decoded.into_owned();
        let eol = detect_eol(&raw);
        let text = if eol == Eol::Lf {
            raw
        } else {
            raw.replace("\r\n", "\n").replace('\r', "\n")
        };
        let untitled = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "未命名".to_string());

        let mut doc = Self {
            id,
            path: Some(path.to_path_buf()),
            untitled,
            text,
            enc,
            bom,
            eol,
            syntax: "Plain Text".to_string(),
            dirty: false,
            revision: 1,
            line_count: 1,
            char_count: 0,
            caret: 0,
            sel_start: 0,
            sel_end: 0,
            caret_line: 1,
            caret_col: 1,
        };
        doc.recount();
        Ok(doc)
    }

    pub fn file_name(&self) -> String {
        match &self.path {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| self.untitled.clone()),
            None => self.untitled.clone(),
        }
    }

    pub fn tab_title(&self) -> String {
        let mut s = self.file_name();
        if self.dirty {
            s.push_str(" ●");
        }
        s
    }

    pub fn dir(&self) -> Option<PathBuf> {
        self.path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf())
    }

    pub fn recount(&mut self) {
        self.line_count = self.text.matches('\n').count() + 1;
        self.char_count = self.text.chars().count();
        // 光标可能因编辑而越界
        if self.caret > self.char_count {
            self.caret = self.char_count;
        }
        self.refresh_caret_pos();
    }

    pub fn refresh_caret_pos(&mut self) {
        let mut line = 1usize;
        let mut col = 1usize;
        for (i, c) in self.text.chars().enumerate() {
            if i >= self.caret {
                break;
            }
            if c == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        self.caret_line = line;
        self.caret_col = col;
    }

    pub fn line_of_char(&self, index: usize) -> usize {
        let mut line = 1usize;
        for (i, c) in self.text.chars().enumerate() {
            if i >= index {
                break;
            }
            if c == '\n' {
                line += 1;
            }
        }
        line
    }

    pub fn char_of_line_start(&self, line_1based: usize) -> usize {
        let target = line_1based.max(1);
        let mut line = 1usize;
        for (i, c) in self.text.chars().enumerate() {
            if line >= target {
                return i;
            }
            if c == '\n' {
                line += 1;
            }
        }
        self.char_count
    }

    /// 按当前编码与换行符序列化
    pub fn serialize(&self) -> Vec<u8> {
        let body = if self.eol == Eol::Lf {
            self.text.clone()
        } else {
            self.text.replace('\n', self.eol.seq())
        };
        let (encoded, _, _) = self.enc.encode(&body);
        let bom = if self.bom { bom_bytes(self.enc) } else { &[][..] };
        let mut out = Vec::with_capacity(encoded.len() + bom.len());
        out.extend_from_slice(bom);
        out.extend_from_slice(&encoded);
        out
    }

    pub fn save_to(&mut self, path: PathBuf) -> Result<(), String> {
        let bytes = self.serialize();
        std::fs::write(&path, bytes).map_err(|e| format!("保存失败：{e}"))?;
        self.path = Some(path);
        self.dirty = false;
        Ok(())
    }

    /// 从磁盘重新载入
    pub fn reload(&mut self) -> Result<(), String> {
        let path = self.path.clone().ok_or_else(|| "文件尚未保存".to_string())?;
        let fresh = Document::from_path(self.id, &path)?;
        self.text = fresh.text;
        self.enc = fresh.enc;
        self.bom = fresh.bom;
        self.eol = fresh.eol;
        self.dirty = false;
        self.revision += 1;
        self.caret = 0;
        self.sel_start = 0;
        self.sel_end = 0;
        self.recount();
        Ok(())
    }

    pub fn insert_at_caret(&mut self, s: &str) -> usize {
        let byte = char_to_byte(&self.text, self.caret);
        self.text.insert_str(byte, s);
        let inserted = s.chars().count();
        self.caret += inserted;
        self.dirty = true;
        self.revision += 1;
        self.recount();
        self.caret
    }
}
