# 包分类与发布协议 (Package Classification)

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [集合仓定位](collection-positioning.md)

## 三类包

本仓每个包都恰好属于下面三类之一 (全部由 `package.json` 确定性字段推导, 无人工维护分类表):

| 类别           | 判定依据 (确定性字段)                                                                       | 发布              | 例子                                                                                |
| -------------- | ------------------------------------------------------------------------------------------- | ----------------- | ----------------------------------------------------------------------------------- |
| **CLI 工具**   | `package.json` 有 `bin` 字段                                                                | 非 private 发 npm | `create-clis` / `@iyowei/codd-cli` / `@iyowei/sweep-cli`                            |
| **公开库**     | 没有 `bin`, 且非 `"private": true` (或暂标 `private: true` 且无 `"clisRole": "shared-lib"`) | 发 npm            | `@iyowei/codd` / `@iyowei/sweep`                                                    |
| **仓内私有库** | 没有 `bin`, 自身标 `"private": true` 且显式声明 `"clisRole": "shared-lib"`                  | 不发 npm          | `@iyowei/cli-updater` / `@iyowei/cli-i18n` / `@iyowei/cli-tty` / `@iyowei/db-state` |

> **待首发隔离与共享私库消歧边界**:
>
> 1. 任何准备未来发往 npm 但尚未首发的包 (无论是带 `bin` 的 CLI 还是不带 `bin` 的 API 主包) 均通过 npm 原生字段 `"private": true` 隔离于 `multi-semantic-release` (`ignorePrivate` 默认开启) 与 `scripts/npm-trust-guard.ts` 之外; 首发时移除 `"private": true` 并按[开发指南](../development.md)「发布」章完成起步发布、Trusted Publisher 登记与自动链首发 (勿给起步版本补 tag)。
> 2. 永不对外发布的**仓内共享私有库**除 `"private": true` 外, 必须在自身 `package.json` 显式声明 `"clisRole": "shared-lib"`: `scripts/lib/workspace.ts` (`resolveProductPairs`) 与 `scripts/lint-dependency-direction.ts` 据此将其与「暂标 `private: true` 且被配对 CLI 依赖的待首发产品 API 主包」精确区分 (即使共享私库当前仅被 1 个 CLI 引用亦不会误判为产品主包)。

## 按需双包与既有双包工具范式 (ADR 0010 / ADR 0019)

集合内既有面向日常研发的六套独立 CLI 工具 (`sweep` / `codd` / `fan` / `wake` / `rim` / `doze`) 保留对称双包拆分 (`@iyowei/<name>` 可编程 API 主包 + `@iyowei/<name>-cli` CLI 薄壳包), 便于后续构建更高层集成工具或脚本时直接按 API 组合复用:

1. **主包 / 可编程 API 包 (`@iyowei/<name>`, 无 `bin`)**: 承载全部核心业务逻辑、模板资产、类型声明 (`dist/index.js` + `dist/index.d.ts`, `sideEffects: false`) 及全套产品文档 (`packages/<name>/docs/`);
2. **从包 / CLI 薄壳包 (`@iyowei/<name>-cli`, 有 `bin`)**: 只负责命令行参数解析、交互向导、终端渲染与从单一生成器产出的启动器 (`bin/*`, 经 `scripts/generate-launchers.ts` 统一下发并由 `lint:cli` 校验, 严禁手工复制), 通过 `devDependencies` 精确依赖对应 API 包并在构建期打成单文件产物 (`dist/cli.js`), 常规工具保持零外部运行时依赖 (个别需内置重型引擎的工具如 `@iyowei/rim-cli` 经 `dependencies` 显式锁定 `lighthouse` 与 `axe-core` 并排除于单文件打包)。

后续新增工具按需选择单包或双包形态: 若明确只需要独立 CLI 发行 (`bin` + 自含核心) 可保持单包 (与 `create-clis` 相同), 需要对外提供独立可编程 API 时再拆成对称双包。**单/双包形态一律由维护者显式选定, 绝不由规则或字段自动判定。**

## 各类包的工程要求

