# AGENTS.md — notepad-rs

- 项目：Rust + egui 写的 Windows 文本/代码编辑器（对标 Notepad++ 日常场景），产物是单文件 exe，无 WebView、无运行时依赖。
- 目录：`src/`（Rust 源码）、`Cargo.toml`、`BUILD.md`（构建说明）、`build.ps1`、`.github/`（CI，云端构建）。
- 不提交（已在 `.gitignore`）：`target/`、`dist/`（本地 exe 与截图）、`.ci/`（临时调试产物）、`build.log`、`*.pdb`。
- 历史提交：沿用既有约定与提交风格；本文件为接手说明，不改变原有规范。
- 远端：`github.com/00lingsui/notepad-rs`（public）。
