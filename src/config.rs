//! 界面配置的持久化：将界面语言写入用户配置目录。
//!
//! 配置文件为 `config.toml`，位于各平台的用户配置目录下的 `brainfuck` 子目录：
//! - Windows：`%APPDATA%\brainfuck\config.toml`
//! - macOS：`~/Library/Application Support/brainfuck/config.toml`
//! - Linux/其他 Unix：`$XDG_CONFIG_HOME/brainfuck/config.toml` 或 `~/.config/brainfuck/config.toml`

use crate::lang::Lang;
use std::path::PathBuf;

/// 返回配置文件路径。
pub fn config_path() -> Option<PathBuf> {
    config_root().map(|root| root.join("brainfuck").join("config.toml"))
}

/// 各平台的用户配置根目录。
fn config_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    }
}

/// 读取配置文件中保存的语言；无配置文件或无法识别时返回 `None`。
pub fn load_language() -> Option<Lang> {
    let text = std::fs::read_to_string(config_path()?).ok()?;
    parse_language(&text)
}

/// 保存界面语言到配置文件，必要时创建目录。
pub fn save_language(lang: Lang) -> Result<(), String> {
    let path = config_path().ok_or_else(|| crate::lang::t("error.no_config_dir"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| crate::lang::t("error.config_save").replace("{err}", &e.to_string()))?;
    }
    let content = format!(
        "# brainfuck 界面配置 / interface configuration\nlanguage = \"{}\"\n",
        lang.code()
    );
    std::fs::write(&path, content)
        .map_err(|e| crate::lang::t("error.config_save").replace("{err}", &e.to_string()))
}

/// 从 `language = "..."` 形式的极简 TOML 中解析语言。
fn parse_language(text: &str) -> Option<Lang> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "language" {
            return Lang::parse(value.trim().trim_matches('"'));
        }
    }
    None
}