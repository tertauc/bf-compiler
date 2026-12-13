//! brainfuck：Brainfuck 编译器与解释器。

mod color;
mod compiler;
mod config;
mod interpreter;
mod lang;
mod program;

use compiler::Target;
use interpreter::{Machine, RunError};
use lang::Lang;
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const BIN: &str = env!("CARGO_PKG_NAME");
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    color::init();
    let args: Vec<String> = std::env::args().skip(1).collect();

    // 确定界面语言，优先级：命令行 -l/--lang > 配置文件 > 环境变量 > 默认中文。
    let requested = prescan_lang(&args);
    let stored = config::load_language();
    let mut language = stored.unwrap_or_else(detect_language);
    let mut persist = false;
    if let Some(req) = &requested {
        match Lang::parse(req) {
            Some(parsed) => {
                language = parsed;
                // 命令行指定的语言尚未保存或与已保存的不同时，写回配置文件。
                persist = stored != Some(parsed);
            }
            None => {
                lang::init(language);
                eprintln!(
                    "{} {}",
                    color::bold_red(&lang::t("error.prefix")),
                    lang::t("error.bad_lang").replace("{lang}", req)
                );
                return ExitCode::FAILURE;
            }
        }
    } else if stored.is_none() {
        // 未识别到配置文件：使用默认语言并创建配置文件。
        persist = true;
    }
    lang::init(language);

    let mut save_error = None;
    if persist {
        if let Err(message) = config::save_language(language) {
            save_error = Some(message);
        }
    }

    // 显式指定 -l/--lang 时，仅修改语言并直接提示结果；
    // 帮助/版本等纯信息选项仍照常输出，其余任务（运行/编译/剥离/内联）一律阻塞。
    if requested.is_some() {
        let info_only = args
            .iter()
            .any(|a| matches!(a.as_str(), "-h" | "--help" | "-v" | "--version" | "--syntax"));
        if let Some(message) = save_error {
            eprintln!("{} {message}", color::bold_yellow(&lang::t("warn.prefix")));
        } else if !info_only {
            println!(
                "{} {}",
                color::bold_green(&lang::t("status.lang_set")),
                color::cyan(language.code())
            );
        }
    }

    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{} {message}", color::bold_red(&lang::t("error.prefix")));
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let mut compile = false;
    let mut optimize = false;
    let mut strip_comments = false;
    let mut help = false;
    let mut version = false;
    let mut syntax = false;
    let mut output: Option<PathBuf> = None;
    let mut input: Option<PathBuf> = None;
    let mut eval: Option<String> = None;
    let mut lang_requested = false;
    let mut target_arg: Option<String> = None;
    let mut verbose = false;
    let mut debug = false;

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-h" | "--help" => help = true,
            "-v" | "--version" => version = true,
            "--syntax" => syntax = true,
            "-c" | "--compile" => compile = true,
            "-O" | "--optimize" => optimize = true,
            "-s" | "--strip-comments" => strip_comments = true,
            "-V" | "--verbose" => verbose = true,
            "-d" | "--debug" => debug = true,
            "-e" | "--eval" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| lang::t("error.missing_eval"))?;
                eval = Some(value.clone());
            }
            "-o" | "--output" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| lang::t("error.missing_output"))?;
                output = Some(PathBuf::from(value));
            }
            "-l" | "--lang" => {
                i += 1;
                if args.get(i).is_none() {
                    return Err(lang::t("error.missing_lang"));
                }
                lang_requested = true;
            }
            "-t" | "--target" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| lang::t("error.missing_target"))?;
                target_arg = Some(value.clone());
            }
            other if other.starts_with("--eval=") => {
                eval = Some(other["--eval=".len()..].to_string());
            }
            other if other.starts_with("--target=") => {
                target_arg = Some(other["--target=".len()..].to_string());
            }
            other if other.starts_with("--output=") => {
                output = Some(PathBuf::from(&other["--output=".len()..]));
            }
            other if other.starts_with("--lang=") => lang_requested = true,
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(lang::t("error.unknown_option")
                    .replace("{opt}", other)
                    .replace("{bin}", BIN));
            }
            other => {
                if input.is_some() {
                    return Err(lang::t("error.too_many_files").replace("{file}", other));
                }
                input = Some(PathBuf::from(other));
            }
        }
        i += 1;
    }

    if eval.is_some() && input.is_some() {
        return Err(lang::t("error.conflict_source"));
    }

    // --debug 逐指令单步，本身即是一种详细输出，故隐含 --verbose。
    let verbose = verbose || debug;

    if help {
        print_help();
        return Ok(());
    }
    if version {
        print_version();
        return Ok(());
    }
    if syntax {
        print_syntax();
        return Ok(());
    }

    // 指定了 -l/--lang 时，语言修改已完成（结果已由 main 提示），阻塞其余所有任务。
    if lang_requested {
        return Ok(());
    }

    if strip_comments {
        let src = match &eval {
            Some(code) => code.clone().into_bytes(),
            None => read_input(&input)?,
        };
        return write_output(output.as_deref(), &program::strip(&src));
    }

    if compile {
        // 目标平台：命令行 --target 优先，否则自动识别当前系统。
        let target = match &target_arg {
            Some(name) => Target::parse(name)
                .ok_or_else(|| lang::t("error.bad_target").replace("{target}", name))?,
            None => Target::host(),
        };
        let (src, label, out_default) = match &eval {
            Some(code) => (code.clone().into_bytes(), "<eval>".to_string(), PathBuf::from("out")),
            None => {
                let path = input
                    .clone()
                    .ok_or_else(|| lang::t("error.compile_needs_file"))?;
                warn_extension(&path);
                let src = read_source(&path)?;
                (src, path.display().to_string(), default_output(&path))
            }
        };
        let ops = prepare(&src, &label, true, verbose)?;
        let out = normalize_output(output.unwrap_or(out_default), target);

        println!(
            "   {} {}",
            color::bold_green(&lang::t("status.target")),
            color::cyan(target.name())
        );
        println!(
            "   {} {}",
            color::bold_green(&lang::t("status.compiling")),
            color::cyan(&label)
        );
        let code_len = compiler::compile(&ops, &out, target)?;
        println!(
            "    {} {}",
            color::bold_green(&lang::t("status.finished")),
            lang::t("status.generated").replace("{file}", &color::cyan(&out.display().to_string()))
        );
        if verbose {
            print_compile_diagnostics(target, code_len, &out);
        }
        return Ok(());
    }

    // 内联代码：直接解释执行命令行传入的 Brainfuck 代码。
    if let Some(code) = &eval {
        let ops = prepare(code.as_bytes(), "<eval>", optimize, verbose)?;
        return run_ops(&ops, verbose, debug);
    }

    match &input {
        Some(path) => {
            warn_extension(path);
            let src = read_source(path)?;
            let ops = prepare(&src, &path.display().to_string(), optimize, verbose)?;
            run_ops(&ops, verbose, debug)
        }
        None => {
            if std::io::stdin().is_terminal() {
                repl()
            } else {
                let mut buffer = Vec::new();
                std::io::stdin()
                    .read_to_end(&mut buffer)
                    .map_err(|e| lang::t("error.stdin").replace("{err}", &e.to_string()))?;
                let ops = prepare(&buffer, "<stdin>", optimize, verbose)?;
                run_ops(&ops, verbose, debug)
            }
        }
    }
}

