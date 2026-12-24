# Meneau Lab

将解压后的 `meneau-lab` 放在 `Meneau` 工作区旁，确保 `../Meneau/crates/meneau/Cargo.toml` 存在。若目录名不同，请调整本工程的 `Cargo.toml`。需要 Rust 1.92+ 和包含这套示例的 0.4 开发版源码。首次编译需要下载依赖。

Place the extracted `meneau-lab` directory next to a checkout of the matching 0.4 development source named `Meneau`. Adjust the path in `Cargo.toml` if necessary. Use Rust 1.92 or newer. The first build downloads dependencies.

```shell
cargo test --locked --bins
cargo run --locked --bin hello
```

| Binary | 中文 | English |
| --- | --- | --- |
| hello | 第一个窗口 | Counter window |
| checklist | 排序后保持任务身份 | Checklist with stable IDs |
| settings | 主题、滑杆与剪贴板 | Theme, slider and clipboard |
| rich | 富文本与 Markdown | Styled text and Markdown |
| rows | 百万行分页 | One million paged rows |
| locale | 翻译与复数 | Language fallback and plurals |
| edit | 组合输入与撤销 | Composition and undo |
| regions | 跳过重复投影 | Skip unchanged projections |
| panes | 原子拆分 | Atomic pane split |
| snapshot | 键盘与焦点 | Keyboard and focus |

前五个程序打开原生窗口，后五个程序在终端运行。The first five applications open windows. The last five run in a terminal.

在工程根目录运行 `cargo run --example cards -- . button slider` 生成按钮与滑杆的明暗主题预览图。Run the same command to render light and dark previews of both controls in the current directory.
