# brainfuck

Brainfuck 编译器与解释器，用 Rust 编写。编译时不调用 C 编译器或外部链接器，直接生成原生可执行文件。

目标平台共 6 个：`windows-x86_64`、`windows-arm64`、`linux-x86_64`、`linux-arm64`、`macos-x86_64`、`macos-arm64`。默认按当前系统自动选择，可用 `-t/--target` 指定。

Windows x86-64 与 Linux x86-64 的产物已实际运行；Windows ARM64、Linux ARM64 与 macOS 的产物经反汇编与文件头校验，尚未在对应设备上运行。

## 功能

- 解释执行：运行 `.bf` 源文件、读取标准输入，或用 `-e` 执行命令行内联代码。
- 原生编译：把程序编码为 x86-64 或 AArch64 机器码，写入 PE32+、ELF64 或 Mach-O 文件。
- 指令优化：合并连续的 `+`、`-`、`>`、`<`，把 `[-]` 与 `[+]` 识别为清零。
- 交互模式：无文件参数且标准输入为终端时进入 REPL，纸带与指针跨行保留。
- 界面语言：简体中文与英文，选择结果写入配置文件。
- 详细输出：`-V/--verbose` 打印解析结果、执行摘要与编译诊断。
- 单步调试：`-d/--debug` 在执行每条指令前打印状态并等待回车。

## 安装

需要 Rust 2024 edition 工具链（Rust 1.85 起）。

```sh
git clone https://github.com/tertauc/bf-compiler
cd bf-compiler
cargo build --release
```

生成的程序位于 `target/release/brainfuck.exe`（Windows）或 `target/release/brainfuck`（Linux、macOS）。

## 用法

```sh
brainfuck [选项] [文件]
```

| 命令 | 行为 |
| --- | --- |
| `brainfuck` | 在终端中进入交互模式 |
| `brainfuck examples/hello.bf` | 解释并运行源文件 |
| `brainfuck -e '++++++++[>++++++++<-]>+.'` | 执行内联代码 |
| `brainfuck -c examples/hello.bf` | 编译为当前系统的可执行文件 |
| `brainfuck -c -t linux-x86_64 examples/hello.bf` | 编译为 Linux x86-64 可执行文件 |
| `brainfuck -s -o clean.bf examples/hello.bf` | 去除注释字符后写入 `clean.bf` |

### 选项

| 选项 | 说明 |
| --- | --- |
| `-h, --help` | 打印帮助 |
| `-v, --version` | 打印版本 |
| `--syntax` | 打印语法说明与示例代码 |
| `-c, --compile` | 编译为可执行文件 |
| `-o, --output <FILE>` | 指定输出文件 |
| `-t, --target <TARGET>` | 指定目标平台 |
| `-e, --eval <CODE>` | 执行内联代码，不能与源文件同时使用 |
| `-O, --optimize` | 解释执行时启用指令优化 |
| `-s, --strip-comments` | 仅保留八种指令并输出 |
| `-l, --lang <LANG>` | 设置并保存界面语言后退出，不执行其他任务 |
| `-V, --verbose` | 输出详细信息 |
| `-d, --debug` | 逐条指令单步执行 |

## 语法

纸带固定 30000 字节，初始全为 0；单元按 `u8` 回绕。八种指令如下：

| 指令 | 行为 |
| --- | --- |
| `>` | 指针右移一个单元 |
| `<` | 指针左移一个单元 |
| `+` | 当前单元加一 |
| `-` | 当前单元减一 |
| `.` | 输出当前单元 |
| `,` | 读入一个字节；遇到 EOF 写入 0 |
| `[` | 当前单元为 0 时跳到配对的 `]` 之后 |
| `]` | 当前单元不为 0 时跳回配对的 `[` 之后 |

八种指令以外的字符按注释忽略。运行 `brainfuck --syntax` 可查看内置说明与 Hello World、回显示例。

## 编译

`-c` 触发编译，默认以当前系统为目标。`-t` 可指定其他目标，取值见「支持范围」。

输出文件名默认为源文件主文件名；Windows 目标补 `.exe`，其他目标不加扩展名。`-o` 可覆盖输出路径。编译时始终启用指令优化。

生成文件不链接 libc 或第三方运行时库：Linux 目标为静态 ELF，Windows 目标仅导入 `kernel32.dll`，macOS 目标不依赖动态库。

## 交互模式

无源文件、无 `-e`，且标准输入为终端时进入。提示符为 `>>>`；存在未闭合的 `[` 时显示 `...` 并等待后续输入。输入 `exit` 或 `quit` 退出。纸带与指针在同一会话内保留。

## 配置

语言选择优先级：

1. 命令行 `-l/--lang`
2. 配置文件
3. 环境变量 `BRAINFUCK_LANG`，其次 `LC_ALL`、`LC_MESSAGES`、`LANG`
4. 默认 `zh_cn`

配置文件为 `config.toml`：

| 平台 | 路径 |
| --- | --- |
| Windows | `%APPDATA%\brainfuck\config.toml` |
| macOS | `~/Library/Application Support/brainfuck/config.toml` |
| Linux | `$XDG_CONFIG_HOME/brainfuck/config.toml`，未设置时为 `~/.config/brainfuck/config.toml` |

首次运行未找到配置文件时，以 `zh_cn` 创建。`-l/--lang` 会写入配置文件并立即退出；与 `--help`、`-v`、`--syntax` 同时使用时，只输出对应信息。

## 支持范围

| 目标 | 文件格式 |
| --- | --- |
| `windows-x86_64` | PE32+ |
| `windows-arm64` | PE32+ |
| `linux-x86_64` | ELF64 |
| `linux-arm64` | ELF64 |
| `macos-x86_64` | Mach-O 64 位 |
| `macos-arm64` | Mach-O 64 位，含 ad-hoc 签名 |

## 限制

- Windows ARM64、Linux ARM64 与 macOS 的目标文件尚未在对应设备上运行，目前仅完成反汇编与文件头校验。
- macOS 目标使用 ad-hoc 代码签名，未做 Apple 公证。
- 纸带固定 30000 字节，指针越界会报错并以非零状态退出。
- `-O` 只做指令合并与清零识别，不做跨循环优化。

## 许可

MIT License，见 `LICENSE`。
