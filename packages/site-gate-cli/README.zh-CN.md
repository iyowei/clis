# `@iyowei/site-gate-cli`

[English](https://github.com/iyowei/clis/blob/main/packages/site-gate-cli/README.md) | **中文**

Bun 第一优先的站点质量门禁命令行工具 (`site-gate`, 支持 Node.js `>= 22.18.0` 平滑回退)。随包内置精确锁定版可编程 Lighthouse (`13.7.0`), 无需单独全局安装 `lighthouse`, 开箱自带默认预压缩静态服务桥接、进程内模块/命令桥接、HTTP 安全头探测、原生 Chrome CDP 冒烟/声明式 E2E 与 `--strict` 防假绿 CI 门禁。

## 快速上手

```sh
# 零配置自动发现 site-gate.config.json 或本地 dist/web / dist 目录并执行全量门禁
site-gate

# CI 严格门禁模式 (拦截分数不达标、主线程长任务、意外 SKIP 或空跑)
site-gate --strict

# 直接审计线上域名或已运行的本地服务
site-gate https://example.com --preset mobile --no-report

# 仅执行原生 Chrome CDP 运行时冒烟与声明式 E2E 步骤
site-gate --only smoke --strict

# 只读体检运行时、内置 Lighthouse、本机 Chrome 与默认桥接
site-gate doctor --json

# 非交互生成起步 site-gate.config.json
site-gate init --yes
```

## 语言旗标与 JSON 契约

- 语言参数唯一锁定 `--lang <system|en|zh>` (明确拒绝历史 `--locale` 参数)。
- 全部命令支持 `--json`, 输出统一 `{ ok: true, ... }` / `{ ok: false, error: { code, message } }` 结构化信封。

## 文档

- CLI 命令面与输出契约: [packages/site-gate-cli/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli/docs/README.md)
- 可编程 API 与架构决策 (ADR 0033-0034): [`@iyowei/site-gate`](https://github.com/iyowei/clis/tree/main/packages/site-gate#readme)
