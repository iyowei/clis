# 仓库级架构决策记录索引

本表列出**仓库级工程与治理 ADR** (`docs/adrs/` 下的记录)。

> 分层说明 (见 [ADR 0019](0019-two-tier-package-owned-docs.md) 与 [文档分层协议](../designs/docs-layering.md)):
>
> - 全仓共用一套四位递增编号, 跨级唯一、永不重编 (由 `scripts/lint-doc-references.ts` 自动检查存在性与防重号);
> - 产品与包级 ADR 随各自产品主包内聚存放, 分别由各主包 `docs/README.md` 索引:
>   - `sweep` 产品 ADR (`0001-0004`, `0007-0008`, `0021-0024`): 见 [packages/sweep/docs/README.md](../../packages/sweep/docs/README.md) (目录 [packages/sweep/docs/adrs/](../../packages/sweep/docs/adrs/))
>   - `codd` 产品 ADR (`0012-0018`): 见 [packages/codd/docs/README.md](../../packages/codd/docs/README.md) (目录 [packages/codd/docs/adrs/](../../packages/codd/docs/adrs/))
>   - `wake` 产品 ADR (`0025`): 见 [packages/wake/docs/README.md](../../packages/wake/docs/README.md) (目录 [packages/wake/docs/adrs/](../../packages/wake/docs/adrs/))
>   - `fan` 产品 ADR (`0026`): 见 [packages/fan/docs/README.md](../../packages/fan/docs/README.md) (目录 [packages/fan/docs/adrs/](../../packages/fan/docs/adrs/))
>   - `cli-updater` 包级 ADR (`0027`): 见 [packages/cli-updater/docs/README.md](../../packages/cli-updater/docs/README.md) (目录 [packages/cli-updater/docs/adrs/](../../packages/cli-updater/docs/adrs/))
>   - `rim` 产品 ADR (`0033-0036`): 见 [packages/rim/docs/README.md](../../packages/rim/docs/README.md) (目录 [packages/rim/docs/adrs/](../../packages/rim/docs/adrs/))
>   - `doze` 产品 ADR (`0037`): 见 [packages/doze/docs/README.md](../../packages/doze/docs/README.md) (目录 [packages/doze/docs/adrs/](../../packages/doze/docs/adrs/))
>   - `redd` 产品 ADR (`0038-0040`): 见 [packages/redd/docs/README.md](../../packages/redd/docs/README.md) (目录 [packages/redd/docs/adrs/](../../packages/redd/docs/adrs/))
>   - `snap` 产品 ADR (`0043-0051`, `0053-0054`): 见 [packages/snap/docs/README.md](../../packages/snap/docs/README.md) (目录 [packages/snap/docs/adrs/](../../packages/snap/docs/adrs/))
>   - `taut` 产品 ADR (`0052`): 见 [packages/taut/docs/README.md](../../packages/taut/docs/README.md) (目录 [packages/taut/docs/adrs/](../../packages/taut/docs/adrs/))
>   - `m3f` 产品 ADR (`0055-0057`): 见 [packages/m3f/docs/README.md](../../packages/m3f/docs/README.md) (目录 [packages/m3f/docs/adrs/](../../packages/m3f/docs/adrs/))

| 编号                                                                 | 标题                                                           | 状态   | 日期       |
| -------------------------------------------------------------------- | -------------------------------------------------------------- | ------ | ---------- |
| [0005](0005-engineering-gates-and-hooks.md)                          | 工程闸门与提交钩子                                             | 已接受 | 2026-09-23 |
| [0006](0006-dual-runtime-bun-first.md)                               | 双运行时支持与 Bun 优先的 API 策略                             | 已接受 | 2026-09-23 |
| [0009](0009-npm-distribution-form.md)                                | npm 分发形态                                                   | 已接受 | 2026-09-23 |
| [0010](0010-dual-package-monorepo.md)                                | 双包 monorepo 结构与可编程 API                                 | 已接受 | 2026-09-29 |
| [0011](0011-docs-and-adr-layering.md)                                | 文档与 ADR 的仓库级 / 包级两级分层                             | 已取代 | 2026-09-30 |
| [0019](0019-two-tier-package-owned-docs.md)                          | 回归极简两级文档分层与默认双包工具范式                         | 已接受 | 2026-11-19 |
| [0020](0020-bun-native-fmt-and-typecheck.md)                         | 采用 Bun 原生格式化与类型检查并明确工具链保留边界              | 已接受 | 2026-11-20 |
| [0028](0028-cross-cli-contract-and-json-envelope.md)                 | 统一跨 CLI 公共契约与分级 JSON 输出信封                        | 已接受 | 2026-12-03 |
| [0029](0029-unified-installer-and-homebrew-distribution.md)          | 零前置一键安装与轻量 Homebrew 分发策略                         | 已接受 | 2026-12-03 |
| [0030](0030-cli-updater-single-bundle-and-explicit-boundaries.md)    | cli-updater 维持单文件内联与仓级边界收敛                       | 已接受 | 2026-12-04 |
| [0031](0031-native-library-locale-and-sigint-contract.md)            | API 主包原生双语下沉与跨 CLI 的 SIGINT 分流契约                | 已接受 | 2026-12-04 |
| [0032](0032-os-restricted-publishing-and-win32-delayed-uninstall.md) | OS 专属包平台物理拒装与 Windows 独立版延迟自卸载               | 已接受 | 2026-12-04 |
| [0041](0041-non-sensitive-db-state-and-split-credentials.md)         | 数据库部署工具无敏伴生状态、凭据物理拆分与共享状态底座         | 已接受 | 2026-12-08 |
| [0042](0042-rust-workspace-and-native-cli-ecosystem.md)              | 复用 `packages/*` 目录接纳 Rust Workspace 以承载零常驻原生 CLI | 已接受 | 2026-12-18 |
