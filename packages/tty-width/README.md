# `@iyowei/tty-width`

> 零依赖纯函数终端可见列宽计算、ANSI 转义剥离、定宽对齐、安全裁剪与折行原语库 (`sideEffects: false`, 零宿主 I/O)。

## 核心能力

- **`stripAnsi(text)`**: 剥离 ANSI CSI (含 SGR)、OSC (BEL / ST 终止) 与双字节转义序列。
- **`charWidth(ch)` / `isZeroWidthCodePoint(ch, code)` / `isFullWidthCodePoint(code)`**: 精确区分零宽字符 (C0/C1 控制符、`\p{Mn}`/`\p{Me}`/`\p{Cf}`、ZWJ、变体选择符)、半角字符 (ASCII、半角片假名) 与全角字符 (CJK 含扩展 B+、韩文、全角标点、宽 Emoji)。
- **`displayWidth(text)`**: 自动剥除 ANSI 转义后统计字符串的终端可见列宽。
- **`padEndDisplay(text, targetWidth)` / `padStartDisplay(text, targetWidth)`**: 按真实显示列宽左右补齐空格。
- **`truncateDisplay(text, maxWidth, ellipsis?)`**: 按码点与列宽安全裁剪纯文本并补省略号, 不撕裂 UTF-16 代理对。
- **`wrapDisplay(text, maxWidth)` / `wrapMultiline(text, maxWidth)` / `countPhysicalLines(lines, termCols)`**: 按单词与路径分隔符安全折行并统计物理终端行数。
