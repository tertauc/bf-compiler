//! AArch64（ARM64）机器码编码器。
//!
//! 约定：`x19` 保存纸带基址，`x20` 保存当前下标；Windows 运行时另用 `x21`/`x22`
//! 保存标准输出/标准输入句柄。所有指令均为固定 4 字节、小端序。

use super::{Layout, Runtime};
use crate::program::Op;

// 寄存器编号。
const X0: u32 = 0;
const X1: u32 = 1;
const X2: u32 = 2;
const X3: u32 = 3;
const X4: u32 = 4;
const X8: u32 = 8;
const X9: u32 = 9;
const X10: u32 = 10;
const X16: u32 = 16;
const X19: u32 = 19;
const X20: u32 = 20;
const X21: u32 = 21;
const X22: u32 = 22;
const XZR: u32 = 31;
const WZR: u32 = 31;

/// 依据运行时约定，把指令序列编码为一段可执行的 AArch64 机器码。
pub fn emit(ops: &[Op], runtime: Runtime, layout: &Layout) -> Vec<u8> {
    let mut code: Vec<u8> = Vec::new();
    let mut starts: Vec<usize> = Vec::with_capacity(ops.len() + 1);
    // 待回填的条件分支：(分支指令字节偏移, 目标指令下标)。
    let mut patches: Vec<(usize, usize)> = Vec::new();

    emit_prologue(&mut code, runtime, layout);

    for op in ops {
        starts.push(code.len());
        match *op {
            Op::Add(n) => {
                let delta = (n & 0xFF) as u32;
                if delta != 0 {
                    ins(&mut code, ldrb_w_reg(X10, X19, X20));
                    ins(&mut code, add_w_imm(X10, X10, delta));
                    ins(&mut code, strb_w_reg(X10, X19, X20));
                }
            }
            Op::Move(n) => emit_move(&mut code, n),
            Op::SetZero => ins(&mut code, strb_w_reg(WZR, X19, X20)),
            Op::Output => emit_output(&mut code, runtime, layout),
            Op::Input => emit_input(&mut code, runtime, layout),
            Op::JumpIfZero(target) => {
                ins(&mut code, ldrb_w_reg(X9, X19, X20));
                patches.push((code.len(), target));
                ins(&mut code, cbz_w(X9, 0));
            }
            Op::JumpIfNonZero(target) => {
                ins(&mut code, ldrb_w_reg(X9, X19, X20));
                patches.push((code.len(), target));
                ins(&mut code, cbnz_w(X9, 0));
            }
        }
    }
    starts.push(code.len());

    emit_epilogue(&mut code, runtime, layout);

    // 回填条件分支：目标是「配对括号的下一条指令」。
    for (pos, target) in patches {
        let pc = pos as i64;
        let dest = starts[target + 1] as i64;
        let imm19 = ((dest - pc) >> 2) as u32 & 0x7FFFF;
        let word = u32::from_le_bytes(code[pos..pos + 4].try_into().unwrap());
        let base = word & !(0x7FFFF << 5);
        code[pos..pos + 4].copy_from_slice(&(base | (imm19 << 5)).to_le_bytes());
    }

    code
}

fn emit_move(code: &mut Vec<u8>, n: i64) {
    if n == 0 {
        return;
    }
    if n > 0 && n <= 0xFFF {
        ins(code, add_x_imm(X20, X20, n as u32));
    } else if n < 0 && -n <= 0xFFF {
        ins(code, sub_x_imm(X20, X20, (-n) as u32));
    } else {
        load_imm64(code, X9, n.unsigned_abs());
        if n > 0 {
            ins(code, add_x_reg(X20, X20, X9));
        } else {
            ins(code, sub_x_reg(X20, X20, X9));
        }
    }
}

fn emit_prologue(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    if runtime == Runtime::Windows {
        // x0 = -11 (STD_OUTPUT_HANDLE)；调用 GetStdHandle。
        ins(code, movn_w(X0, 10));
        call_slot(code, layout.get_std_handle);
        ins(code, mov_x(X21, X0));
        // x0 = -10 (STD_INPUT_HANDLE)。
        ins(code, movn_w(X0, 9));
        call_slot(code, layout.get_std_handle);
        ins(code, mov_x(X22, X0));
    }
    load_imm64(code, X19, layout.tape);
    ins(code, mov_x(X20, XZR));
}

