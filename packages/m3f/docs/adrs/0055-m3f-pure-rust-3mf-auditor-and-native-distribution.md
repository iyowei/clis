# ADR 0055: `m3f` 纯 Rust 3MF 体检官、去 `lib3mf` 化与跨平台原生分发

- 状态: 已接受
- 日期: 2026-12-22
- 相关记录: [ADR 0028](../../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md), [ADR 0029](../../../../docs/adrs/0029-unified-installer-and-homebrew-distribution.md), [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md), [ADR 0042](../../../../docs/adrs/0042-rust-workspace-and-native-cli-ecosystem.md)

## 1. 背景

硬件工程仓 `solidware` 沉淀了涵盖 34 大门禁家族 (163 条门禁码)、完整 FDM 材料热流变与多变层高物理方程栈、网格几何拓扑扫描、Track 1/Track 2 双轨预检与 Bambu Studio Stage-2 实切 G-code 审计的确定性体检工程. 原实现分散在 ~32.7k 行 Python 与 ~5.5k 行 PyO3 Rust 核中, 启动慢、强绑定 Python/uv 与 C++ `lib3mf` 动态库, 无法以独立单二进制跨 macOS / Linux / Windows 分发.

## 2. 决策

1. **命名锁定 `m3f`**: 因数字开头名称 `3mf` 在 Cargo 包名、Ruby Homebrew Formula 类名与 POSIX 环境变量前缀 (`3MF_LANG`) 中均存在硬语法阻断, 主二进制、Cargo Crate、目录 `packages/m3f`、Homebrew Formula (`class M3f < Formula`) 与环境变量前缀 (`M3F_*`) 统一锁定为 `m3f`.
2. **100% 纯 Rust 与零 `unsafe` / 零 `lib3mf`**: 纳入 `clis` 根 Cargo workspace (`packages/m3f`), 顶层 `#![forbid(unsafe_code)]`, 以纯 Rust 3MF Core 1.3 + Production + OPC + 网格流形校验引擎彻底替代 C++ `lib3mf` 动态库, 确保静态/几何/物理/预检零外部依赖与零第三方非系统动态库.
3. **Bambu Studio Stage-2 三层闭环依赖声明**: 因 Homebrew 官方禁止 Formula 声明 `depends_on cask:`, 采用:
   - `tools.manifest.json` 扩展 `runtime: "native-binary"` 并在 `homebrew.caveats` 显式指引 `brew install --cask bambu-studio`;
   - 中英文 README 提供分模式依赖表与一键 `Brewfile`;
   - CLI 内置 `m3f doctor [--json]` 探测切片器并在缺失时严格 fail-closed 报错 `SLICER_NOT_FOUND`.
4. **跨平台行为等价**: macOS、Linux、Windows 共享同一份源码与测试套件, 均验证退出码、JSON 信封、路径/换行兼容与真实 `.bambu.3mf` 体检等价.

## 3. 后果

- 正面: 单二进制冷启动 < 15 ms, 静检性能大幅提升, 零 Python/lib3mf 运维负担, 可被 `solidware` 与任意第三方工程直接调用.
- 代价: 需维护 `tools.manifest.json` / `sync-tools.ts` / `homebrew-formula-core.ts` 对 `native-binary` 运行时的原生分发支持, 并在 `solidware` 与 `m3f` 之间通过双面黑盒差分测试持续守护行为等价.
