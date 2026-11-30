# `@iyowei/tty-spinner`

> 零依赖 TTY Braille 进度旋转控制器、流光文本渲染器与耗时格式化原语库 (`sideEffects: false`, 纯渲染核与可注入定时器/输出流控制器物理分离)。

## 分层架构

- **纯渲染核 (`core.ts`, 零宿主 I/O)**:
  - `BRAILLE_SPINNER_FRAMES` / `DEFAULT_SPINNER_INTERVAL_MS` / `CLEAR_LINE_SEQ`: 统一 80ms 点阵帧序列与清行控制序列。
  - `spinnerFrameAt(step, frames?)` / `formatElapsedMs(elapsedMs)`: 确定性帧索引映射与耗时格式化 (`>= 100ms` 显示一位小数秒)。
  - `renderShimmerText(text, step, enabled, palette?)`: 按终端可见列宽推进光斑中心, 仅用标准 ANSI SGR, `enabled=false` 时零 ANSI 透出。
  - `formatSpinnerLine(input)`: 将动作文本与辅助细节按终端列宽安全裁剪并拼装单行进度帧。
- **TTY 控制器 (`controller.ts`, 全依赖可注入)**:
  - `createTtySpinner(options)`: 支持 `start` / `setText` / `refresh` / `suspend` / `resume` / `stop` 完整生命周期; `enabled=false` 恒零字节输出, `stop()` 幂等清行并释放定时器 (`unref?.()` 防阻塞退出)。
