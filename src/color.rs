//! 终端着色工具，配色风格参考 cargo。
//!
//! 仅在输出到终端且未设置 `NO_COLOR` 环境变量时启用颜色。

use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

/// 初始化颜色支持。应在程序启动时调用一次。
pub fn init() {
    let enabled = std::env::var_os("NO_COLOR").is_none()
        && (std::io::stdout().is_terminal() || std::io::stderr().is_terminal());
    ENABLED.store(enabled, Ordering::Relaxed);

    #[cfg(windows)]
    if enabled {
        enable_virtual_terminal();
    }
}

fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

fn paint(code: &str, text: &str) -> String {
    if enabled() {
        format!("\x1b[{}m{}\x1b[0m", code, text)
    } else {
        text.to_string()
    }
}

/// 加粗
pub fn bold(text: &str) -> String {
    paint("1", text)
}

/// 加粗绿色（用于小节标题、成功状态）
pub fn bold_green(text: &str) -> String {
    paint("1;32", text)
}

/// 加粗红色（用于错误）
pub fn bold_red(text: &str) -> String {
    paint("1;31", text)
}

/// 加粗黄色（用于警告）
pub fn bold_yellow(text: &str) -> String {
    paint("1;33", text)
}

/// 青色（用于占位符、文件名等）
pub fn cyan(text: &str) -> String {
    paint("36", text)
}

/// 在 Windows 上启用控制台的虚拟终端序列解析（ANSI 转义）。
#[cfg(windows)]
fn enable_virtual_terminal() {
    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5; // (DWORD)-11
    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4; // (DWORD)-12
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    unsafe extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> isize;
        fn GetConsoleMode(h_console_handle: isize, lp_mode: *mut u32) -> i32;
        fn SetConsoleMode(h_console_handle: isize, dw_mode: u32) -> i32;
    }

    unsafe {
        for handle in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let h = GetStdHandle(handle);
            if h == 0 || h == -1 {
                continue;
            }
            let mut mode: u32 = 0;
            if GetConsoleMode(h, &mut mode) != 0 {
                SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}