# `@iyowei/taut` 产品文档索引

> 文档类型: 产品级文档入口 (主包 / API 包)
> 适用对象: 本仓维护者与 AI Agent
> 配套 CLI 薄壳包文档: [packages/taut-cli/docs/README.md](../../taut-cli/docs/README.md)
> 返回仓库级总索引: [docs/README.md](../../../docs/README.md)

`taut` 是面向人机共用的代码与运行态反向体检门禁, 补齐 `clis` 集合仓「外缘 `rim` × 运维 `rig` × 内功 `taut`」确定性体检三支柱: 以第三方成熟工具为第一优先, 覆盖 0 死代码、0 冗余依赖与特性、废弃 API、0 拷贝热边界、运行态内存/CPU 稳态与发行产物新鲜度/纯净度体检, 并通过统一 `--json` / `--strict` / `--diff` 协议供人类开发者与 AI Agent 闭环消费。

## 设计文档

- [系统架构、三支柱边界与第三方优先探针协议](designs/taut-architecture.md): 定位边界 (`rim` / `rig` / `taut`)、维度演进路线、第三方工具编排矩阵、废弃 API 与未引用 Cargo feature 静态体检规则、运行态 `runtime` 稳态探针协议、退出码与基线 `--diff` 契约。

## 产品架构决策记录 (ADR)

| 编号                                                    | 标题                                                       | 状态   | 日期       |
| ------------------------------------------------------- | ---------------------------------------------------------- | ------ | ---------- |
| [0052](adrs/0052-taut-third-party-first-checkup-cli.md) | `taut` 第三方优先反向体检 CLI、TS/Bun 双包形态与三支柱边界 | 已接受 | 2026-12-18 |

## 用户向入口

- [主包 README (English)](../README.md) / [主包 README (中文)](../README.zh-CN.md)
- [CLI 包 README (English)](../../taut-cli/README.md) / [CLI 包 README (中文)](../../taut-cli/README.zh-CN.md)