/// 解析源码并按需优化，返回最终指令序列；verbose 模式下输出读取与解析信息。
fn prepare(
    src: &[u8],
    label: &str,
    optimize: bool,
    verbose: bool,
) -> Result<Vec<program::Op>, String> {
    let parsed = parse_or_error(src, label)?;
    let parsed_len = parsed.ops.len();
    let ops = if optimize {
        program::optimize(&parsed.ops)
    } else {
        parsed.ops
    };
    if verbose {
        let tag = color::bold(&lang::t("verbose.tag"));
        eprintln!(
            "{tag} {}",
            lang::t("verbose.source")
                .replace("{src}", label)
                .replace("{bytes}", &src.len().to_string())
        );
        eprintln!(
            "{tag} {}",
            lang::t("verbose.parsed").replace("{parsed}", &parsed_len.to_string())
        );
        if optimize {
            eprintln!(
                "{tag} {}",
                lang::t("verbose.optimized").replace("{ops}", &ops.len().to_string())
            );
        }
    }
    Ok(ops)
}

/// 一次性解释执行一段指令序列。
fn run_ops(ops: &[program::Op], verbose: bool, debug: bool) -> Result<(), String> {
    let mut machine = Machine::new();
    let mut stdout = std::io::stdout();

    let result = if debug {
        eprintln!(
            "{} {}",
            color::bold(&lang::t("debug.tag")),
            lang::t("debug.header")
        );
        let mut tracer = StepTracer;
        let mut input = std::io::stdin();
        machine.run_with(ops, &mut input, &mut stdout, Some(&mut tracer))
    } else {
        let mut input = std::io::stdin().lock();
        let mut out = std::io::BufWriter::new(std::io::stdout().lock());
        let result = machine.run(ops, &mut input, &mut out);
        let _ = out.flush();
        result
    };
    let _ = stdout.flush();

    if verbose {
        let tag = color::bold(&lang::t("verbose.tag"));
        eprintln!(
            "{tag} {}",
            lang::t("verbose.summary")
                .replace("{steps}", &machine.steps().to_string())
                .replace("{ptr}", &machine.ptr().to_string())
        );
    }

    result.map_err(format_run_error)
}

