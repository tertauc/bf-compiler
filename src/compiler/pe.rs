//! 最小化 PE32+ 可执行文件写入器（Windows），支持 x86-64 与 ARM64。
//!
//! 内置一张固定的导入表（kernel32.dll 的 GetStdHandle / ReadFile / WriteFile /
//! ExitProcess），供编译后端生成的机器码直接调用，全程不依赖任何外部编译器或链接器。

use super::{aarch64, x86_64, write_error, Arch, Layout, Runtime};
use crate::program::Op;
use std::path::Path;

const IMAGE_BASE: u64 = 0x140000000;
const SECTION_ALIGN: u32 = 0x1000;
const FILE_ALIGN: u32 = 0x200;

const TEXT_RVA: u32 = 0x1000;
const IDATA_RVA: u32 = 0x100000;
const BSS_RVA: u32 = 0x200000;

// .idata 内容固定长度（含末尾对齐填充）。
const IDATA_SIZE: u32 = 0x12C;
const BSS_SIZE: u32 = 0x8000;
const SIZE_OF_IMAGE: u32 = 0x208000;
const SIZE_OF_HEADERS: u32 = 0x200;

// 段在内存中首尾相接（后一段的 RVA == 前一段 RVA + VirtualSize 对齐值）。
// 通过把各段 VirtualSize 撑满到下一条段边界来满足该约束，同时保持固定段 RVA。
const TEXT_VSIZE: u32 = IDATA_RVA - TEXT_RVA; // 0xFF000
const IDATA_VSIZE: u32 = BSS_RVA - IDATA_RVA; // 0x100000

// 纸带与 I/O 计数所在地址（.bss 段内）。
const TAPE_VA: u64 = IMAGE_BASE + BSS_RVA as u64; // 0x140200000
const IOCOUNT_VA: u64 = TAPE_VA + 0x7530;

// 导入函数的 IAT 槽位地址。
const IAT_GET_STD_HANDLE: u64 = IMAGE_BASE + IDATA_RVA as u64 + 0x78;
const IAT_READ_FILE: u64 = IMAGE_BASE + IDATA_RVA as u64 + 0x98;
const IAT_WRITE_FILE: u64 = IMAGE_BASE + IDATA_RVA as u64 + 0xB8;
const IAT_EXIT_PROCESS: u64 = IMAGE_BASE + IDATA_RVA as u64 + 0xD8;

/// 编译为 PE32+ 可执行文件。
pub fn compile(ops: &[Op], output: &Path, arch: Arch) -> Result<usize, String> {
    let layout = layout();
    let code = match arch {
        Arch::X86_64 => x86_64::emit(ops, Runtime::Windows, &layout),
        Arch::Aarch64 => aarch64::emit(ops, Runtime::Windows, &layout),
    };
    let image = build(&code, arch);
    let code_len = code.len();
    std::fs::write(output, image).map_err(|e| write_error(output, &e))?;
    Ok(code_len)
}

/// 运行时使用的固定虚拟地址布局。
pub fn layout() -> Layout {
    Layout {
        tape: TAPE_VA,
        iocount: IOCOUNT_VA,
        get_std_handle: IAT_GET_STD_HANDLE,
        read_file: IAT_READ_FILE,
        write_file: IAT_WRITE_FILE,
        exit_process: IAT_EXIT_PROCESS,
    }
}

