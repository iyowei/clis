# `taut` 系统架构、三支柱边界与第三方优先探针协议

> 文档类型: 产品级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [taut 产品文档入口](../README.md) / [集合仓定位](../../../../docs/designs/collection-positioning.md)
> 关联决策: [ADR 0052](../adrs/0052-taut-third-party-first-checkup-cli.md)

## 1. 定位与「体检三支柱」边界

`iyowei/clis` 仓内的确定性体检工具按关注面正交划分为三支柱, 互不重叠:

| 工具       | 管辖域                   | 典型检查项                                                                                       | 不管什么                                         |
| ---------- | ------------------------ | ------------------------------------------------------------------------------------------------ | ------------------------------------------------ |
| **`rim`**  | 外部黑盒站点外缘         | HTTP/TLS/CSP3/Lighthouse/axe/站点压测                                                            | 仓内源码、内存与本地二进制                       |
| **`rig`**  | 服务端工程与容器就绪     | Containerfile/Compose/12-Factor/优雅停机                                                         | 代码级死码、拷贝流量、内存泄漏                   |
| **`taut`** | **源码内功与运行态卫生** | **0 死代码、0 冗余包与特性、废弃 API、0 拷贝热边界、产物新鲜度与链接纯净、运行态稳态 (Phase 2)** | 不自动改业务代码, 不越界做外缘站点或容器编排检查 |

`taut` 对人类与 AI Agent 暴露同一套确定性命令面、退出码与 `--json` 信封, 避免在不同 Agent 提示词中重复维护零散扫描脚本。

## 2. 技术栈画像与第三方工具优先编排

`detectStacks()` 依据目标目录特征自动识别 `rust`、`ts-bun`、`ts-node`、`swift` 与 `macos-native` 五类技术栈; `diagnoseTaut()` (`taut doctor`) 按已命中栈探测第三方工具版本并给出单行安装建议。

核心铁律: **能用成熟第三方工具解决的检查, 绝不自研重造**; 缺失工具时如实标注 `skipped` 与 `installHint`, 在 `--strict` 模式下返回退出码 `3`, 严禁静默算绿。

| 维度             | 阶段    | 优先编排的第三方工具                                                                                                                                                                                                                    | 盲区补位薄探针 (仅在无第三方覆盖时启用)                                                                                                                                                                                                                                    |
| ---------------- | ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **`dead`**       | Phase 1 | TS/JS: `knip --reporter json`、`oxlint --format json`; Rust: `cargo-machete --with-metadata`、`cargo clippy --all-targets --message-format=json` (`dead_code` / `unused_imports` / `deprecated`); Swift: `periphery scan --format json` | `taut-static-features`: 扫描 `Cargo.toml` 中符号命名 feature 列表 (`objc2-*` / `windows*` 的 `NS*`/`CG*`/`Win32_*`) 零源码引用项, 以及重型多编解码 crate (如 `image`) 未设 `default-features = false` 时的隐式全量编解码膨胀                                               |
| **`copy`**       | Phase 1 | 无成熟跨语言 linter 覆盖此盲区                                                                                                                                                                                                          | `taut-static-copy`: 检出 CoreAnimation `removeFromSuperlayer()` 前未 `setContents(None)`、热渲染/轮询函数内 `serde_json` 编解码、循环内图像缓冲 `.to_vec()`、macOS 原生目标下无条件引入 `xcap`/`arboard`/`fontdue`、TS 循环内 `.slice()` 与 `JSON.parse(JSON.stringify())` |
| **`artifact`**   | Phase 1 | macOS `lipo -info`、`otool -L` (`@rpath/libswift*` 与 `/System/Library/*`、`/usr/lib/*` 放行)                                                                                                                                           | `taut-artifact-stat`: 校验 `target/release/<bin>` `mtime >= 最新源码` (根除陈旧产物验收陷阱)、`~/.local/bin/<bin>` 软链漂移与基线 `--diff` 体积变化                                                                                                                        |
| **`mem` / `gc`** | Phase 2 | `cargo-geiger`、`cargo-deny`、macOS `footprint` / `leaks`、Node `--expose-gc` / `Bun.gc()`                                                                                                                                              | 运行态多轮稳态斜率与热窗口 0 GC 停顿微探针 (`--runtime`)                                                                                                                                                                                                                   |

