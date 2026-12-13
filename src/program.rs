//! Brainfuck 程序的解析、括号校验与指令优化。
//!
//! 除八种指令字符（`>` `<` `+` `-` `.` `,` `[` `]`）外的所有内容
//! （包括空格、换行、字母等）一律视为注释。

/// 数据纸带大小（单元数）。
pub const TAPE_SIZE: usize = 30_000;

/// 经过解析后的单条指令。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// 当前单元加上 n（n 可为负），按 u8 回绕
    Add(i64),
    /// 数据指针移动 n（n 可为负）
    Move(i64),
    /// 输出当前单元的字节
    Output,
    /// 读入一个字节到当前单元（EOF 记为 0）
    Input,
    /// 将当前单元清零
    SetZero,
    /// `[`：当前单元为 0 时跳转到 target 的次一条指令
    JumpIfZero(usize),
    /// `]`：当前单元非 0 时跳转到 target 的次一条指令
    JumpIfNonZero(usize),
}

/// 解析结果。
pub struct Program {
    pub ops: Vec<Op>,
}

/// 括号错误类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorKind {
    /// 存在未闭合的 `[`
    UnclosedBracket,
    /// 存在多余的 `]`
    ExtraBracket,
}

/// 解析错误，包含出错位置（行列均从 1 开始）。
pub struct ParseError {
    pub kind: ParseErrorKind,
    pub line: usize,
    pub col: usize,
}

/// 是否为八种合法指令之一。
pub fn is_command(byte: u8) -> bool {
    matches!(
        byte,
        b'>' | b'<' | b'+' | b'-' | b'.' | b',' | b'[' | b']'
    )
}

/// 去除所有无效的注释字符，仅保留八种指令。
pub fn strip(src: &[u8]) -> Vec<u8> {
    src.iter().copied().filter(|b| is_command(*b)).collect()
}

/// 过滤源码并解析为指令序列，同时校验 `[` `]` 是否配对。
pub fn parse(src: &[u8]) -> Result<Program, ParseError> {
    let mut ops: Vec<Op> = Vec::new();
    let mut positions: Vec<(usize, usize)> = Vec::new();

    let mut line = 1usize;
    let mut col = 1usize;
    for &b in src {
        match b {
            b'>' => {
                ops.push(Op::Move(1));
                positions.push((line, col));
            }
            b'<' => {
                ops.push(Op::Move(-1));
                positions.push((line, col));
            }
            b'+' => {
                ops.push(Op::Add(1));
                positions.push((line, col));
            }
            b'-' => {
                ops.push(Op::Add(-1));
                positions.push((line, col));
            }
            b'.' => {
                ops.push(Op::Output);
                positions.push((line, col));
            }
            b',' => {
                ops.push(Op::Input);
                positions.push((line, col));
            }
            b'[' => {
                ops.push(Op::JumpIfZero(0));
                positions.push((line, col));
            }
            b']' => {
                ops.push(Op::JumpIfNonZero(0));
                positions.push((line, col));
            }
            b'\n' => {
                line += 1;
                col = 1;
                continue;
            }
            _ => {}
        }
        col += 1;
    }

    // 用栈匹配括号，并写入跳转目标
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..ops.len() {
        match ops[i] {
            Op::JumpIfZero(_) => stack.push(i),
            Op::JumpIfNonZero(_) => match stack.pop() {
                Some(open) => {
                    ops[open] = Op::JumpIfZero(i);
                    ops[i] = Op::JumpIfNonZero(open);
                }
                None => {
                    let (line, col) = positions[i];
                    return Err(ParseError {
                        kind: ParseErrorKind::ExtraBracket,
                        line,
                        col,
                    });
                }
            },
            _ => {}
        }
    }

    if let Some(&open) = stack.last() {
        let (line, col) = positions[open];
        return Err(ParseError {
            kind: ParseErrorKind::UnclosedBracket,
            line,
            col,
        });
    }

    Ok(Program { ops })
}

/// 指令优化：合并连续的同类型操作，并把 `[-]` / `[+]` 识别为清零。
///
/// 由于合并会改变指令下标，这里在优化完成后重建括号跳转表。
pub fn optimize(ops: &[Op]) -> Vec<Op> {
    // 第一步：合并连续的 Add / Move
    let mut merged: Vec<Op> = Vec::with_capacity(ops.len());
    for &op in ops {
        match (merged.last_mut(), op) {
            (Some(Op::Add(a)), Op::Add(b)) => *a += b,
            (Some(Op::Move(a)), Op::Move(b)) => *a += b,
            _ => merged.push(op),
        }
    }
    merged.retain(|op| !matches!(op, Op::Add(0) | Op::Move(0)));

    // 第二步：识别 [-] / [+] 这类「循环清零」为 SetZero
    let mut out: Vec<Op> = Vec::with_capacity(merged.len());
    let mut i = 0;
    while i < merged.len() {
        let is_clear = i + 2 < merged.len()
            && matches!(merged[i], Op::JumpIfZero(_))
            && matches!(merged[i + 1], Op::Add(1) | Op::Add(-1))
            && matches!(merged[i + 2], Op::JumpIfNonZero(_));
        if is_clear {
            out.push(Op::SetZero);
            i += 3;
            continue;
        }
        out.push(match merged[i] {
            Op::JumpIfZero(_) => Op::JumpIfZero(0),
            Op::JumpIfNonZero(_) => Op::JumpIfNonZero(0),
            other => other,
        });
        i += 1;
    }

    rebuild_jumps(&mut out);
    out
}

/// 依据指令序列中 `[` `]` 的嵌套结构重建跳转目标。
fn rebuild_jumps(ops: &mut [Op]) {
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..ops.len() {
        match ops[i] {
            Op::JumpIfZero(_) => stack.push(i),
            Op::JumpIfNonZero(_) => {
                if let Some(open) = stack.pop() {
                    ops[open] = Op::JumpIfZero(i);
                    ops[i] = Op::JumpIfNonZero(open);
                }
            }
            _ => {}
        }
    }
}