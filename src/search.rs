//! 查找 / 替换的状态与匹配计算。
//!
//! 所有下标都是「字符下标」（egui 的光标单位），不是字节下标。

use regex::{Regex, RegexBuilder};

#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub replace_mode: bool,
    pub pattern: String,
    pub replacement: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub wrap_around: bool,
    pub hits: usize,
    pub message: String,
}

impl FindState {
    pub fn build(&self) -> Result<Regex, String> {
        if self.pattern.is_empty() {
            return Err("查找内容为空".to_string());
        }
        let mut pat = if self.use_regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        if self.whole_word {
            pat = format!(r"\b(?:{pat})\b");
        }
        RegexBuilder::new(&pat)
            .case_insensitive(!self.match_case)
            .multi_line(true)
            .dot_matches_new_line(false)
            .build()
            .map_err(|e| format!("正则错误：{e}"))
    }

    /// 非正则模式下，替换串里的 `$` 必须转义，否则会被当成捕获组引用
    pub fn replacement_literal(&self) -> String {
        if self.use_regex {
            self.replacement.clone()
        } else {
            self.replacement.replace('$', "$$")
        }
    }
}

/// 一次性扫描出全部匹配的字符区间，O(n)。
pub fn all_matches(re: &Regex, text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut chars = 0usize;
    let mut counted_upto = 0usize;
    for m in re.find_iter(text) {
        if m.start() < counted_upto || m.start() > text.len() {
            continue;
        }
        chars += text[counted_upto..m.start()].chars().count();
        let start = chars;
        let len = text[m.start()..m.end()].chars().count();
        if len == 0 {
            // 空匹配（如 "^"）跳过，避免死循环式的「替换全部」
            counted_upto = m.end();
            continue;
        }
        out.push((start, start + len));
        chars += len;
        counted_upto = m.end();
    }
    out
}
