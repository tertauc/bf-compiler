//! Brainfuck 解释器（可在交互模式下跨行保留纸带与指针状态）。

use crate::program::{Op, TAPE_SIZE};
use std::io::{Read, Write};

/// 运行时错误。
pub enum RunError {
    /// 数据指针越界
    Pointer { pos: i64, size: usize },
    /// 标准流读写失败
    Io(String),
}

/// 逐指令跟踪钩子：解释器在执行每条指令之前调用一次。
pub trait Tracer {
    /// `pc` 为指令下标，`ptr` 为当前指针位置，`value` 为当前单元的值。
    fn before(&mut self, pc: usize, op: &Op, ptr: i64, value: u8);
}

/// 一台状态可复用的 Brainfuck 机器。
pub struct Machine {
    tape: Vec<u8>,
    ptr: i64,
    steps: u64,
}

impl Machine {
    pub fn new() -> Self {
        Machine {
            tape: vec![0u8; TAPE_SIZE],
            ptr: 0,
            steps: 0,
        }
    }

    /// 当前数据指针位置。
    pub fn ptr(&self) -> i64 {
        self.ptr
    }

    /// 最近一次执行所执行的指令条数。
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// 在当前纸带状态上执行一段指令序列。
    pub fn run<R: Read, W: Write>(
        &mut self,
        ops: &[Op],
        input: &mut R,
        out: &mut W,
    ) -> Result<(), RunError> {
        self.run_with(ops, input, out, None)
    }

    /// 同 [`Machine::run`]，但在每条指令前调用可选的跟踪钩子。
    pub fn run_with<R: Read, W: Write>(
        &mut self,
        ops: &[Op],
        input: &mut R,
        out: &mut W,
        mut tracer: Option<&mut dyn Tracer>,
    ) -> Result<(), RunError> {
        self.steps = 0;
        let mut pc = 0usize;
        let mut byte = [0u8; 1];

        while pc < ops.len() {
            if let Some(t) = tracer.as_mut() {
                t.before(pc, &ops[pc], self.ptr, self.tape[self.ptr as usize]);
            }
            self.steps += 1;
            match ops[pc] {
                Op::Add(n) => {
                    let idx = self.ptr as usize;
                    self.tape[idx] = (self.tape[idx] as i64 + n) as u8;
                    pc += 1;
                }
                Op::Move(n) => {
                    let next = self.ptr + n;
                    if next < 0 || next >= TAPE_SIZE as i64 {
                        return Err(RunError::Pointer {
                            pos: next,
                            size: TAPE_SIZE,
                        });
                    }
                    self.ptr = next;
                    pc += 1;
                }
                Op::Output => {
                    out.write_all(&[self.tape[self.ptr as usize]])
                        .map_err(|e| RunError::Io(e.to_string()))?;
                    pc += 1;
                }
                Op::Input => {
                    let value = match input.read(&mut byte) {
                        Ok(1) => byte[0],
                        _ => 0,
                    };
                    self.tape[self.ptr as usize] = value;
                    pc += 1;
                }
                Op::SetZero => {
                    self.tape[self.ptr as usize] = 0;
                    pc += 1;
                }
                Op::JumpIfZero(target) => {
                    pc = if self.tape[self.ptr as usize] == 0 {
                        target + 1
                    } else {
                        pc + 1
                    };
                }
                Op::JumpIfNonZero(target) => {
                    pc = if self.tape[self.ptr as usize] != 0 {
                        target + 1
                    } else {
                        pc + 1
                    };
                }
            }
        }

        Ok(())
    }
}