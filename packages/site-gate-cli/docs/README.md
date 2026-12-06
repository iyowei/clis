# site-gate-cli (CLI 薄壳包) 文档

> 文档类型: CLI 薄壳包文档入口 (两级分层规则见 [文档分层协议](../../../docs/designs/docs-layering.md))

`@iyowei/site-gate-cli` 是 `@iyowei/site-gate` 质量门禁引擎的命令行薄壳包, 提供 `site-gate` 命令。核心引擎设计、桥接协议与产品 ADR 见主包 [site-gate 文档入口](../../site-gate/docs/README.md); 安装与快速上手见 [包 README](../README.md) / [中文 README](../README.zh-CN.md)。

## 包内文档

| 文档                                           | 一句话                                                                                 |
| ---------------------------------------------- | -------------------------------------------------------------------------------------- |
| [CLI 命令面与输出契约](designs/cli-surface.md) | 子命令、选项、退出码 (`0`/`1`/`130`) 与统一 `{ ok: true }` / `{ ok: false }` JSON 信封 |

## 关联入口

- 主包 (核心设计与产品 ADR `0033-0034`): [packages/site-gate/docs/README.md](../../site-gate/docs/README.md)
- 仓库级: [仓库文档索引](../../../docs/README.md) / [跨 CLI 契约 ADR 0028](../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md)
