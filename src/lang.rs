//! 内置多语言支持（简体中文 / 英文）。
//!
//! 语言文件在编译期通过 `include_str!` 嵌入可执行文件，运行时无需外部文件。
//! 文件为 `key = "value"` 形式的 TOML 子集。

use std::collections::HashMap;
use std::sync::OnceLock;

/// 支持的界面语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    ZhCn,
    EnUs,
}

impl Lang {
    /// 解析语言代码，兼容 `zh-cn`、`zh_hans`、`en` 等写法。
    pub fn parse(code: &str) -> Option<Lang> {
        match code.to_ascii_lowercase().replace('-', "_").as_str() {
            "zh_cn" | "zh" | "zh_hans" => Some(Lang::ZhCn),
            "en_us" | "en" => Some(Lang::EnUs),
            _ => None,
        }
    }

    /// 规范化语言代码，用于写入配置文件。
    pub fn code(self) -> &'static str {
        match self {
            Lang::ZhCn => "zh_cn",
            Lang::EnUs => "en_us",
        }
    }
}

static STATE: OnceLock<(Lang, HashMap<String, String>)> = OnceLock::new();

/// 初始化（仅首次生效）。
pub fn init(lang: Lang) {
    let text = match lang {
        Lang::ZhCn => include_str!("../lang/zh_cn.toml"),
        Lang::EnUs => include_str!("../lang/en_us.toml"),
    };
    let _ = STATE.set((lang, parse(text)));
}

/// 取翻译文本；缺失时回退为键名本身。
pub fn t(key: &str) -> String {
    STATE
        .get()
        .and_then(|(_, map)| map.get(key))
        .cloned()
        .unwrap_or_else(|| key.to_string())
}

/// 解析极简的 `key = "value"` 语言文件（合法的 TOML 子集）。
fn parse(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value);
        map.insert(key.trim().to_string(), unescape(value));
    }
    map
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}