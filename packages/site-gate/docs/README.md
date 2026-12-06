# site-gate (API 主包) 文档

> 文档类型: 产品级文档入口 (两级分层规则见 [文档分层协议](../../../docs/designs/docs-layering.md))

`@iyowei/site-gate` 是面向个人站长、独立开发者与 AI Agent 的全链路黑盒站点体检与上线门禁可编程 API 主包 (Bun 第一优先 / Node.js `>= 22.18.0` 平滑回退), 内聚五大统一探针 (`proto` / `sec` / `perf` / `quality` / `load`)、进程内懒加载可编程 Lighthouse、原生 Chrome CDP H2/H3 MTU 与冒烟引擎、SSRF IP 钉选客户端、域名历史水位线与自包含 HTML 摘要报告; CLI 薄壳见 [site-gate-cli 文档](../../site-gate-cli/docs/README.md), 用户向用法见 [包 README](../README.md) / [中文 README](../README.zh-CN.md)。

## 包内文档

| 文档                                                                                                                      | 一句话                                                                          |
| ------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| [架构、桥接与 API 面设计](designs/site-gate-architecture.md)                                                              | 五大统一探针架构、Bun 优先桥接、SSRF 钉选安全边界、基线水位线与公开 API         |
| [ADR 0033: 内置可编程 Lighthouse 与 Bun 优先默认桥接](adrs/0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md) | 为何随包声明锁定版 `lighthouse` 懒加载并默认提供零配置静态与 CDP 桥接           |
| [ADR 0034: strict 防假绿 SKIP 策略与 --lang 唯一锁定](adrs/0034-strict-anti-false-green-skip-and-lang-lock.md)            | 为何 `--strict` 将意外 `skip` 与零检查判红并永久锁定 `--lang` 不兼容 `--locale` |
| [ADR 0035: 五大统一探针模型、DNS IP 钉选防 SSRF 与基线水位线契约](adrs/0035-five-probe-unified-model-and-ssrf-pinning.md) | 统一 `ProbeResult`、分离 `--preset`/`--device`、IP 钉选客户端、豁免与基线设计   |
| [ADR 0036: 零额外安装内置/随包全量探针引擎](adrs/0036-zero-extra-install-builtin-probes-and-bundled-axe.md)               | 内置 `node:tls`、`node:http2` 压测、全链扫描与随包 `axe-core` 零额外安装架构    |

## 关联入口

- 仓库级: [仓库文档索引](../../../docs/README.md) / [设计文档索引](../../../docs/designs/README.md) / [ADR 索引](../../../docs/adrs/README.md)
- CLI 包: [site-gate-cli 文档入口](../../site-gate-cli/docs/README.md) / [CLI 命令面与输出契约](../../site-gate-cli/docs/designs/cli-surface.md)