/// 调试模式：每条指令执行前打印状态并等待回车。
struct StepTracer;

impl interpreter::Tracer for StepTracer {
    fn before(&mut self, pc: usize, op: &program::Op, ptr: i64, value: u8) {
        // 先刷新程序输出，使 trace 与输出交错可见。
        let _ = std::io::stdout().flush();
        eprintln!(
            "{} {}",
            color::bold(&lang::t("debug.tag")),
            lang::t("debug.trace")
                .replace("{pc}", &pc.to_string())
                .replace("{op}", &op_text(op))
                .replace("{ptr}", &ptr.to_string())
                .replace("{cell}", &value.to_string())
        );
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
}

/// 把指令渲染为便于阅读的调试文本。
fn op_text(op: &program::Op) -> String {
    match op {
        program::Op::Add(n) => format!("Add({n})"),
        program::Op::Move(n) => format!("Move({n})"),
        program::Op::Output => "Output(.)".to_string(),
        program::Op::Input => "Input(,)".to_string(),
        program::Op::SetZero => "SetZero".to_string(),
        program::Op::JumpIfZero(target) => format!("JumpIfZero([-> {target})"),
        program::Op::JumpIfNonZero(target) => format!("JumpIfNonZero(] -> {target})"),
    }
}

/// verbose 模式下的编译诊断：内存布局与生成文件大小。
fn print_compile_diagnostics(target: Target, code_len: usize, out: &Path) {
    let tag = color::bold(&lang::t("verbose.tag"));
    let layout = compiler::layout(target);
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    let line = |text: String| eprintln!("{tag} {text}");

    line(lang::t("verbose.code_len").replace("{code}", &code_len.to_string()));
    line(lang::t("verbose.file_size").replace("{size}", &size.to_string()));
    line(lang::t("verbose.tape").replace("{tape}", &hex_addr(layout.tape)));
    line(lang::t("verbose.io").replace("{io}", &hex_addr(layout.iocount)));
    if layout.get_std_handle != 0 {
        line(
            lang::t("verbose.iat")
                .replace("{get}", &hex_addr(layout.get_std_handle))
                .replace("{read}", &hex_addr(layout.read_file))
                .replace("{write}", &hex_addr(layout.write_file))
                .replace("{exit}", &hex_addr(layout.exit_process)),
        );
    }
}

/// 以 `0x` 前缀的十六进制显示地址。
fn hex_addr(value: u64) -> String {
    format!("0x{value:X}")
}

/// 类 Python / Lua 的交互模式：跨行保留纸带与指针状态。
fn repl() -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    let _ = writeln!(
        out,
        "{}",
        color::bold(&lang::t("repl.banner").replace("{version}", VERSION))
    );
    let _ = writeln!(out, "{}", color::cyan(&lang::t("repl.hint")));
    let _ = out.flush();

