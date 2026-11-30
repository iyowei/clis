# `@iyowei/tty-color`

> 零依赖终端色彩能力探测、TTY / `NO_COLOR` / `TERM=dumb` 降级与 ANSI SGR 样式适配器 (`sideEffects: false`, 纯计算核与宿主环境探测物理分离)。

## 分层架构

- **纯核 (`core.ts`, 零宿主 I/O)**:
  - `isColorAllowedByEnv(env)` / `resolveColorChannels(env, tty)`: 按 `NO_COLOR`、`TERM=dumb` 与双通道 TTY 状态决定着色开关。
  - `isTrueColorEnv(env)` / `isLightBackgroundEnv(env, explicitTheme?)`: 判定 24-bit TrueColor 与浅色终端背景 (`COLORFGBG` 或显式明暗覆盖)。
  - `paintSgr(text, sgr, enabled)` / `paintFg(pair, text, enabled, trueColor, bold?)` / `paintFgOnBg(...)`: 施加标准 SGR、24-bit RGB 或 256 色降级样式, `enabled=false` 时零 ANSI 透出。
- **宿主探测适配 (`detect.ts`)**:
  - `detectColorChannels(env?, tty?)` / `supportsStreamColor(stream, env?)` / `supportsTrueColor(env?)` / `detectLightTerminal(options?)`: 读取当前进程环境变量与流 TTY 状态并委派给纯核计算。