fn emit_epilogue(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    match runtime {
        Runtime::Windows => {
            ins(code, mov_x(X0, XZR));
            call_slot(code, layout.exit_process);
        }
        Runtime::Linux => {
            ins(code, movz_w(X8, 93)); // sys_exit
            ins(code, mov_x(X0, XZR));
            ins(code, svc(0));
        }
        Runtime::Macos => {
            load_imm64(code, X16, 0x2000001); // exit
            ins(code, mov_x(X0, XZR));
            ins(code, svc(0x80));
        }
    }
}

fn emit_output(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    match runtime {
        Runtime::Windows => {
            ins(code, mov_x(X0, X21)); // hFile
            ins(code, add_x_reg(X1, X19, X20)); // lpBuffer
            ins(code, movz_w(X2, 1)); // nNumberOfBytesToWrite
            load_imm64(code, X3, layout.iocount); // lpNumberOfBytesWritten
            ins(code, mov_x(X4, XZR)); // lpOverlapped
            call_slot(code, layout.write_file);
        }
        Runtime::Linux => {
            ins(code, movz_w(X8, 64)); // sys_write
            ins(code, movz_w(X0, 1)); // stdout
            ins(code, add_x_reg(X1, X19, X20));
            ins(code, movz_w(X2, 1));
            ins(code, svc(0));
        }
        Runtime::Macos => {
            load_imm64(code, X16, 0x2000004); // write
            ins(code, movz_w(X0, 1));
            ins(code, add_x_reg(X1, X19, X20));
            ins(code, movz_w(X2, 1));
            ins(code, svc(0x80));
        }
    }
}

fn emit_input(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    match runtime {
        Runtime::Windows => {
            ins(code, mov_x(X0, X22)); // hFile
            ins(code, add_x_reg(X1, X19, X20)); // lpBuffer
            ins(code, movz_w(X2, 1));
            load_imm64(code, X3, layout.iocount);
            ins(code, mov_x(X4, XZR));
            call_slot(code, layout.read_file);
            // 读取字节数为 0（EOF）时把当前单元清零。
            load_imm64(code, X9, layout.iocount);
            ins(code, ldr_w_imm(X9, X9, 0));
            ins(code, cbnz_w(X9, 2));
            ins(code, strb_w_reg(WZR, X19, X20));
        }
        Runtime::Linux => {
            ins(code, movz_w(X8, 63)); // sys_read
            ins(code, mov_x(X0, XZR)); // stdin
            ins(code, add_x_reg(X1, X19, X20));
            ins(code, movz_w(X2, 1));
            ins(code, svc(0));
            ins(code, cmp_x_zero(X0));
            ins(code, b_cond(COND_GT, 2));
            ins(code, strb_w_reg(WZR, X19, X20));
        }
        Runtime::Macos => {
            load_imm64(code, X16, 0x2000003); // read
            ins(code, mov_x(X0, XZR));
            ins(code, add_x_reg(X1, X19, X20));
            ins(code, movz_w(X2, 1));
            ins(code, svc(0x80));
            ins(code, cmp_x_zero(X0));
            ins(code, b_cond(COND_GT, 2));
            ins(code, strb_w_reg(WZR, X19, X20));
        }
    }
}

fn ins(code: &mut Vec<u8>, word: u32) {
    code.extend_from_slice(&word.to_le_bytes());
}

fn hw(shift: u32) -> u32 {
    shift / 16
}

/// `movz Xd, #imm16, lsl #shift`
fn movz_x(rd: u32, imm16: u32, shift: u32) -> u32 {
    0xD280_0000 | (hw(shift) << 21) | ((imm16 & 0xFFFF) << 5) | rd
}

/// `movk Xd, #imm16, lsl #shift`
fn movk_x(rd: u32, imm16: u32, shift: u32) -> u32 {
    0xF280_0000 | (hw(shift) << 21) | ((imm16 & 0xFFFF) << 5) | rd
}

/// `movz Wd, #imm16`
fn movz_w(rd: u32, imm16: u32) -> u32 {
    0x5280_0000 | ((imm16 & 0xFFFF) << 5) | rd
}

/// `movn Wd, #imm16`
fn movn_w(rd: u32, imm16: u32) -> u32 {
    0x1280_0000 | ((imm16 & 0xFFFF) << 5) | rd
}

