//! Mach-O 64 可执行文件写入器（macOS），支持 Intel 与 Apple 芯片。
//!
//! 生成非 PIE 的静态可执行文件（不使用动态链接器），并附带一份 ad-hoc 代码
//! 签名（CodeDirectory v0x20400 + SHA-256 分页哈希）。Apple 芯片强制要求所有
//! 可执行文件至少经过 ad-hoc 签名才能运行。

use super::{aarch64, write_error, x86_64, Arch, Layout, Runtime};
use crate::program::Op;
use std::path::Path;

const PAGE: u64 = 0x1000;
const TEXT_OFF: u64 = 0x1000; // 代码的文件偏移（同时也是 __TEXT 段内的入口偏移）
const TEXT_VMSIZE: u64 = 0x200000; // __TEXT 段虚拟大小（为代码预留空间）
const DATA_VMADDR: u64 = 0x100000000 + TEXT_VMSIZE; // 数据段虚拟地址
const DATA_SIZE: u64 = 0x8000;
const TAPE_SIZE: u64 = 0x7530; // 30000 字节

// 加载命令常量。
const LC_SEGMENT_64: u32 = 0x19;
const LC_MAIN: u32 = 0x8000_0028;
const LC_BUILD_VERSION: u32 = 0x32;
const LC_CODE_SIGNATURE: u32 = 0x1D;

const MH_MAGIC_64: u32 = 0xFEED_FACF;
const MH_EXECUTE: u32 = 2;

// 代码签名常量。
const CS_MAGIC_EMBEDDED_SIGNATURE: u32 = 0xFADE_0CC0;
const CS_MAGIC_CODEDIRECTORY: u32 = 0xFADE_0C02;
const CS_ADHOC: u32 = 0x2;
const CS_EXECSEG_MAIN_BINARY: u64 = 0x1;
const CD_VERSION: u32 = 0x0002_0400;
const CD_HEADER_SIZE: usize = 88;
const SIG_PAGE: usize = 4096;
const IDENT: &[u8] = b"brainfuck\0";

/// 编译为 Mach-O 可执行文件。
pub fn compile(ops: &[Op], output: &Path, arch: Arch) -> Result<usize, String> {
    let layout = layout();
    let code = match arch {
        Arch::X86_64 => x86_64::emit(ops, Runtime::Macos, &layout),
        Arch::Aarch64 => aarch64::emit(ops, Runtime::Macos, &layout),
    };
    let image = build(&code, arch);
    let code_len = code.len();
    std::fs::write(output, image).map_err(|e| write_error(output, &e))?;
    Ok(code_len)
}

/// 运行时使用的固定虚拟地址布局。
pub fn layout() -> Layout {
    Layout {
        tape: DATA_VMADDR,
        iocount: DATA_VMADDR + TAPE_SIZE,
        get_std_handle: 0,
        read_file: 0,
        write_file: 0,
        exit_process: 0,
    }
}

