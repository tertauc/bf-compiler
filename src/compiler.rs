//! 编译后端：按目标平台（操作系统 × 架构）分派到对应的指令编码器与可执行文件写入器。
//!
//! 全部逻辑均以 Rust 源码自行实现，生成的原生可执行文件不依赖任何外部
//! 编译器或链接器。支持的目标平台见 [`Target::name`]。

pub mod aarch64;
pub mod elf;
pub mod macho;
pub mod pe;
pub mod x86_64;

use crate::lang;
use crate::program::Op;
use std::path::Path;

/// 目标操作系统。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
    Macos,
}

/// 目标指令集架构。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

/// 运行时约定：生成的机器码如何完成输入/输出与退出。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    Windows,
    Linux,
    Macos,
}

/// 编译目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub os: Os,
    pub arch: Arch,
}

/// 运行时所需的固定虚拟地址（由各格式写入器按自身内存布局填写）。
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub tape: u64,
    pub iocount: u64,
    /// Windows 导入表（IAT）中函数的槽位地址；其他平台不使用。
    pub get_std_handle: u64,
    pub read_file: u64,
    pub write_file: u64,
    pub exit_process: u64,
}

impl Target {
    /// 当前运行平台。
    pub fn host() -> Target {
        let os = if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        };
        let arch = if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else {
            Arch::X86_64
        };
        Target { os, arch }
    }

    /// 规范名称。
    pub fn name(&self) -> &'static str {
        match (self.os, self.arch) {
            (Os::Windows, Arch::X86_64) => "windows-x86_64",
            (Os::Windows, Arch::Aarch64) => "windows-arm64",
            (Os::Linux, Arch::X86_64) => "linux-x86_64",
            (Os::Linux, Arch::Aarch64) => "linux-arm64",
            (Os::Macos, Arch::X86_64) => "macos-x86_64",
            (Os::Macos, Arch::Aarch64) => "macos-arm64",
        }
    }

    /// 解析用户输入的目标名，兼容若干别名。
    pub fn parse(input: &str) -> Option<Target> {
        let n = input.trim().to_ascii_lowercase().replace('_', "-");
        let (os, arch) = match n.as_str() {
            "windows-x86-64" | "windows-x64" | "win-x86-64" | "win-x64" => {
                (Os::Windows, Arch::X86_64)
            }
            "windows-arm64" | "windows-aarch64" | "win-arm64" => (Os::Windows, Arch::Aarch64),
            "linux-x86-64" | "linux-x64" => (Os::Linux, Arch::X86_64),
            "linux-arm64" | "linux-aarch64" | "linux-arm" => (Os::Linux, Arch::Aarch64),
            "macos-x86-64" | "macos-x64" | "darwin-x86-64" | "darwin-x64" => {
                (Os::Macos, Arch::X86_64)
            }
            "macos-arm64" | "macos-aarch64" | "darwin-arm64" => (Os::Macos, Arch::Aarch64),
            _ => return None,
        };
        Some(Target { os, arch })
    }

    /// 该目标生成的默认可执行文件扩展名。
    pub fn exe_extension(&self) -> Option<&'static str> {
        match self.os {
            Os::Windows => Some("exe"),
            _ => None,
        }
    }
}

/// 将指令序列编译为 `target` 平台的原生可执行文件，返回生成的机器码字节数。
pub fn compile(ops: &[Op], output: &Path, target: Target) -> Result<usize, String> {
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            std::fs::create_dir_all(parent)
                .map_err(|e| lang::t("error.create_dir").replace("{err}", &e.to_string()))?;
        }
    }

    match target.os {
        Os::Windows => pe::compile(ops, output, target.arch),
        Os::Linux => elf::compile(ops, output, target.arch),
        Os::Macos => macho::compile(ops, output, target.arch),
    }
}

/// 目标平台运行时的内存布局（用于详细输出）。
pub fn layout(target: Target) -> Layout {
    match target.os {
        Os::Windows => pe::layout(),
        Os::Linux => elf::layout(),
        Os::Macos => macho::layout(),
    }
}

/// 统一的输出文件写入错误。
pub(crate) fn write_error(output: &Path, err: &std::io::Error) -> String {
    lang::t("error.write_file")
        .replace("{file}", &output.display().to_string())
        .replace("{err}", &err.to_string())
}