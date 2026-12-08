# redd-cli (CLI 包) 文档

> 文档类型: 包级文档入口 (两级分层规则见 [文档分层协议](../../../docs/designs/docs-layering.md) 与 [ADR 0019](../../../docs/adrs/0019-two-tier-package-owned-docs.md))

`@iyowei/redd-cli` 提供 `redd` 命令。CLI 包是 API 主包 `@iyowei/redd` 的薄壳 (参数解析 -> 交互向导 -> 调 API 生成 -> 终端卡片渲染), 核心公式、校验、模板资产与产品级设计/ADR 均内聚于主包 `@iyowei/redd`。用户向用法见 [包 README](../README.md) / [中文 README](../README.zh-CN.md)。

## 包内文档

| 文档                                       | 一句话                                                                                                         |
| ------------------------------------------ | -------------------------------------------------------------------------------------------------------------- |
| [命令面与交互契约](designs/cli-surface.md) | 对外契约: 命令、旗标、4 步向导、无参探测、退出码、无敏伴生锁 (`<stem>.lock.json`) / 全局索引与双运行时自证规则 |

## 关联入口

- 主包 (产品完整设计、公式与 ADR 0038-0040): [redd 主包文档入口](../../redd/docs/README.md) / [生成器与科学公式详解](../../redd/docs/designs/generator-and-formulas.md);
- 仓库级治理: [仓库文档总索引](../../../docs/README.md) / [设计文档索引](../../../docs/designs/README.md)。