    let mut machine = Machine::new();
    let mut pending = String::new();

    loop {
        let prompt = if pending.is_empty() { ">>> " } else { "... " };
        let _ = write!(out, "{}", color::bold_green(prompt));
        let _ = out.flush();

        let mut line = String::new();
        // 显式限定锁的作用域，避免锁在 match 期间被临时值持有。
        let read_result = {
            let mut guard = stdin.lock();
            guard.read_line(&mut line)
        };
        match read_result {
            Ok(0) => {
                let _ = writeln!(out);
                return Ok(());
            }
            Ok(_) => {}
            Err(e) => return Err(lang::t("error.stdin").replace("{err}", &e.to_string())),
        }

        let trimmed = line.trim();
        if pending.is_empty()
            && (trimmed.eq_ignore_ascii_case("exit") || trimmed.eq_ignore_ascii_case("quit"))
        {
            return Ok(());
        }
        pending.push_str(&line);

        match program::parse(pending.as_bytes()) {
            // 存在未闭合的 '['，继续等待输入（多行循环）
            Err(e) if e.kind == program::ParseErrorKind::UnclosedBracket => continue,
            Err(e) => {
                let message = match e.kind {
                    program::ParseErrorKind::UnclosedBracket => lang::t("error.bracket_open"),
                    program::ParseErrorKind::ExtraBracket => lang::t("error.bracket_extra"),
                };
                let _ = writeln!(
                    out,
                    "{} {}:{}: {message}",
                    color::bold_red(&lang::t("error.prefix")),
                    e.line,
                    e.col
                );
                pending.clear();
            }
            Ok(parsed) => {
                let ops = program::optimize(&parsed.ops);
                let mut input = stdin.lock();
                let result = machine.run(&ops, &mut input, &mut out);
                let _ = out.flush();
                if let Err(err) = result {
                    let _ = writeln!(
                        out,
                        "{} {}",
                        color::bold_red(&lang::t("error.prefix")),
                        format_run_error(err)
                    );
                }
                pending.clear();
            }
        }
    }
}

fn format_run_error(error: RunError) -> String {
    match error {
        RunError::Pointer { pos, size } => lang::t("error.pointer")
            .replace("{pos}", &pos.to_string())
            .replace("{size}", &size.to_string()),
        RunError::Io(err) => lang::t("error.io").replace("{err}", &err),
    }
}

/// 读取源文件，失败时给出带文件名与系统错误的提示。
fn read_source(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| {
        lang::t("error.read_file")
            .replace("{file}", &path.display().to_string())
            .replace("{err}", &e.to_string())
    })
}

/// 读取输入：给定文件则读文件，否则读标准输入。
fn read_input(input: &Option<PathBuf>) -> Result<Vec<u8>, String> {
    match input {
        Some(path) => {
            warn_extension(path);
            read_source(path)
        }
        None => {
            let mut buffer = Vec::new();
            std::io::stdin()
                .read_to_end(&mut buffer)
                .map_err(|e| lang::t("error.stdin").replace("{err}", &e.to_string()))?;
            Ok(buffer)
        }
    }
}

/// 写出结果：给定路径写文件，否则写标准输出。
fn write_output(path: Option<&Path>, data: &[u8]) -> Result<(), String> {
    match path {
        Some(path) => std::fs::write(path, data).map_err(|e| {
            lang::t("error.write_file")
                .replace("{file}", &path.display().to_string())
                .replace("{err}", &e.to_string())
        }),
        None => {
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            out.write_all(data)
                .and_then(|_| out.flush())
                .map_err(|e| lang::t("error.io").replace("{err}", &e.to_string()))
        }
    }
}

/// 源文件扩展名不是 `.bf` 时给出警告，但不影响执行。
fn warn_extension(path: &Path) {
    let is_bf = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("bf"));
    if !is_bf {
        eprintln!(
            "{} {}",
            color::bold_yellow(&lang::t("warn.prefix")),
            lang::t("warn.extension").replace("{file}", &path.display().to_string())
        );
    }
}