fn build(code: &[u8], arch: Arch) -> Vec<u8> {
    let text_filesize = TEXT_OFF + code.len() as u64;
    let data_off = align(text_filesize, PAGE);
    let sig_off = align(data_off + DATA_SIZE, PAGE);

    // 预计算签名长度，以便填写 __LINKEDIT 段大小。
    let n_slots = sig_off.div_ceil(SIG_PAGE as u64) as usize;
    let cd_len = CD_HEADER_SIZE + IDENT.len() + n_slots * 32;
    let sig_size = 20 + cd_len;
    let linkedit_vmsize = align(sig_size as u64, PAGE);
    let linkedit_vmaddr = DATA_VMADDR + DATA_SIZE;

    const NCMDS: u32 = 7;
    const SIZEOFCMDS: u32 = 512;

    let mut image = vec![0u8; sig_off as usize];

    // mach_header_64。
    put_u32(&mut image, 0x00, MH_MAGIC_64);
    put_u32(&mut image, 0x04, cputype(arch));
    put_u32(&mut image, 0x08, cpusubtype(arch));
    put_u32(&mut image, 0x0C, MH_EXECUTE);
    put_u32(&mut image, 0x10, NCMDS);
    put_u32(&mut image, 0x14, SIZEOFCMDS);
    put_u32(&mut image, 0x18, 0x1); // MH_NOUNDEFS
    put_u32(&mut image, 0x1C, 0);

    // LC_SEGMENT_64 __PAGEZERO。
    write_segment(
        &mut image, 32, "__PAGEZERO", 0, 0x100000000, 0, 0, 0, 0, 0, 0,
    );

    // LC_SEGMENT_64 __TEXT（含 __text 节）。
    let text_cmd = 104;
    write_segment(
        &mut image,
        text_cmd,
        "__TEXT",
        0x100000000,
        TEXT_VMSIZE,
        0,
        text_filesize,
        5,
        5,
        1,
        0,
    );
    write_section(
        &mut image,
        text_cmd + 72,
        "__text",
        "__TEXT",
        0x100000000 + TEXT_OFF,
        code.len() as u64,
        TEXT_OFF,
        4,
        0x8000_0400,
    );

    // LC_SEGMENT_64 __DATA（含 __data 节，承载纸带与 I/O 计数）。
    let data_cmd = 104 + 152;
    write_segment(
        &mut image,
        data_cmd,
        "__DATA",
        DATA_VMADDR,
        DATA_SIZE,
        data_off,
        DATA_SIZE,
        3,
        3,
        1,
        0,
    );
    write_section(
        &mut image,
        data_cmd + 72,
        "__data",
        "__DATA",
        DATA_VMADDR,
        DATA_SIZE,
        data_off,
        3,
        0,
    );

    // LC_SEGMENT_64 __LINKEDIT（承载代码签名）。
    let link_cmd = 104 + 152 + 152;
    write_segment(
        &mut image,
        link_cmd,
        "__LINKEDIT",
        linkedit_vmaddr,
        linkedit_vmsize,
        sig_off,
        sig_size as u64,
        1,
        1,
        0,
        0,
    );

    // LC_MAIN。
    let main_cmd = link_cmd + 72;
    put_u32(&mut image, main_cmd, LC_MAIN);
    put_u32(&mut image, main_cmd + 4, 24);
    put_u64(&mut image, main_cmd + 8, TEXT_OFF);
    put_u64(&mut image, main_cmd + 16, 0);

    // LC_BUILD_VERSION（macOS 11.0）。
    let build_cmd = main_cmd + 24;
    put_u32(&mut image, build_cmd, LC_BUILD_VERSION);
    put_u32(&mut image, build_cmd + 4, 24);
    put_u32(&mut image, build_cmd + 8, 1); // PLATFORM_MACOS
    put_u32(&mut image, build_cmd + 12, 0x000B_0000); // minos 11.0
    put_u32(&mut image, build_cmd + 16, 0x000B_0000); // sdk 11.0
    put_u32(&mut image, build_cmd + 20, 0);

    // LC_CODE_SIGNATURE。
    let sig_cmd = build_cmd + 24;
    put_u32(&mut image, sig_cmd, LC_CODE_SIGNATURE);
    put_u32(&mut image, sig_cmd + 4, 16);
    put_u32(&mut image, sig_cmd + 8, sig_off as u32);
    put_u32(&mut image, sig_cmd + 12, sig_size as u32);

    // 代码写入 __text。
    image[TEXT_OFF as usize..TEXT_OFF as usize + code.len()].copy_from_slice(code);

    // 计算分页哈希并追加签名。
    let signature = build_signature(&image, text_filesize);
    image.extend_from_slice(&signature);
    image
}

fn cputype(arch: Arch) -> u32 {
    match arch {
        Arch::X86_64 => 0x0100_0007,  // CPU_TYPE_X86_64
        Arch::Aarch64 => 0x0100_000C, // CPU_TYPE_ARM64
    }
}

