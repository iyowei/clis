# site-gate (API 主包) 文档

> 文档类型: 产品级文档入口 (两级分层规则见 [文档分层协议](../../../docs/designs/docs-layering.md))

`@iyowei/site-gate` 是面向本地与线上 Web 站点的 Bun 优先高性能质量门禁可编程 API 主包, 内聚 HTTP/安全头探测、进程内懒加载 programmatic Lighthouse 审计、零外部依赖原生 Chrome CDP 冒烟与声明式 E2E 校验、默认零配置静态服务与可选模块/命令桥接以及 `--strict` 防假绿 `SKIP` 裁定引擎; CLI 薄壳见 [site-gate-cli 文档](../../site-gate-cli/docs/README.md), 用户向用法见 [包 README](../README.md) / [中文 README](../README.zh-CN.md)。

## 包内文档

| 文档                                                                                                                      | 一句话                                                                          |
| ------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| [架构、桥接与 API 面设计](designs/site-gate-architecture.md)                                                              | Bun 优先双运行时底座、默认与可选桥接、并发流水线、安全边界与公开 API            |
| [ADR 0033: 内置可编程 Lighthouse 与 Bun 优先默认桥接](adrs/0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md) | 为何随包声明锁定版 `lighthouse` 懒加载并默认提供零配置静态与 CDP 桥接           |
| [ADR 0034: strict 防假绿 SKIP 策略与 --lang 唯一锁定](adrs/0034-strict-anti-false-green-skip-and-lang-lock.md)            | 为何 `--strict` 将意外 `skip` 与零检查判红并永久锁定 `--lang` 不兼容 `--locale` |

## 关联入口

- 仓库级: [仓库文档索引](../../../docs/README.md) / [设计文档索引](../../../docs/designs/README.md) / [ADR 索引](../../../docs/adrs/README.md)
- CLI 包: [site-gate-cli 文档入口](../../site-gate-cli/docs/README.md) / [CLI 命令面与输出契约](../../site-gate-cli/docs/designs/cli-surface.md)
