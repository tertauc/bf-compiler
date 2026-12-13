//! x86-64 机器码编码器。
//!
//! 约定：`r12` 保存纸带基址，`r13` 保存当前下标；其余寄存器按运行时约定使用。
//! Windows 运行时经导入表调用 kernel32，Linux / macOS 运行时直接使用系统调用。

use super::{Layout, Runtime};
use crate::program::Op;

/// 依据运行时约定，把指令序列编码为一段可执行的 x86-64 机器码。
pub fn emit(ops: &[Op], runtime: Runtime, layout: &Layout) -> Vec<u8> {
    let mut code: Vec<u8> = Vec::new();
    // 每条指令对应的起始偏移，末尾追加哨兵（代码总长度）。
    let mut starts: Vec<usize> = Vec::with_capacity(ops.len() + 1);
    // 待回填的跳转：(rel32 字段偏移, 目标指令下标)。
    let mut patches: Vec<(usize, usize)> = Vec::new();

    emit_prologue(&mut code, runtime, layout);

    for op in ops {
        starts.push(code.len());
        match *op {
            Op::Add(n) => {
                let delta = (n & 0xFF) as u8;
                if delta != 0 {
                    // add byte [r12+r13], imm8
                    code.extend_from_slice(&[0x43, 0x80, 0x04, 0x2C, delta]);
                }
            }
            Op::Move(n) => {
                if n > 0 {
                    // add r13, imm32
                    code.extend_from_slice(&[0x49, 0x81, 0xC5]);
                    code.extend_from_slice(&(n as i32).to_le_bytes());
                } else if n < 0 {
                    // sub r13, imm32
                    code.extend_from_slice(&[0x49, 0x81, 0xED]);
                    code.extend_from_slice(&((-n) as i32).to_le_bytes());
                }
            }
            // mov byte [r12+r13], 0
            Op::SetZero => code.extend_from_slice(&[0x43, 0xC6, 0x04, 0x2C, 0x00]),
            Op::Output => emit_output(&mut code, runtime, layout),
            Op::Input => emit_input(&mut code, runtime, layout),
            Op::JumpIfZero(target) => {
                emit_test(&mut code);
                code.extend_from_slice(&[0x0F, 0x84]);
                patches.push((code.len(), target));
                code.extend_from_slice(&[0, 0, 0, 0]);
            }
            Op::JumpIfNonZero(target) => {
                emit_test(&mut code);
                code.extend_from_slice(&[0x0F, 0x85]);
                patches.push((code.len(), target));
                code.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    starts.push(code.len());

    emit_epilogue(&mut code, runtime, layout);

    // 回填跳转：目标是「配对括号的下一条指令」。
    for (pos, target) in patches {
        let dest = starts[target + 1] as i64;
        let rel = dest - (pos as i64 + 4);
        code[pos..pos + 4].copy_from_slice(&(rel as i32).to_le_bytes());
    }

    code
}

/// `movzx eax, byte [r12+r13]` 后接 `test eax, eax`。
fn emit_test(code: &mut Vec<u8>) {
    code.extend_from_slice(&[0x43, 0x0F, 0xB6, 0x04, 0x2C, 0x85, 0xC0]);
}

fn emit_prologue(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    if runtime == Runtime::Windows {
        // and rsp, -16 ; sub rsp, 0x30
        code.extend_from_slice(&[0x48, 0x83, 0xE4, 0xF0, 0x48, 0x83, 0xEC, 0x30]);
        // mov ecx, -11 ; rax = GetStdHandle ; call [rax] ; mov r14, rax
        code.extend_from_slice(&[0xB9, 0xF5, 0xFF, 0xFF, 0xFF]);
        emit_call_slot(code, layout.get_std_handle);
        code.extend_from_slice(&[0x49, 0x89, 0xC6]);
        // mov ecx, -10 ; rax = GetStdHandle ; call [rax] ; mov r15, rax
        code.extend_from_slice(&[0xB9, 0xF6, 0xFF, 0xFF, 0xFF]);
        emit_call_slot(code, layout.get_std_handle);
        code.extend_from_slice(&[0x49, 0x89, 0xC7]);
    }
    // mov r12, tape ; xor r13d, r13d
    code.extend_from_slice(&[0x49, 0xBC]);
    code.extend_from_slice(&layout.tape.to_le_bytes());
    code.extend_from_slice(&[0x45, 0x31, 0xED]);
}

fn emit_epilogue(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    match runtime {
        Runtime::Windows => {
            code.extend_from_slice(&[0x48, 0x83, 0xC4, 0x30]); // add rsp, 0x30
            code.extend_from_slice(&[0x31, 0xC9]); // xor ecx, ecx
            emit_call_slot(code, layout.exit_process);
        }
        Runtime::Linux => {
            code.extend_from_slice(&[0xB8, 0x3C, 0x00, 0x00, 0x00]); // mov eax, 60
            code.extend_from_slice(&[0x31, 0xFF]); // xor edi, edi
            code.extend_from_slice(&[0x0F, 0x05]); // syscall
        }
        Runtime::Macos => {
            code.extend_from_slice(&[0xB8, 0x01, 0x00, 0x00, 0x02]); // mov eax, 0x2000001
            code.extend_from_slice(&[0x31, 0xFF]);
            code.extend_from_slice(&[0x0F, 0x05]);
        }
    }
}

fn emit_output(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    match runtime {
        Runtime::Windows => {
            code.extend_from_slice(&[0x4C, 0x89, 0xF1]); // mov rcx, r14
            code.extend_from_slice(&[0x4B, 0x8D, 0x14, 0x2C]); // lea rdx, [r12+r13]
            code.extend_from_slice(&[0x41, 0xB8, 0x01, 0x00, 0x00, 0x00]); // mov r8d, 1
            emit_movabs(code, 0x49, 0xB9, layout.iocount); // mov r9, iocount
            // mov qword [rsp+0x20], 0
            code.extend_from_slice(&[0x48, 0xC7, 0x44, 0x24, 0x20, 0x00, 0x00, 0x00, 0x00]);
            emit_call_slot(code, layout.write_file);
        }
        Runtime::Linux => {
            code.extend_from_slice(&[0xB8, 0x01, 0x00, 0x00, 0x00]); // mov eax, 1
            code.extend_from_slice(&[0xBF, 0x01, 0x00, 0x00, 0x00]); // mov edi, 1
            code.extend_from_slice(&[0x4B, 0x8D, 0x34, 0x2C]); // lea rsi, [r12+r13]
            code.extend_from_slice(&[0xBA, 0x01, 0x00, 0x00, 0x00]); // mov edx, 1
            code.extend_from_slice(&[0x0F, 0x05]); // syscall
        }
        Runtime::Macos => {
            code.extend_from_slice(&[0xB8, 0x04, 0x00, 0x00, 0x02]); // mov eax, 0x2000004
            code.extend_from_slice(&[0xBF, 0x01, 0x00, 0x00, 0x00]);
            code.extend_from_slice(&[0x4B, 0x8D, 0x34, 0x2C]);
            code.extend_from_slice(&[0xBA, 0x01, 0x00, 0x00, 0x00]);
            code.extend_from_slice(&[0x0F, 0x05]);
        }
    }
}

fn emit_input(code: &mut Vec<u8>, runtime: Runtime, layout: &Layout) {
    match runtime {
        Runtime::Windows => {
            code.extend_from_slice(&[0x4C, 0x89, 0xF9]); // mov rcx, r15
            code.extend_from_slice(&[0x4B, 0x8D, 0x14, 0x2C]);
            code.extend_from_slice(&[0x41, 0xB8, 0x01, 0x00, 0x00, 0x00]);
            emit_movabs(code, 0x49, 0xB9, layout.iocount);
            code.extend_from_slice(&[0x48, 0xC7, 0x44, 0x24, 0x20, 0x00, 0x00, 0x00, 0x00]);
            emit_call_slot(code, layout.read_file);
            // rax = &iocount ; eax = [rax] ; test ; jnz +5 ; mov byte [r12+r13], 0
            emit_movabs(code, 0x48, 0xB8, layout.iocount);
            code.extend_from_slice(&[0x8B, 0x00, 0x85, 0xC0, 0x75, 0x05]);
            code.extend_from_slice(&[0x43, 0xC6, 0x04, 0x2C, 0x00]);
        }
        Runtime::Linux => {
            code.extend_from_slice(&[0xB8, 0x00, 0x00, 0x00, 0x00]); // mov eax, 0
            code.extend_from_slice(&[0x31, 0xFF]); // xor edi, edi
            code.extend_from_slice(&[0x4B, 0x8D, 0x34, 0x2C]);
            code.extend_from_slice(&[0xBA, 0x01, 0x00, 0x00, 0x00]);
            code.extend_from_slice(&[0x0F, 0x05]); // syscall
            code.extend_from_slice(&[0x48, 0x85, 0xC0]); // test rax, rax
            code.extend_from_slice(&[0x7F, 0x05]); // jg +5
            code.extend_from_slice(&[0x43, 0xC6, 0x04, 0x2C, 0x00]);
        }
        Runtime::Macos => {
            code.extend_from_slice(&[0xB8, 0x03, 0x00, 0x00, 0x02]); // mov eax, 0x2000003
            code.extend_from_slice(&[0x31, 0xFF]);
            code.extend_from_slice(&[0x4B, 0x8D, 0x34, 0x2C]);
            code.extend_from_slice(&[0xBA, 0x01, 0x00, 0x00, 0x00]);
            code.extend_from_slice(&[0x0F, 0x05]);
            code.extend_from_slice(&[0x48, 0x85, 0xC0]);
            code.extend_from_slice(&[0x7F, 0x05]);
            code.extend_from_slice(&[0x43, 0xC6, 0x04, 0x2C, 0x00]);
        }
    }
}

/// `mov r64, imm64`，其中 `prefix` 为 REX 字节、`opcode` 为 `B8+rd`。
fn emit_movabs(code: &mut Vec<u8>, prefix: u8, opcode: u8, value: u64) {
    code.push(prefix);
    code.push(opcode);
    code.extend_from_slice(&value.to_le_bytes());
}

/// `mov rax, slot ; call [rax]`。
fn emit_call_slot(code: &mut Vec<u8>, slot: u64) {
    emit_movabs(code, 0x48, 0xB8, slot);
    code.extend_from_slice(&[0xFF, 0x10]);
}