## 3. 废弃 API、未引用特性与豁免协议

1. **废弃 API 捕获 (第三方优先)**:
   - Rust 侧在 `cargo clippy` 显式附加 `-W deprecated`, 将 `code.code == "deprecated"` 归类为 `dead/rust-deprecated`;
   - TS/JS 侧从 `oxlint --format json` 捕获含 `deprecated` 规则码的诊断并归类为 `dead/ts-deprecated`。
2. **未引用 Cargo feature 与默认特性膨胀 (`taut-static-features`)**:
   - 仅针对显式符号命名特性 (`NS*`/`CG*`/`CF*`/`CA*`/`MTL*`/`VN*`/`AX*`/`WK*`/`Win32_*`) 做跨文件词边界匹配, 规避通用开关名 (如 `std`/`alloc`/`derive`) 误报;
   - 对 `image` 等重型多编解码 crate 检查是否遗漏 `default-features = false` 且源码仅涉及 `<= 1` 种编解码器。
3. **行内豁免机制 (防误报)**:
   - 源码支持同行或上一行 `// taut-ignore` / `// taut-ignore: <rule-id>`; `Cargo.toml` 支持 `# taut-ignore` / `# taut-ignore: <rule-id>`。

## 4. 基线 `--diff`、安全稳态不变量与退出码契约

- **`--diff <baseline.json>`**: 对比当前报告与历史 JSON 基线, 精确输出 `addedFindings`、`resolvedFindings` 与 `artifactSizeDeltas` (字节增减)。
- **安全与稳态防线**:
  - **有界读取防 DoS**: `computeBaselineDiff()` (`gate.ts`) 强制校验基线文件体积 `<= MAX_BASELINE_BYTES` (`16 MiB`); `safeReadText()` (`detect.ts`) 对源码与清单单文件读取默认设 `DEFAULT_MAX_TEXT_BYTES` (`4 MiB`) 上限, `walkProjectFiles()` 默认跳过符号链接防逃逸;
  - **TOCTOU 安全产物探测**: `runArtifactProbe()` (`probe-artifact.ts`) 对 `releasePath` 直接以 `try/catch` 包裹 `statSync(releasePath)` 替代先 `existsSync` 后 `statSync` 的竞态检查, 并通过 `safeRealpath()` 核验 `~/.local/bin/<bin>` 软链漂移;
  - **参数规范化与防旗标注入**: `runDeadProbe()` (`probe-dead.ts`) 与 `runArtifactProbe()` (`probe-artifact.ts`) 均先 `resolve(params.targetDir)` 规范化目录, 对外调工具以 argv 数组直传并在位置参数前加 `--` 隔离 (如 `cargo-machete --with-metadata -- <targetDir>`), 杜绝 `-` 开头路径触发旗标注入;
  - **全仓自举基线**: `packages/snap` (`--only copy,artifact`)、`packages/taut` (`--strict`) 与 `packages/taut-cli` (`--strict`) 三包均已纳入零告警自举验证 (`0` findings)。
- **退出码**: `0` 通过; `1` 存在错误 (或 `--strict` 下存在警告); `2` 参数或用法错误; `3` `--strict` 下存在缺失的必需第三方工具; `130` `SIGINT` 中断。

## 5. 修订记录

| 日期       | 修订                                                                                                                                                               |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 2026-12-18 | 初稿: 落地 Phase 1 MVP (`detectStacks`、`doctor`、`dead` 含 `deprecated` 与未引用 feature、`copy`、`artifact` 与 `--diff`), 确立 `rim` × `rig` × `taut` 三支柱边界 |
| 2026-12-18 | 补充安全与稳态不变量 (`MAX_BASELINE_BYTES` `16 MiB`、`safeReadText` `4 MiB`、`try/catch` `statSync`、`resolve()` 与 `--` 旗标隔离) 及三包零告警自举基线            |
