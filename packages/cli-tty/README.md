# `@iyowei/cli-tty`

> 仓内共享私有库 (`"private": true`, `"clisRole": "shared-lib"`, 不单独发布到 npm)。

零第三方运行时依赖的终端显示原语库, 面向双运行时 (Bun / Node.js `>= 22.18.0`) CLI 工具, 统一收口东亚显示列宽与折行、色彩能力探测与 ANSI SGR 样式、Braille 旋转指示器 / 跑马灯高亮以及交互式 `readline` 确认会话。

## 模块与公开导出 (`src/index.ts`)

顶层入口 (`src/index.ts`, 编译产物 `dist/index.js` + `dist/index.d.ts`) 共暴露 38 项导出 (25 个值 + 13 个类型; 内部常量与判定细节保留在各子模块内不经顶层 barrel 泄漏):

- **显示列宽与折行 (`src/width.ts`, 10 个值, 纯函数)**:
  - `stripAnsi`、`isFullWidthCodePoint`、`charWidth`、`displayWidth`、`padEndDisplay`、`padStartDisplay`、`truncateDisplay`、`wrapDisplay`、`wrapMultiline`、`countPhysicalLines`
- **色彩能力探测与 ANSI SGR 样式 (`src/color-core.ts` 纯内核 + `src/color-detect.ts` 宿主适配, 8 个值 + 4 个类型)**:
  - 值: `isLightBackgroundEnv`、`paintSgr`、`paintFg`、`paintFgOnBg`、`detectColorChannels`、`supportsStreamColor`、`supportsTrueColor`、`detectLightTerminal`
  - 类型: `ColorChannels`、`ColorEnv`、`ColorPair`、`TtyFlags`
- **TTY Braille 旋转器与跑马灯 (`src/spinner-core.ts` 纯内核 + `src/spinner-controller.ts` 可注入控制器, 4 个值 + 6 个类型)**:
  - 值: `spinnerFrameAt`、`formatElapsedMs`、`renderShimmerText`、`createTtySpinner`
  - 类型 (`src/spinner-core.ts`): `ShimmerSgrPalette`、`SpinnerLineInput`
  - 类型 (`src/spinner-controller.ts`): `SpinnerTimerHandle`、`TtySpinner`、`TtySpinnerFrameText`、`TtySpinnerOptions`
- **交互式 `readline` 问答与确认 (`src/readline-session.ts`, 3 个值 + 3 个类型)**:
  - 值: `createReadlineSession`、`parseConfirmAnswer`、`promptConfirmOnce`
  - 类型: `ConfirmPromptResult`、`ReadlineSession`、`ReadlineSessionOptions`

## 设计要点

- 声明 `"sideEffects": false`, 确保构建期按需 Tree-Shaking (仅引用列宽或色彩原语的 CLI 不会打包旋转器与交互会话代码)。
- 核心算法 (`width.ts`、`color-core.ts`、`spinner-core.ts`) 不做任何宿主 I/O, 保持纯函数确定性, 便于单测复现与跨平台一致性。
