# 设计文档索引 (按推荐阅读顺序)

> 本索引收录**仓库级设计** (集合仓治理与脚手架机制, 与具体业务产品无关)。各工具产品的设计文档与产品 ADR 全部内聚在各自产品主包的 `packages/<pkg>/docs/` 下 (入口见 [工程技术文档总索引](../README.md)); 分层规则见 [文档分层协议](docs-layering.md) 与 [ADR 0019](../adrs/0019-two-tier-package-owned-docs.md)。

## 仓库级设计 (集合仓治理与脚手架)

> 阅读顺序: 定位 → 治理协议 → 能力与生成器 → 分发与跨平台防线 → 落地与台账。

| 顺序 | 文档                                                                     | 一句话                                                                                                                                                                                                             |
| ---- | ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1    | [集合仓定位](collection-positioning.md)                                  | 仓库是什么: 三层身份、单源与生成物、默认双包范式、成功标准与边界 (先读)                                                                                                                                            |
| 2    | [包分类与发布协议](package-classification.md)                            | 治理: 三类包 (工具 / 公开库 / 私有库) 的确定性字段判据、默认双包范式与入仓门槛                                                                                                                                     |
| 3    | [依赖方向纪律](dependency-direction.md)                                  | 治理: 包间依赖的允许 / 禁止矩阵、理由与物理闸门 (`scripts/lint-dependency-direction.ts`)                                                                                                                           |
| 4    | [文档分层协议](docs-layering.md)                                         | 治理: 极简两级文档结构 (仓库根纯治理 + 主包自包含 / 按需建包级 docs), 见 [ADR 0019](../adrs/0019-two-tier-package-owned-docs.md)                                                                                   |
| 5    | [能力分档](capability-tiers.md)                                          | 能力: 核心 / 标准两档、裁剪点约定与档位策略                                                                                                                                                                        |
| 6    | [生成器包](scaffold-package.md)                                          | 脚手架: 生成器的定位、命名与分发、两个构建产物、质量闭环与边界                                                                                                                                                     |
| 7    | [模板快照机制](scaffold-template-snapshot.md)                            | 脚手架: 模板即本仓骨架的泛化快照 (纯白名单三类处置 / 词汇表 / 零泄漏自检)                                                                                                                                          |
| 8    | [生成器契约](scaffold-contract.md)                                       | 脚手架: 命令形态、五变量、两档裁剪、生成流程与失败处理                                                                                                                                                             |
| 9    | [工具清单与启动器单源流水线](tool-registry-and-launcher-pipeline.md)     | 流水线: `tools.manifest.json` 单源元数据、`sync:tools` 安装器同步、全仓 CLI 启动器单源模板与 `new:tool` ([ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md))                            |
| 10   | [跨平台统一安装器](unified-installer.md)                                 | 分发: 无前置三端一键脚本、共享隔离 Bun、防劫持垫片与卸载回收 ([ADR 0029](../adrs/0029-unified-installer-and-homebrew-distribution.md))                                                                             |
| 11   | [Homebrew Tap 分发管线](homebrew-tap-pipeline.md)                        | 分发: `npm tarball` + `depends_on "bun"` 自动准入发现、CDN 缓存穿透与 Tap 同步 ([ADR 0029](../adrs/0029-unified-installer-and-homebrew-distribution.md))                                                           |
| 12   | [跨平台 CI 防线与远端真机预演](cross-platform-ci-and-remote-precheck.md) | 工程防线: 14 条跨平台静态红线、锁文件与 OIDC 预检、单源 CI 三路分工、隔离 `HOME` 诱饵与 `ci:remote`                                                                                                                |
| 13   | [重定位执行与验证](collection-relocation.md)                             | 落地归档: 三阶段重定位计划与发布链零受损验证清单                                                                                                                                                                   |
| 14   | [技术债登记](tech-debt.md)                                               | 台账: 未偿债与偿付纪律 (编号与状态见文档内表格)                                                                                                                                                                    |
| 15   | [`codd` 与 `redd` 状态凭据减负设计](db-state-and-credential-redesign.md) | 已落地 ([ADR 0041](../adrs/0041-non-sensitive-db-state-and-split-credentials.md)): 共享无敏锁 (`*.lock.json`)、全局 XDG 索引、`.env`/`.env.secrets` 拆分与服务优先命名                                             |
| 16   | [Rust Workspace 治理与原生 CLI 工程标准](rust-workspace-governance.md)   | 仓级治理 ([ADR 0042](../adrs/0042-rust-workspace-and-native-cli-ecosystem.md)): 复用 `packages/*` 容纳 Rust 包、Crate 分类与依赖方向、跨 CLI 契约对齐、门禁接入、三端原生分发蓝图与原生 CLI 性能/内存/安全交付基线 |