fn parse_or_error(src: &[u8], label: &str) -> Result<program::Program, String> {
    program::parse(src).map_err(|e| {
        let message = match e.kind {
            program::ParseErrorKind::UnclosedBracket => lang::t("error.bracket_open"),
            program::ParseErrorKind::ExtraBracket => lang::t("error.bracket_extra"),
        };
        format!("{label}:{}:{}: {message}", e.line, e.col)
    })
}

/// 由源文件推导默认输出文件名（不含扩展名）。
fn default_output(input: &Path) -> PathBuf {
    let stem = input
        .file_stem()
        .unwrap_or_else(|| std::ffi::OsStr::new("out"));
    PathBuf::from(stem)
}

/// 按目标平台为缺少扩展名的可执行文件补上扩展名。
fn normalize_output(mut path: PathBuf, target: Target) -> PathBuf {
    if path.extension().is_none() {
        if let Some(ext) = target.exe_extension() {
            path.set_extension(ext);
        }
    }
    path
}

/// 预扫描语言选项，使 `--help` 也能按指定语言输出。
fn prescan_lang(args: &[String]) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-l" | "--lang" => return iter.next().cloned(),
            other if other.starts_with("--lang=") => {
                return Some(other["--lang=".len()..].to_string());
            }
            _ => {}
        }
    }
    None
}

/// 依据环境变量推断默认语言，未识别时回退为简体中文。
fn detect_language() -> Lang {
    if let Ok(value) = std::env::var("BRAINFUCK_LANG") {
        if let Some(lang) = Lang::parse(&value) {
            return lang;
        }
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let value = value.to_ascii_lowercase();
            if value.starts_with("zh") {
                return Lang::ZhCn;
            }
            if value.starts_with("en") {
                return Lang::EnUs;
            }
        }
    }
    Lang::ZhCn
}

fn print_version() {
    println!("{} {VERSION}", color::bold(BIN));
}

/// 打印 Brainfuck 语法说明与示例代码。
fn print_syntax() {
    let heading = |text: &str| color::bold_green(text);
    let cmd = |symbol: &str, desc: &str| println!("  {}  {desc}", color::cyan(symbol));

    // 示例程序为语言无关内容，直接内置，无需翻译。
    const HELLO: &str = "++++++++[>++++[>++>+++>+++>+<<<<-]>+>+>->>+[<]<-]>>.>---.+++++++..+++.>>.<-.<.+++.------.--------.>>+.>++.";
    const CAT: &str = ",[.,]";

    println!("{}", lang::t("syntax.title"));
    println!();
    println!("{}", lang::t("syntax.intro"));
    println!();
    println!("{}", heading(&lang::t("syntax.commands")));
    cmd(">", &lang::t("syntax.cmd_gt"));
    cmd("<", &lang::t("syntax.cmd_lt"));
    cmd("+", &lang::t("syntax.cmd_plus"));
    cmd("-", &lang::t("syntax.cmd_minus"));
    cmd(".", &lang::t("syntax.cmd_dot"));
    cmd(",", &lang::t("syntax.cmd_comma"));
    cmd("[", &lang::t("syntax.cmd_open"));
    cmd("]", &lang::t("syntax.cmd_close"));
    println!();
    println!("{}", lang::t("syntax.note"));
    println!();
    println!("{}", heading(&lang::t("syntax.examples")));
    println!();
    println!("  {}", lang::t("syntax.ex_hello"));
    println!("    {}", color::cyan(HELLO));
    println!();
    println!("  {}", lang::t("syntax.ex_cat"));
    println!("    {}", color::cyan(CAT));
    println!();
    println!("  {}", lang::t("syntax.ex_run"));
    println!("    {}", color::cyan(&format!("{BIN} -e \",[.,]\"")));
    println!("    {}", color::cyan(&format!("{BIN} -c hello.bf")));
}

