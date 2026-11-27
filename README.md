# Notepad-RS

用 Rust 写的 Windows 文本 / 代码编辑器，对标 Notepad++ 的日常使用场景：
多标签、语法高亮、行号、查找替换、编码与换行符转换。

界面用 [egui](https://github.com/emilk/egui)（即时模式 GUI），**没有 WebView、没有运行时依赖**，
产物是一个几 MB 的单文件 exe，双击即开。

---

## 功能

| 区域 | 已实现 |
| --- | --- |
| 文件 | 新建 / 打开（可多选）/ 保存 / 另存为 / 全部保存 / 重新载入 / 最近打开 / 拖拽文件进窗口 / 命令行参数 |
| 标签 | 多标签、切换、关闭、未保存标记（●）、关闭前确认、退出前批量确认 |
| 编辑 | 撤销重做（Ctrl+Z/Y）、复制剪切粘贴、全选、插入日期时间（F5） |
| 显示 | 自动折行（Alt+Z，可开关）、行号槽、当前行指示、深/浅色主题、字号缩放（Ctrl+±、Ctrl+滚轮）、全屏 |
| 语法 | syntect 全量语法集（Rust / Python / JS / C / JSON / Markdown / INI… 约 100 种），按扩展名自动识别，可手动切换 |
| 查找 | 正则 / 全词 / 区分大小写 / 循环、上下查找、匹配计数、选中文本带入查找框 |
| 替换 | 替换当前、全部替换（支持 `$1` 捕获组） |
| 跳转 | 转到行（Ctrl+G） |
| 编码 | UTF-8 / UTF-8 BOM / GB18030 / Big5 / UTF-16 LE，自动识别（chardetng） |
| 换行 | CRLF / LF / CR 检测与转换 |
| 状态栏 | 行/列、选中字符数、总字符数、行数、编码、换行符、语言 |
| 会话 | 退出记住打开的标签与主题字号，下次启动恢复（`%APPDATA%\NotepadRS\settings.json`） |

## 快捷键

```
Ctrl+N/O/S        新建 / 打开 / 保存
Ctrl+Shift+S      另存为
Ctrl+W            关闭标签          Ctrl+Tab   下一个标签
Ctrl+F / Ctrl+H   查找 / 替换
F3 / Shift+F3     查找下一个 / 上一个
Ctrl+G            转到行            F5         插入日期时间
Ctrl+A            全选              F11        全屏
Alt+Z             自动折行开关      Esc        关闭查找栏
Ctrl+= / Ctrl+-   缩放
```

## 为什么是 egui 而不是 Tauri / 原生控件

- **Tauri**：要装 WebView2 + 前端工具链，产物是「exe + 资源目录」，不是单文件；内存占用也高。
- **原生 Scintilla 绑定**（Notepad++ 本体的做法）：最像 Notepad++，但要编译 C++ 依赖，Windows 上还要处理消息循环，绑定层维护成本高。
- **egui**：纯 Rust、单 crate 依赖、`cargo build` 出单文件 exe、跨平台、渲染帧率足够，缺点是非原生外观。

选 egui 是为了「一个人能在合理时间内把它写到能用」，不是因为它最像原生。

## 模块划分

```
src/
  main.rs      入口：窗口配置 + run_native
  app.rs       主窗口：菜单、工具栏、标签栏、状态栏、查找栏、对话框、动作分发
  document.rs  文档模型：文本/编码/换行符/光标/行数/脏标记；序列化与磁盘读写
  editor.rs    编辑区渲染：行号槽 + 高亮文本框 + 当前行；光标与选区回写
  highlight.rs syntect → egui::text::LayoutJob，单条缓存（key = revision+长度+字号+语言+主题）
  search.rs    查找状态 + 正则构建 + 一次扫描的匹配定位（O(n)）
  config.rs    settings.json 读写、最近文件、会话
  fonts.rs     从 C:\Windows\Fonts 加载 Consolas 与微软雅黑（中文字形必须，否则豆腐块）
```

### 几个关键实现决定

**1. 内部统一用 `\n`**
读文件时把 CRLF/CR 全部归一成 `\n`，`Document::eol` 只记住「保存时写回什么」。
这样编辑逻辑里不用到处判断 `\r`，而保存时仍然是用户原本的换行符。

**2. 行号按 Galley 的渲染行映射，而不是按「第 i 行 = i × 行高」**
行号槽和文本框放在同一行（`horizontal_top`）顶部对齐。开自动折行后，一个逻辑行会占多个
渲染行，所以行号改为遍历 `Galley.rows`：`Row::ends_with_newline` 为真说明这段是该逻辑行
的最后一段。行号只画在逻辑行的第一段上，当前行高亮从第一段 top 画到最后一段 bottom，
「转到行」取的也是第一段 top。

好处是折行与非折行走同一条代码路径（不会一套逻辑对、另一套错），y 坐标直接来自
`Row::rect`，不再自己乘行高。代价是：**必须依赖 `Galley.rows` 这个公开字段**，不过它是
epaint 的公开 API，不是私有排版结构。

**3. 高亮缓存的键里带 `revision`**
`TextEdit` 的 layouter 每帧至少调用一次，直接高亮 1 万行会卡死。
`Document.revision` 在内容变化时自增，缓存命中就只 clone 一次 `LayoutJob`。

**4. 查找结果用字符下标，一次扫描转换**
`regex` 给的是字节偏移，egui 光标要的是字符下标。`search::all_matches`
一次遍历把全部匹配转成字符区间，避免每次 `find_next` 都 O(n) 重扫。

**5. 设置选区要直接改 `TextEditState`**
「查找下一个」要把光标跳到匹配处并选中：拿到 `TextEdit::show()` 返回的
`state`，`state.cursor.set_char_range(Some(CCursorRange::two(a, b)))`，再
`state.store(ctx, response.id)`，下一帧生效。滚动位置另用 `ui.scroll_to_rect` 做。

## 构建

源码里没有二进制，本机也不需要装 Rust。见 **[BUILD.md](BUILD.md)**：

```powershell
$env:GH_TOKEN = "ghp_xxx"
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
```

产物在 `dist\notepad-rs.exe`。

## 已知限制

- 自动折行**默认关闭**（与 Notepad++ 一致），`Alt+Z` 或「视图 → 自动折行」开启。开启后长行
  不再横向滚动，但折行宽度是整窗宽度，没有做「按缩进对齐悬挂折行」。
- 代码不做软折行的语义处理：折行后的视觉行不参与缩进推断，注释/字符串跨行仍按原文本高亮。
- 撤销/重做用的是 egui `TextEdit` 内置的 undoer，菜单里没有暴露按钮。
- 编码转换只列了 5 种常用项；未列出的编码（如 Shift_JIS）能被识别并正确显示，但菜单里改不回去。
- 超大文件（> 10 MB）没有做增量高亮，输入会有可感知的延迟。
- 没有列编辑、宏、插件系统、文件对比——这些是 Notepad++ 的深水区，不在这一版范围内。
