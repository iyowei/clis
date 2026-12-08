# 集合仓定位 (Collection Positioning)

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 状态: 已落地 (`iyowei/clis` 多工具集合仓, 重定位归档见[重定位执行与验证](collection-relocation.md))

## 定位

本仓是 **iyowei 的 CLI 工具集合仓**。边界就一句话:

> 我自己日常开发用、同时面向 AI Agent 作为确定性执行层的 CLI 工具及其脚手架; 主要用途就是开发与维护人机共用的 CLI, 用 monorepo 方式管理; 每个独立工具默认拆成「可编程 API 主包 + CLI 薄壳包」对称双包; 能让不同 CLI 复用的包也抽离出来, 同样在这个仓库的 `packages/` 下维护。

工具面向人与 AI 共用: 不靠堆砌大段提示词约束每一步, 而是用确定性 CLI 承接文件清理、配置生成、硬件控制与网络唤醒等硬操作, 外配少量薄 Skill 把意图接到命令面, 将大模型推到自然语言操控层 (类似用 AI 强化 Apple `osascript` 的分工); CLI 内部用代码写死安全护栏, 统一支持 `--json` 输出与结构化错误载荷, 人与 Agent 调用同一套命令、参数与退出码, 不额外维护独立于 CLI 的黑盒调用层。

三层身份同仓并存:

1. **工具宿主**: 每个面向人机共用的 CLI 工具及其配套可编程 API 包都属于这个集合 (现行包清单见根 [README](../../README.zh-CN.md));
2. **复用库的家**: 跨工具共享的库抽成独立包, 与工具在同一个仓库里演进 (分类与发布策略见 [包分类与发布协议](package-classification.md));
3. **脚手架本体**: 本仓的工程骨架就是新项目的模板, `create-clis` 作为面向公众的通用 CLI 集合仓脚手架, 直接从骨架快照产出独立的新集合仓 (`npm create clis` / `bun create clis`, 见 [生成器包](scaffold-package.md) 与 [模板快照机制](scaffold-template-snapshot.md))。

## 单源与生成物

本仓是工程骨架的**唯一事实源**。脚手架不维护第二份模板: 模板是「本仓骨架的泛化快照」, 由生成器包的构建步骤产出。仓库改了, 模板就跟着改, 不需要人工同步。

## 命名

- 仓库: `iyowei/clis`;
- 包 scope: `@iyowei/*` (工具与库一律入 scope);
- 生成器包: `create-*` 按 npm / bun `create` 生态惯例采用 unscoped 公开命名 (如 `create-clis`, 免 `@scope/` 解析问题且方便 `npm create clis` / `bun create clis` 直接调用; 已固化为永久命名契约)。

## 成功标准

- 新 CLI 项目一条指令就能生成, 生成物当场通过全部工程闸门;
- 现有可发布包 (如 `@iyowei/codd` / `@iyowei/codd-cli` 与 `create-clis`) 的发布链闭环零回退 (验证清单见[重定位执行与验证](collection-relocation.md));
- 集合新增包有章可循: 分类、依赖方向、发布开关、工程要求都有明文规定 (见[包分类与发布协议](package-classification.md)与[依赖方向纪律](dependency-direction.md))。

## 明确不做

- 不接受与「人机共用 CLI 工具与脚手架」边界无关的项目进仓;
- 不做「多份模板的人工同步机制」(模板是本仓骨架的泛化快照, 不是手工维护的副本);
- 不把通用 AI 研发工作流技能与跨语言转写框架耦合进产品仓 (通用治理技能与转写流水线已归口独立技能库, 本仓聚焦 CLI 产品与仓库级工程门禁);
- 不在冷启动收益未显现时为 `@iyowei/cli-updater` 拆出多 chunk 懒加载产物 (维持单文件零外依分发, 决策与触发重审阈值见 [ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md) 与 [技术债登记](tech-debt.md) `TD-09`);
- 不再维护 CLI 层「正则中文→英文反译表」 (所有领域报错、告警与状态文本由各 API 包源头按 `locale` 原生双语生成, 并由 `lint:cli` 强制校验 `--lang en` 零 CJK 泄漏);
- 不把仓内私有共享库 (`@iyowei/cli-i18n` / `@iyowei/cli-tty` / `@iyowei/cli-updater` / `@iyowei/db-state`) 公开发布到 npm, 始终以 `devDependencies` 在构建期内联进各产物包 (详见 [包分类与发布协议](package-classification.md));
- 不急于为各 CLI 抽象重型共享参数解析框架 (各 CLI 现行零依赖手写解析器轻量且贴合各自子命令语义, 仅在后续新增工具出现明显重复维护痛点时再评估收敛);
- 不对仓内工程治理、设计文档与 ADR 做全量中英双语维护 (面向外部用户与贡献者的根与包级 `README` 及 `CONTRIBUTING*.md` 保持中英双语, 内部工程文档与 ADR 维持中文单源以避免全量双份翻译同步税)。

## 修订记录

| 日期       | 修订                                                                                                                                                                |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 重定位拍板 (仓库名 `iyowei/clis`)、三层身份、成功标准与边界                                                                                                   |
| 2026-11-20 | 同步双包命名 (`@iyowei/sweep` / `@iyowei/sweep-cli`)                                                                                                                |
| 2026-11-21 | 同步发布链闭环示例为现行非 private 可发布包 (`@iyowei/codd` 双包与 `create-clis`)                                                                                   |
| 2026-12-02 | 补全「人机共用、为 AI Agent 提供确定性执行层」定位维度与全仓统一 `--json` 契约, 保持三层身份与明确不做边界不变                                                      |
| 2026-12-03 | 将生成器包 `create-*` unscoped 命名固化为永久发布契约 (对应 `TD-01` 结项归档)                                                                                       |
| 2026-12-04 | 明确 `create-clis` 为面向公众的通用脚手架 (消除原 L29 与 L39 口径冲突), 沉淀 `cli-updater` 不拆包、技能迁出、私有库不公发、暂不抽共享参数框架与内部工程文档单语边界 |
| 2026-12-08 | 将 `@iyowei/db-state` 纳入仓内私有共享库不公发边界 ([ADR 0041](../adrs/0041-non-sensitive-db-state-and-split-credentials.md))                                       |