fn cpusubtype(arch: Arch) -> u32 {
    match arch {
        Arch::X86_64 => 3, // CPU_SUBTYPE_X86_64_ALL
        Arch::Aarch64 => 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn write_segment(
    image: &mut [u8],
    off: usize,
    name: &str,
    vmaddr: u64,
    vmsize: u64,
    fileoff: u64,
    filesize: u64,
    maxprot: u32,
    initprot: u32,
    nsects: u32,
    flags: u32,
) {
    put_u32(image, off, LC_SEGMENT_64);
    put_u32(image, off + 4, 72 + nsects * 80);
    put_name(image, off + 8, name);
    put_u64(image, off + 24, vmaddr);
    put_u64(image, off + 32, vmsize);
    put_u64(image, off + 40, fileoff);
    put_u64(image, off + 48, filesize);
    put_u32(image, off + 56, maxprot);
    put_u32(image, off + 60, initprot);
    put_u32(image, off + 64, nsects);
    put_u32(image, off + 68, flags);
}

#[allow(clippy::too_many_arguments)]
fn write_section(
    image: &mut [u8],
    off: usize,
    sectname: &str,
    segname: &str,
    addr: u64,
    size: u64,
    offset: u64,
    align_exp: u32,
    flags: u32,
) {
    put_name(image, off, sectname);
    put_name(image, off + 16, segname);
    put_u64(image, off + 32, addr);
    put_u64(image, off + 40, size);
    put_u32(image, off + 48, offset as u32);
    put_u32(image, off + 52, align_exp);
    put_u32(image, off + 56, 0); // reloff
    put_u32(image, off + 60, 0); // nreloc
    put_u32(image, off + 64, flags);
    put_u32(image, off + 68, 0);
    put_u32(image, off + 72, 0);
    put_u32(image, off + 76, 0);
}

/// 构造 SuperBlob 形式的 ad-hoc 代码签名。
fn build_signature(prefix: &[u8], text_filesize: u64) -> Vec<u8> {
    let code_limit = prefix.len();
    let n_slots = code_limit.div_ceil(SIG_PAGE);
    let hash_offset = CD_HEADER_SIZE + IDENT.len();
    let cd_len = hash_offset + n_slots * 32;

    let mut cd = Vec::with_capacity(cd_len);
    be32(&mut cd, CS_MAGIC_CODEDIRECTORY);
    be32(&mut cd, cd_len as u32);
    be32(&mut cd, CD_VERSION);
    be32(&mut cd, CS_ADHOC);
    be32(&mut cd, hash_offset as u32);
    be32(&mut cd, CD_HEADER_SIZE as u32); // identOffset
    be32(&mut cd, 0); // nSpecialSlots
    be32(&mut cd, n_slots as u32);
    be32(&mut cd, code_limit as u32);
    cd.push(32); // hashSize
    cd.push(2); // hashType = SHA-256
    cd.push(0); // platform
    cd.push(12); // pageSize = log2(4096)
    be32(&mut cd, 0); // spare2
    be32(&mut cd, 0); // scatterOffset
    be32(&mut cd, 0); // teamOffset
    be32(&mut cd, 0); // spare3
    be64(&mut cd, 0); // codeLimit64
    be64(&mut cd, 0); // execSegBase = __TEXT fileoff
    be64(&mut cd, text_filesize); // execSegLimit = __TEXT filesize
    be64(&mut cd, CS_EXECSEG_MAIN_BINARY);
    cd.extend_from_slice(IDENT);
    for chunk in prefix.chunks(SIG_PAGE) {
        cd.extend_from_slice(&sha256(chunk));
    }

    let sb_len = 20 + cd.len();
    let mut sb = Vec::with_capacity(sb_len);
    be32(&mut sb, CS_MAGIC_EMBEDDED_SIGNATURE);
    be32(&mut sb, sb_len as u32);
    be32(&mut sb, 1); // count
    be32(&mut sb, 0); // index[0].type = CSSLOT_CODEDIRECTORY
    be32(&mut sb, 20); // index[0].offset
    sb.extend_from_slice(&cd);
    sb
}

fn put_name(buf: &mut [u8], off: usize, name: &str) {
    let bytes = name.as_bytes();
    let len = bytes.len().min(16);
    buf[off..off + len].copy_from_slice(&bytes[..len]);
}

fn be32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn be64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_be_bytes());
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

/// SHA-256（纯 Rust 实现，仅用于代码签名）。
fn sha256(data: &[u8]) -> [u8; 32] {
    #[rustfmt::skip]
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, &word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}