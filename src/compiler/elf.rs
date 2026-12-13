//! ELF64 可执行文件写入器（Linux），支持 x86-64 与 AArch64。
//!
//! 生成静态链接的 ET_EXEC：第一段 R+X（文件头 + 程序头 + 代码），
//! 第二段 R+W（纸带与 I/O 计数，不占用文件空间）。不使用任何动态链接器。

use super::{aarch64, write_error, x86_64, Arch, Layout, Runtime};
use crate::program::Op;
use std::path::Path;

const PAGE: u64 = 0x1000;
const TEXT_OFF: u64 = 0x1000; // 代码的文件偏移
const TEXT_VADDR: u64 = 0x401000; // 代码的虚拟地址
const DATA_VADDR: u64 = 0x600000; // 纸带的虚拟地址
const TAPE_SIZE: u64 = 0x7530; // 30000 字节
const DATA_MEMSZ: u64 = 0x8000;

const EHDR_SIZE: u64 = 0x40;
const PHDR_SIZE: u64 = 0x38;
const PHNUM: u16 = 2;

/// 编译为 ELF64 可执行文件。
pub fn compile(ops: &[Op], output: &Path, arch: Arch) -> Result<usize, String> {
    let layout = layout();
    let code = match arch {
        Arch::X86_64 => x86_64::emit(ops, Runtime::Linux, &layout),
        Arch::Aarch64 => aarch64::emit(ops, Runtime::Linux, &layout),
    };
    let image = build(&code, arch);
    let code_len = code.len();
    std::fs::write(output, image).map_err(|e| write_error(output, &e))?;
    Ok(code_len)
}

/// 运行时使用的固定虚拟地址布局。
pub fn layout() -> Layout {
    Layout {
        tape: DATA_VADDR,
        iocount: DATA_VADDR + TAPE_SIZE,
        get_std_handle: 0,
        read_file: 0,
        write_file: 0,
        exit_process: 0,
    }
}

fn build(code: &[u8], arch: Arch) -> Vec<u8> {
    let code_len = code.len() as u64;
    let text_filesz = TEXT_OFF + code_len;
    // 数据段文件偏移：与数据段虚拟地址同余（均为页对齐）。
    let data_off = align(text_filesz, PAGE);

    let mut image = vec![0u8; text_filesz as usize];

    // ELF 标识。
    image[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
    image[4] = 2; // ELFCLASS64
    image[5] = 1; // ELFDATA2LSB
    image[6] = 1; // EV_CURRENT
    image[7] = 0; // ELFOSABI_NONE

    put_u16(&mut image, 0x10, 2); // e_type = ET_EXEC
    put_u16(&mut image, 0x12, machine(arch)); // e_machine
    put_u32(&mut image, 0x14, 1); // e_version
    put_u64(&mut image, 0x18, TEXT_VADDR); // e_entry
    put_u64(&mut image, 0x20, EHDR_SIZE); // e_phoff
    put_u64(&mut image, 0x28, 0); // e_shoff
    put_u32(&mut image, 0x30, 0); // e_flags
    put_u16(&mut image, 0x34, EHDR_SIZE as u16);
    put_u16(&mut image, 0x36, PHDR_SIZE as u16);
    put_u16(&mut image, 0x38, PHNUM);
    put_u16(&mut image, 0x3A, 0); // e_shentsize
    put_u16(&mut image, 0x3C, 0); // e_shnum
    put_u16(&mut image, 0x3E, 0); // e_shstrndx

    // 程序头 1：R+X，覆盖文件头、程序头与代码。
    let ph1 = EHDR_SIZE as usize;
    put_u32(&mut image, ph1, 1); // PT_LOAD
    put_u32(&mut image, ph1 + 4, 5); // PF_R | PF_X
    put_u64(&mut image, ph1 + 8, 0); // p_offset
    put_u64(&mut image, ph1 + 16, TEXT_VADDR - TEXT_OFF); // p_vaddr = 0x400000
    put_u64(&mut image, ph1 + 24, TEXT_VADDR - TEXT_OFF); // p_paddr
    put_u64(&mut image, ph1 + 32, text_filesz); // p_filesz
    put_u64(&mut image, ph1 + 40, text_filesz); // p_memsz
    put_u64(&mut image, ph1 + 48, PAGE); // p_align

    // 程序头 2：R+W，纸带（bss）。
    let ph2 = ph1 + PHDR_SIZE as usize;
    put_u32(&mut image, ph2, 1); // PT_LOAD
    put_u32(&mut image, ph2 + 4, 6); // PF_R | PF_W
    put_u64(&mut image, ph2 + 8, data_off); // p_offset
    put_u64(&mut image, ph2 + 16, DATA_VADDR); // p_vaddr
    put_u64(&mut image, ph2 + 24, DATA_VADDR); // p_paddr
    put_u64(&mut image, ph2 + 32, 0); // p_filesz
    put_u64(&mut image, ph2 + 40, DATA_MEMSZ); // p_memsz
    put_u64(&mut image, ph2 + 48, PAGE); // p_align

    image[TEXT_OFF as usize..].copy_from_slice(code);
    image
}

fn machine(arch: Arch) -> u16 {
    match arch {
        Arch::X86_64 => 62,    // EM_X86_64
        Arch::Aarch64 => 183,  // EM_AARCH64
    }
}

fn put_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_u64(buf: &mut [u8], off: usize, v: u64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn align(v: u64, a: u64) -> u64 {
    (v + a - 1) & !(a - 1)
}