/// `mov Xd, Xm`（别名：`orr Xd, XZR, Xm`）
fn mov_x(rd: u32, rm: u32) -> u32 {
    0xAA00_03E0 | (rm << 16) | rd
}

/// `add Xd, Xn, #imm12`
fn add_x_imm(rd: u32, rn: u32, imm12: u32) -> u32 {
    0x9100_0000 | ((imm12 & 0xFFF) << 10) | (rn << 5) | rd
}

/// `sub Xd, Xn, #imm12`
fn sub_x_imm(rd: u32, rn: u32, imm12: u32) -> u32 {
    0xD100_0000 | ((imm12 & 0xFFF) << 10) | (rn << 5) | rd
}

/// `add Xd, Xn, Xm`
fn add_x_reg(rd: u32, rn: u32, rm: u32) -> u32 {
    0x8B00_0000 | (rm << 16) | (rn << 5) | rd
}

/// `sub Xd, Xn, Xm`
fn sub_x_reg(rd: u32, rn: u32, rm: u32) -> u32 {
    0xCB00_0000 | (rm << 16) | (rn << 5) | rd
}

/// `add Wd, Wn, #imm12`
fn add_w_imm(rd: u32, rn: u32, imm12: u32) -> u32 {
    0x1100_0000 | ((imm12 & 0xFFF) << 10) | (rn << 5) | rd
}

/// `ldrb Wt, [Xn, Xm]`
fn ldrb_w_reg(rt: u32, rn: u32, rm: u32) -> u32 {
    0x3860_6800 | (rm << 16) | (rn << 5) | rt
}

/// `strb Wt, [Xn, Xm]`
fn strb_w_reg(rt: u32, rn: u32, rm: u32) -> u32 {
    0x3820_6800 | (rm << 16) | (rn << 5) | rt
}

/// `ldr Wt, [Xn, #imm12*4]`（此处仅用 imm12 = 0）
fn ldr_w_imm(rt: u32, rn: u32, imm12: u32) -> u32 {
    0xB940_0000 | ((imm12 & 0xFFF) << 10) | (rn << 5) | rt
}

/// `ldr Xt, [Xn, #imm12*8]`（此处仅用 imm12 = 0）
fn ldr_x_imm(rt: u32, rn: u32, imm12: u32) -> u32 {
    0xF940_0000 | ((imm12 & 0xFFF) << 10) | (rn << 5) | rt
}

/// `cbz Wt, #imm19`
fn cbz_w(rt: u32, imm19: u32) -> u32 {
    0x3400_0000 | ((imm19 & 0x7FFFF) << 5) | rt
}

/// `cbnz Wt, #imm19`
fn cbnz_w(rt: u32, imm19: u32) -> u32 {
    0x3500_0000 | ((imm19 & 0x7FFFF) << 5) | rt
}

/// `cmp Xn, #0`（别名：`subs XZR, Xn, #0`）
fn cmp_x_zero(rn: u32) -> u32 {
    0xF100_001F | (rn << 5)
}

const COND_GT: u32 = 0b1100;

/// `b.cond #imm19`
fn b_cond(cond: u32, imm19: u32) -> u32 {
    0x5400_0000 | ((imm19 & 0x7FFFF) << 5) | (cond & 0xF)
}

/// `svc #imm16`
fn svc(imm16: u32) -> u32 {
    0xD400_0001 | ((imm16 & 0xFFFF) << 5)
}

/// `blr Xn`
fn blr(rn: u32) -> u32 {
    0xD63F_0000 | (rn << 5)
}

/// 通过 IAT 槽位间接调用导入函数：读取槽位中的函数指针后 `blr`。
///
/// 与 x86-64 的 `mov rax, slot ; call [rax]` 等价，必须先解引用槽位。
fn call_slot(code: &mut Vec<u8>, slot: u64) {
    load_imm64(code, X9, slot);
    ins(code, ldr_x_imm(X9, X9, 0));
    ins(code, blr(X9));
}

/// 把 64 位常量加载到 Xd（`movz` + 若干 `movk`）。
fn load_imm64(code: &mut Vec<u8>, rd: u32, value: u64) {
    ins(code, movz_x(rd, (value & 0xFFFF) as u32, 0));
    for shift in [16, 32, 48] {
        let part = ((value >> shift) & 0xFFFF) as u32;
        if part != 0 {
            ins(code, movk_x(rd, part, shift));
        }
    }
}