fn print_help() {
    let heading = |text: &str| color::bold_green(text);

    // 依据「显示宽度」对齐，避免 ANSI 转义序列与全角字符影响列宽。
    let opt = |visible: &str, colored: String, desc: &str| {
        let padding = 26usize.saturating_sub(2 + display_width(visible)).max(1);
        println!("  {colored}{}{desc}", " ".repeat(padding));
    };
    let example = |invocation: &str, desc: &str| {
        let padding = 28usize.saturating_sub(display_width(invocation)).max(1);
        println!("  {}{}{desc}", color::cyan(invocation), " ".repeat(padding));
    };

    println!("{}", lang::t("help.title"));
    println!();
    println!(
        "{} {BIN} {}",
        heading(&lang::t("help.usage")),
        lang::t("help.usage_suffix")
    );
    println!();
    println!("{}", heading(&lang::t("help.args")));
    let file_arg = lang::t("help.arg_file");
    opt(&file_arg, color::cyan(&file_arg), &lang::t("help.arg_file_desc"));
    println!();
    println!("{}", heading(&lang::t("help.options")));
    opt(
        "-c, --compile",
        format!("{}, {}", color::bold("-c"), color::bold("--compile")),
        &lang::t("help.opt_compile"),
    );
    opt(
        "-o, --output <FILE>",
        format!(
            "{}, {} {}",
            color::bold("-o"),
            color::bold("--output"),
            color::cyan("<FILE>")
        ),
        &lang::t("help.opt_output"),
    );
    opt(
        "-t, --target <TARGET>",
        format!(
            "{}, {} {}",
            color::bold("-t"),
            color::bold("--target"),
            color::cyan("<TARGET>")
        ),
        &lang::t("help.opt_target"),
    );
    opt(
        "-e, --eval <CODE>",
        format!(
            "{}, {} {}",
            color::bold("-e"),
            color::bold("--eval"),
            color::cyan("<CODE>")
        ),
        &lang::t("help.opt_eval"),
    );
    opt(
        "-O, --optimize",
        format!("{}, {}", color::bold("-O"), color::bold("--optimize")),
        &lang::t("help.opt_optimize"),
    );
    opt(
        "-s, --strip-comments",
        format!("{}, {}", color::bold("-s"), color::bold("--strip-comments")),
        &lang::t("help.opt_strip"),
    );
    opt(
        "-l, --lang <LANG>",
        format!(
            "{}, {} {}",
            color::bold("-l"),
            color::bold("--lang"),
            color::cyan("<LANG>")
        ),
        &lang::t("help.opt_lang"),
    );
    opt(
        "-h, --help",
        format!("{}, {}", color::bold("-h"), color::bold("--help")),
        &lang::t("help.opt_help"),
    );
    opt(
        "-v, --version",
        format!("{}, {}", color::bold("-v"), color::bold("--version")),
        &lang::t("help.opt_version"),
    );
    opt(
        "--syntax",
        color::bold("--syntax"),
        &lang::t("help.opt_syntax"),
    );
    opt(
        "-V, --verbose",
        format!("{}, {}", color::bold("-V"), color::bold("--verbose")),
        &lang::t("help.opt_verbose"),
    );
    opt(
        "-d, --debug",
        format!("{}, {}", color::bold("-d"), color::bold("--debug")),
        &lang::t("help.opt_debug"),
    );
    println!();
    println!("{}", heading(&lang::t("help.examples")));
    example(BIN, &lang::t("help.ex_repl"));
    example(&format!("{BIN} hello.bf"), &lang::t("help.ex_run"));
    example(&format!("{BIN} -c hello.bf"), &lang::t("help.ex_compile"));
    example(
        &format!("{BIN} -c -t linux-x86_64 hello.bf"),
        &lang::t("help.ex_target"),
    );
    example(&format!("{BIN} -s hello.bf"), &lang::t("help.ex_strip"));
    example(
        &format!("{BIN} -e \",[.,]\""),
        &lang::t("help.ex_eval"),
    );
    example(
        &format!("{BIN} -l en_us --help"),
        &lang::t("help.ex_lang"),
    );
}

/// 估算字符串在终端中的显示宽度（全角字符按 2 列计）。
fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| {
            let cp = c as u32;
            let wide = matches!(cp,
                0x1100..=0x115F
                | 0x2E80..=0xA4CF
                | 0xAC00..=0xD7A3
                | 0xF900..=0xFAFF
                | 0xFE30..=0xFE4F
                | 0xFF00..=0xFF60
                | 0xFFE0..=0xFFE6);
            if wide { 2 } else { 1 }
        })
        .sum()
}