fn build(code: &[u8], arch: Arch) -> Vec<u8> {
    let text_raw = align(code.len() as u32, FILE_ALIGN);
    let idata_raw = align(IDATA_SIZE, FILE_ALIGN);
    let idata_ptr = FILE_ALIGN + text_raw;

    let mut image = vec![0u8; SIZE_OF_HEADERS as usize];

    // DOS 头：MZ，e_lfanew = 0x40。
    image[0] = b'M';
    image[1] = b'Z';
    put_u32(&mut image, 0x3C, 0x40);

    // PE 签名 + IMAGE_FILE_HEADER。
    image[0x40..0x44].copy_from_slice(b"PE\0\0");
    put_u16(&mut image, 0x44, machine(arch)); // Machine
    put_u16(&mut image, 0x46, 3); // NumberOfSections
    put_u16(&mut image, 0x54, 0xF0); // SizeOfOptionalHeader
    put_u16(&mut image, 0x56, 0x0022); // Characteristics

    // IMAGE_OPTIONAL_HEADER64，起点 0x58。
    let opt: usize = 0x58;
    put_u16(&mut image, opt, 0x20B); // Magic = PE32+
    put_u32(&mut image, opt + 0x04, text_raw); // SizeOfCode
    put_u32(&mut image, opt + 0x08, idata_raw); // SizeOfInitializedData
    put_u32(&mut image, opt + 0x10, TEXT_RVA); // AddressOfEntryPoint
    put_u32(&mut image, opt + 0x14, TEXT_RVA); // BaseOfCode
    put_u64(&mut image, opt + 0x18, IMAGE_BASE);
    put_u32(&mut image, opt + 0x20, SECTION_ALIGN);
    put_u32(&mut image, opt + 0x24, FILE_ALIGN);
    put_u16(&mut image, opt + 0x28, 6); // MajorOperatingSystemVersion
    put_u16(&mut image, opt + 0x30, 6); // MajorSubsystemVersion
    put_u32(&mut image, opt + 0x38, SIZE_OF_IMAGE);
    put_u32(&mut image, opt + 0x3C, SIZE_OF_HEADERS);
    put_u16(&mut image, opt + 0x44, 3); // Subsystem = CUI
    put_u64(&mut image, opt + 0x48, 0x100000); // SizeOfStackReserve
    put_u64(&mut image, opt + 0x50, 0x1000); // SizeOfStackCommit
    put_u64(&mut image, opt + 0x58, 0x100000); // SizeOfHeapReserve
    put_u64(&mut image, opt + 0x60, 0x1000); // SizeOfHeapCommit
    put_u32(&mut image, opt + 0x6C, 16); // NumberOfRvaAndSizes
    // 数据目录[1] = 导入表。
    put_u32(&mut image, opt + 0x70 + 8, IDATA_RVA);
    put_u32(&mut image, opt + 0x70 + 12, IDATA_SIZE);

    // 三张段表（各 40 字节）。
    write_section(
        &mut image,
        0x148,
        b".text",
        TEXT_VSIZE,
        TEXT_RVA,
        text_raw,
        FILE_ALIGN,
        0x60000020,
    );
    write_section(
        &mut image,
        0x170,
        b".idata",
        IDATA_VSIZE,
        IDATA_RVA,
        idata_raw,
        idata_ptr,
        0x40000040,
    );
    write_section(
        &mut image,
        0x198,
        b".bss",
        BSS_SIZE,
        BSS_RVA,
        0,
        0,
        0xC0000080,
    );

    // .text 段数据。
    image.extend_from_slice(code);
    image.resize((FILE_ALIGN + text_raw) as usize, 0);

    // .idata 段数据。
    image.extend_from_slice(&build_idata());
    image.resize((idata_ptr + idata_raw) as usize, 0);

    image
}

fn machine(arch: Arch) -> u16 {
    match arch {
        Arch::X86_64 => 0x8664,  // IMAGE_FILE_MACHINE_AMD64
        Arch::Aarch64 => 0xAA64, // IMAGE_FILE_MACHINE_ARM64
    }
}

/// 构造固定的导入表内容。
fn build_idata() -> [u8; IDATA_SIZE as usize] {
    let mut d = [0u8; IDATA_SIZE as usize];
    let dllname_rva = IDATA_RVA + 0x11E;
    // (ILT 偏移, IAT 偏移, Hint/Name 偏移, 函数名)
    const FUNCS: [(u32, u32, u32, &[u8]); 4] = [
        (0x68, 0x78, 0xE8, b"GetStdHandle"),
        (0x88, 0x98, 0xF8, b"ReadFile"),
        (0xA8, 0xB8, 0x104, b"WriteFile"),
        (0xC8, 0xD8, 0x110, b"ExitProcess"),
    ];

    for (i, &(ilt, iat, hn, name)) in FUNCS.iter().enumerate() {
        let desc = i * 20;
        put_u32(&mut d, desc, IDATA_RVA + ilt); // OriginalFirstThunk
        put_u32(&mut d, desc + 12, dllname_rva); // Name
        put_u32(&mut d, desc + 16, IDATA_RVA + iat); // FirstThunk

        let name_rva = (IDATA_RVA + hn) as u64;
        put_u64(&mut d, ilt as usize, name_rva);
        put_u64(&mut d, iat as usize, name_rva);

        let h = hn as usize;
        d[h + 2..h + 2 + name.len()].copy_from_slice(name);
    }

    d[0x11E..0x11E + 12].copy_from_slice(b"kernel32.dll");
    d
}

#[allow(clippy::too_many_arguments)]
fn write_section(
    image: &mut [u8],
    off: usize,
    name: &[u8],
    vsize: u32,
    vaddr: u32,
    raw_size: u32,
    raw_ptr: u32,
    chars: u32,
) {
    let mut n = [0u8; 8];
    let len = name.len().min(8);
    n[..len].copy_from_slice(&name[..len]);
    image[off..off + 8].copy_from_slice(&n);
    put_u32(image, off + 8, vsize);
    put_u32(image, off + 12, vaddr);
    put_u32(image, off + 16, raw_size);
    put_u32(image, off + 20, raw_ptr);
    put_u32(image, off + 36, chars);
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

fn align(v: u32, a: u32) -> u32 {
    (v + a - 1) & !(a - 1)
}