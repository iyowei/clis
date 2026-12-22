# m3f 文档索引

本目录收纳 `m3f` (纯 Rust 确定性 3MF 与 FDM 切片体检官) 的包内设计文档、架构决策记录 (ADR) 与源仓迁移对账清单.

## 设计文档

- [m3f 架构与模块分层设计](designs/m3f-architecture.md): 零 `unsafe` 单二进制分层 DAG、分析驱动 3MF 生成器 (`m3f build`)、纯 Rust 3MF 1.3/OPC 互操作内核、FDM 物理栈、34 大门禁家族、有界缓存 TTL 治理与跨平台契约.

## 性能实测档案

- [Apple Silicon macOS 性能实测档案](benchmarks/apple-silicon-macos.md): 原 Python + `lib3mf` vs 纯 Rust `m3f` 初版 (`decb725b`) 与多核批量并行 / `m3f build` 实测对比、峰值 RSS、多核扩展比与可复现脚本.

## 架构决策记录 (ADR)

| 编号                                                                   | 标题                                                              | 状态   | 日期       |
| ---------------------------------------------------------------------- | ----------------------------------------------------------------- | ------ | ---------- |
| [0055](adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md) | `m3f` 纯 Rust 3MF 体检官、去 `lib3mf` 化与跨平台原生分发          | 已接受 | 2026-12-22 |
| [0056](adrs/0056-headless-linux-slicer-container-backend.md)           | Stage-2 无头切片后端选型: OrbStack 优先的官方 Linux 无头容器方案  | 已接受 | 2026-12-22 |
| [0057](adrs/0057-bambu-dual-mode-print-dispatch.md)                    | 双模式零 Bambu Studio 打印直发 (`--mode lan` 与 `--mode connect`) | 已接受 | 2026-12-22 |

## 零遗漏迁移对账账本

- `m3f-parity-checklist.yaml` (同目录机读 YAML): 登记全部 17 个源 Python 模块、9 个源 Rust 核模块、34 大门禁家族 (163 条门禁码)、17 套测试基准、16 份真实生产 `.bambu.3mf` 对撞快照与跨平台真机验收状态.