| 要求                                              | CLI 工具                       | 公开库                         | 仓内私有库 |
| ------------------------------------------------- | ------------------------------ | ------------------------------ | ---------- |
| 双语 README (英文为主, 禁逃逸外链)                | 必须                           | 必须                           | 按需       |
| 发布自证闸门 (`verify:release`)                   | 必须 (非 private / 待首发皆备) | 必须 (非 private / 待首发皆备) | 不需要     |
| 启动器隔离 (`bin/bunfig.toml`)                    | 必须                           | 不适用                         | 不适用     |
| 契约测试 + 双运行时测试                           | 必须                           | 必须                           | 必须       |
| 通用闸门 (引用 / 示例 / 依赖方向 / 跨平台 / 卫生) | 仓库统一跑, 不用按包配置       |                                |            |

上述分类与通用闸门管辖 `packages/*` 内的全部工作区包; [packages/create-clis/scripts/template-manifest.ts](../../packages/create-clis/scripts/template-manifest.ts) 采用纯白名单制仅纳入新建骨架所需的最小核心文件 (机制见 [模板快照机制](scaffold-template-snapshot.md))。

## 新增一个工具的最低门槛

1. 直接执行 `bun run new:tool <name>` (按需附加 `--single` / `--macos-only` / `--desc-zh` / `--desc-en`): 自动生成双包或单包骨架、`tsconfig.json` `paths` 映射、`tools.manifest.json` 登记、全套 `bin/*` 启动器 (`scripts/generate-launchers.ts`)、单包/根安装器同步 (`scripts/sync-tools.ts`), 并自动追加根中英文 README 包条目及运行 `bun fmt`, 实现零手工跨仓复制;
2. 依赖方向满足[依赖方向纪律](dependency-direction.md) (由 `scripts/lint-dependency-direction.ts` 物理校验), CLI 契约与英文零 CJK 门禁由 `scripts/lint-cli-contracts.ts` 自动把关, 工具清单与安装器漂移由 `lint:tools` 自动把关;
3. 未首发前保持 `package.json` 中的 `"private": true` 隔离;
4. 补齐 [docs/README.md](../README.md) 产品文档入口及根中英文 README 待首发说明。

## 修订记录

| 日期       | 修订                                                                                                                                                                      |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 三类包字段判定、工程要求与入仓门槛                                                                                                                                  |
| 2026-10-01 | 改判据: 包隔离字段改为 npm 原生 `"private": true`                                                                                                                         |
| 2026-11-19 | 确立默认双包工具范式 (API 主包 + CLI 薄壳包), 泛化待首发包边界, 去除对特定产品的反向外链耦合                                                                              |
| 2026-11-20 | 同步 `@iyowei/sweep` / `@iyowei/sweep-cli` 命名与待首发 `private: true` 隔离状态                                                                                          |
| 2026-11-21 | 移除已发布的 `@iyowei/codd` / `@iyowei/codd-cli` 待首发标注, 纠正「补打首发 tag」过时表述并补齐覆盖台账闸门                                                               |
| 2026-12-01 | 移除 `@iyowei/sweep` / `@iyowei/sweep-cli` 待首发 `private: true` 标注, 准备首次公开发布                                                                                  |
| 2026-12-03 | 「仓内私有库」例子补齐 `@iyowei/cli-i18n` 与 `@iyowei/cli-tty`, 明确脚手架纯白名单模板隔离边界                                                                            |
| 2026-12-03 | 收敛为「既有四套保留双包 + 新增按维护者显式选择决定单/双包」策略, 并注明 CLI 启动器须由单一生成器产出                                                                     |
| 2026-12-04 | 引入 `tools.manifest.json`、`sync:tools` 与 `new:tool` 零摩擦新增流, 外迁通用研发技能 (见 [ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md))  |
| 2026-12-06 | 同步现行六套双包 (`sweep`/`codd`/`fan`/`wake`/`rim`/`doze`)、补充 `@iyowei/rim-cli` 运行期外部依赖口径及 `new:tool` 自动同步根 README 行为                                |
| 2026-12-08 | 「仓内私有库」例子补齐 `@iyowei/db-state` (服务 `codd` 与 `redd` 无敏伴生状态与全局索引底座, 见 [ADR 0041](../adrs/0041-non-sensitive-db-state-and-split-credentials.md)) |
