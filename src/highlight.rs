//! 语法高亮：syntect -> egui LayoutJob。
//!
//! 高亮是热路径：TextEdit 的 layouter 每帧至少调用一次。这里用 RefCell 缓存
//! 一个「最近一次的结果」，键为 (revision, 长度, 字号, 语言, 主题)。

use std::cell::RefCell;
use std::path::Path;

use eframe::egui::{self, Color32, FontId, TextFormat};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

#[derive(PartialEq, Eq, Clone, Copy)]
struct CacheKey {
    revision: u64,
    len: usize,
    size_bits: u32,
    lang: usize,
    dark: bool,
}

struct Cached {
    key: CacheKey,
    job: egui::text::LayoutJob,
}

pub struct Highlighter {
    syntaxes: SyntaxSet,
    themes: ThemeSet,
    names: Vec<String>,
    cache: RefCell<Option<Cached>>,
}

fn hash_str(s: &str) -> usize {
    let mut h = 1469598103934665603u64;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h as usize
}

impl Highlighter {
    pub fn new() -> Self {
        let syntaxes = SyntaxSet::load_defaults_newlines();
        let themes = ThemeSet::load_defaults();
        let mut names: Vec<String> = syntaxes.syntaxes().iter().map(|s| s.name.clone()).collect();
        names.sort();
        names.dedup();
        Self {
            syntaxes,
            themes,
            names,
            cache: RefCell::new(None),
        }
    }

    pub fn syntax_names(&self) -> &[String] {
        &self.names
    }

    /// 按扩展名猜语言；猜不到回落到 Plain Text
    pub fn detect(&self, path: &Path) -> String {
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if let Some(s) = self.syntaxes.find_syntax_by_extension(ext) {
                return s.name.clone();
            }
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            // 无扩展名的常见文件（Makefile / Dockerfile 等）
            if let Some(s) = self.syntaxes.find_syntax_by_extension(name) {
                return s.name.clone();
            }
        }
        "Plain Text".to_string()
    }

    fn theme(&self, dark: bool) -> &Theme {
        let key = if dark { "base16-ocean.dark" } else { "InspiredGitHub" };
        self.themes
            .themes
            .get(key)
            .or_else(|| self.themes.themes.values().next())
            .expect("syntect 默认主题集为空")
    }

    pub fn layout_job(
        &self,
        text: &str,
        lang: &str,
        dark: bool,
        revision: u64,
        size: f32,
    ) -> egui::text::LayoutJob {
        let key = CacheKey {
            revision,
            len: text.len(),
            size_bits: size.to_bits(),
            lang: hash_str(lang),
            dark,
        };
        if let Some(cached) = self.cache.borrow().as_ref() {
            if cached.key == key {
                return cached.job.clone();
            }
        }
        let job = self.build_job(text, lang, dark, size);
        *self.cache.borrow_mut() = Some(Cached {
            key,
            job: job.clone(),
        });
        job
    }

    fn build_job(&self, text: &str, lang: &str, dark: bool, size: f32) -> egui::text::LayoutJob {
        let font_id = FontId::monospace(size);
        let fallback = if dark {
            Color32::from_rgb(0xC6, 0xCC, 0xD6)
        } else {
            Color32::from_rgb(0x24, 0x28, 0x30)
        };

        let mut job = egui::text::LayoutJob::default();
        job.break_on_newline = true;
        job.wrap.max_width = f32::INFINITY;

        let syntax = self
            .syntaxes
            .find_syntax_by_name(lang)
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());
        let theme = self.theme(dark);
        let mut highlighter = HighlightLines::new(syntax, theme);

        for line in LinesWithEndings::from(text) {
            match highlighter.highlight_line(line, &self.syntaxes) {
                Ok(ranges) => {
                    for (style, piece) in ranges {
                        if piece.is_empty() {
                            continue;
                        }
                        let c = style.foreground;
                        job.append(
                            piece,
                            0.0,
                            TextFormat {
                                font_id: font_id.clone(),
                                color: Color32::from_rgb(c.r, c.g, c.b),
                                ..Default::default()
                            },
                        );
                    }
                }
                Err(_) => {
                    job.append(
                        line,
                        0.0,
                        TextFormat {
                            font_id: font_id.clone(),
                            color: fallback,
                            ..Default::default()
                        },
                    );
                }
            }
        }

        if job.sections.is_empty() {
            job.append(
                "",
                0.0,
                TextFormat {
                    font_id,
                    color: fallback,
                    ..Default::default()
                },
            );
        }
        job
    }
}
