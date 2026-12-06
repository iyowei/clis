# `@iyowei/site-gate-cli`

[English](https://github.com/iyowei/clis/blob/main/packages/site-gate-cli/README.md) | **中文**

面向个人站长、独立开发者与 AI Agent 的全链路黑盒站点体检与上线门禁 CLI (`site-gate`, Bun 第一优先, 支持 Node.js `>= 22.18.0` 回退)。开箱即用内置可编程 Lighthouse (`13.7.0`)、随包 `axe-core` (`4.14.1`)、原生 `node:tls` 体检、原生 `node:http2` 多路复用压测与全量 SSRF 链接/锚点扫描, 无需用户额外安装任何外部工具。

## 快速上手

```sh
# 零配置自动发现 .site-gate.json 或本地构建目录并运行默认 ci 门禁
site-gate

# CI 严格门禁模式 (proto + sec + perf, 拦截分数不达标、长任务与意外 SKIP)
site-gate --preset ci --strict

# 零浏览器极速体检公网协议、压缩、安全头并保存/对比基线
site-gate https://example.com --preset quick --save-baseline --diff

# 单端设备审计并跳过 Lighthouse 报告落盘
site-gate https://example.com --device mobile --no-report

# 仅执行 CDP 运行时冒烟、死链与页内锚点质量检查
site-gate --only quality --strict

# 只读探测运行时、内置 Lighthouse、本机 Chrome 与全部可选外部适配器
site-gate doctor --json

# 查看按域名存档的历史水位线
site-gate baseline list --json

# 非交互生成起步 .site-gate.json
site-gate init --yes
```

## 语言旗标与 JSON 契约

- 语言参数唯一锁定 `--lang <system|en|zh>` (明确拒绝历史 `--locale` 参数)。
- 全部命令支持 `--json`, 输出统一 `{ ok: true, ... }` / `{ ok: false, error: { code, message } }` 结构化信封。

## 文档

- CLI 命令面与输出契约: [packages/site-gate-cli/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli/docs/README.md)
- 可编程 API 与架构决策 (ADR 0033-0036): [`@iyowei/site-gate`](https://github.com/iyowei/clis/tree/main/packages/site-gate#readme)
