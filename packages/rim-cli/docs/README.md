# rim-cli (CLI 薄壳包) 文档

> 文档类型: CLI 薄壳包文档入口 (两级分层规则见 [文档分层协议](../../../docs/designs/docs-layering.md))

`@iyowei/rim-cli` 是 `@iyowei/rim` 站点体检与门禁引擎的命令行薄壳包, 提供 `rim` 命令。核心引擎设计、桥接协议与产品 ADR 见主包 [rim 文档入口](../../rim/docs/README.md); 安装与快速上手见 [包 README](../README.md) / [中文 README](../README.zh-CN.md)。

## 包内文档

- [CLI 命令面与输出契约](designs/cli-surface.md): 子命令、选项、退出码 (`0`/`1`/`130`) 与统一 `{ ok: true }` / `{ ok: false }` JSON 信封

## 关联入口

- 主包 (核心设计与产品 ADR `0033-0036`): [packages/rim/docs/README.md](../../rim/docs/README.md)
- 仓库级: [仓库文档索引](../../../docs/README.md) / [跨 CLI 契约 ADR 0028](../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md)
