# 包分类与发布协议 (Package Classification)

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [集合仓定位](collection-positioning.md)

## 三类包

本仓每个包都恰好属于下面三类之一 (全部由 `package.json` 确定性字段推导, 无人工维护分类表):

| 类别           | 判定依据 (确定性字段)                                                                       | 发布              | 例子                                                           |
| -------------- | ------------------------------------------------------------------------------------------- | ----------------- | -------------------------------------------------------------- |
| **CLI 工具**   | `package.json` 有 `bin` 字段                                                                | 非 private 发 npm | `create-clis` / `@iyowei/codd-cli` / `@iyowei/sweep-cli`       |
| **公开库**     | 没有 `bin`, 且非 `"private": true` (或暂标 `private: true` 且无 `"clisRole": "shared-lib"`) | 发 npm            | `@iyowei/codd` / `@iyowei/sweep`                               |
| **仓内私有库** | 没有 `bin`, 自身标 `"private": true` 且显式声明 `"clisRole": "shared-lib"`                  | 不发 npm          | `@iyowei/cli-updater` / `@iyowei/cli-i18n` / `@iyowei/cli-tty` |

> **待首发隔离与共享私库消歧边界**:
>
> 1. 任何准备未来发往 npm 但尚未首发的包 (无论是带 `bin` 的 CLI 还是不带 `bin` 的 API 主包) 均通过 npm 原生字段 `"private": true` 隔离于 `multi-semantic-release` (`ignorePrivate` 默认开启) 与 `scripts/npm-trust-guard.ts` 之外; 首发时移除 `"private": true` 并按[开发指南](../development.md)「发布」章完成起步发布、Trusted Publisher 登记与自动链首发 (勿给起步版本补 tag)。
> 2. 永不对外发布的**仓内共享私有库**除 `"private": true` 外, 必须在自身 `package.json` 显式声明 `"clisRole": "shared-lib"`: `scripts/lib/workspace.ts` (`resolveProductPairs`)、`scripts/lint-dependency-direction.ts` 与 `scripts/conformance/api-harness.ts` 据此将其与「暂标 `private: true` 且被配对 CLI 依赖的待首发产品 API 主包」精确区分 (即使共享私库当前仅被 1 个 CLI 引用亦不会误判为产品主包)。

## 按需双包与既有双包工具范式 (ADR 0010 / ADR 0019)

集合内既有面向日常研发的四套独立 CLI 工具 (`sweep` / `codd` / `fan` / `wake`) 保留对称双包拆分 (`@iyowei/<name>` 可编程 API 主包 + `@iyowei/<name>-cli` CLI 薄壳包), 便于后续构建更高层集成工具或脚本时直接按 API 组合复用:

1. **主包 / 可编程 API 包 (`@iyowei/<name>`, 无 `bin`)**: 承载全部核心业务逻辑、模板资产、类型声明 (`dist/index.js` + `dist/index.d.ts`, `sideEffects: false`) 及全套产品文档 (`packages/<name>/docs/`);
2. **从包 / CLI 薄壳包 (`@iyowei/<name>-cli`, 有 `bin`)**: 只负责命令行参数解析、交互向导、终端渲染与从单一生成器产出的启动器 (`bin/*`, 经 `scripts/generate-launchers.ts` 统一下发并由 `lint:cli` 校验, 严禁手工复制), 通过 `devDependencies` 精确依赖对应 API 包并在构建期打成单文件产物 (`dist/cli.js`), 保持 CLI 分发零外部运行时依赖。

后续新增工具按需选择单包或双包形态: 若明确只需要独立 CLI 发行 (`bin` + 自含核心) 可保持单包 (与 `create-clis` 相同), 需要对外提供独立可编程 API 时再拆成对称双包。**单/双包形态一律由维护者显式选定, 绝不由规则或字段自动判定。**

## 各类包的工程要求

| 要求                                                | CLI 工具                       | 公开库                         | 仓内私有库 |
| --------------------------------------------------- | ------------------------------ | ------------------------------ | ---------- |
| 双语 README (英文为主, 禁逃逸外链)                  | 必须                           | 必须                           | 按需       |
| 发布自证闸门 (`verify:release`)                     | 必须 (非 private / 待首发皆备) | 必须 (非 private / 待首发皆备) | 不需要     |
| 启动器隔离 (`bin/bunfig.toml`)                      | 必须                           | 不适用                         | 不适用     |
| 金样本语料 (conformance 档)                         | 按产品需要                     | 按对外暴露面                   | 不需要     |
| 契约测试 + 双运行时测试                             | 必须                           | 必须                           | 必须       |
| 通用闸门 (引用 / 示例 / 依赖方向 / 覆盖台账 / 卫生) | 仓库统一跑, 不用按包配置       |                                |            |

上述分类与通用闸门只管辖 `packages/*` 内的工作区包; 仓内还有一组确定性工程治理技能放在 `.agents/skills/` (`determinism-audit` / `extract-shared-package` / `harden-loop` / `perf-loop`), 这些技能自带脚本与单测, 既不入 `workspaces` 也不归上面三类包, 靠两条硬边界独立管理,

- **独立 CI 门禁 (`ci:skills` / `skills.yml`)**: 本地 `pre-commit` 的主 `type-check` 显式排除 `.agents/**`, 日常 `bun run ci` 全链与 `ci.yml` 的四路业务检查也不跑技能测试; 仅当变动 `.agents/**` 时, 才通过 `bun run ci:skills` (`scripts/ci.ts --skills`) 或按路径触发的 [.github/workflows/skills.yml](../../.github/workflows/skills.yml) 运行 `typecheck:skills`、`test:skills`、`lint:skills` 与 `format-check:skills` (详见 [跨平台 CI 防线与远端真机预演](cross-platform-ci-and-remote-precheck.md))。
- **模板快照隔离 (`template-manifest.ts`)**: `.agents/` 属本仓自用研发基础设施, [packages/create-clis/scripts/template-manifest.ts](../../packages/create-clis/scripts/template-manifest.ts) 采用纯白名单口径默认不录入 `.agents/`, 且配套的 `template-manifest.test.ts` 通过零业务边界断言显式拦截 `.agents/` 与 `.github/workflows/skills.yml`, 避免混入 `create-clis` 生成的新仓库 (机制见 [模板快照机制](scaffold-template-snapshot.md))。

## 新增一个工具的最低门槛

1. 由维护者显式决定单包或双包形态: 双包在 `packages/` 下建 `@iyowei/<name>` 与 `@iyowei/<name>-cli` 并补齐根 `tsconfig.json` `paths` 映射, 单包则直接建带 `bin` 的 `@iyowei/<name>`;
2. 按上表配齐 `build`、`verify:release` 与测试, 并在 `package.json` 声明 `clisLauncher` 后运行 `bun scripts/generate-launchers.ts` 统一生成启动器 (`bin/<name>` / `.cmd` / `.mjs` / `.d.mts` / `bunfig.toml`);
3. 依赖方向满足[依赖方向纪律](dependency-direction.md) (由 `scripts/lint-dependency-direction.ts` 物理校验);
4. 未首发前在 `package.json` 标 `"private": true`;
5. 在根中英文 README 包列表及 [docs/README.md](../README.md) 登记一行。

## 修订记录

| 日期       | 修订                                                                                                              |
| ---------- | ----------------------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 三类包字段判定、工程要求与入仓门槛                                                                          |
| 2026-10-01 | 改判据: 包隔离字段改为 npm 原生 `"private": true`                                                                 |
| 2026-11-19 | 确立默认双包工具范式 (API 主包 + CLI 薄壳包), 泛化待首发包边界, 去除对特定产品的反向外链耦合                      |
| 2026-11-20 | 同步 `@iyowei/sweep` / `@iyowei/sweep-cli` 命名与待首发 `private: true` 隔离状态                                  |
| 2026-11-21 | 移除已发布的 `@iyowei/codd` / `@iyowei/codd-cli` 待首发标注, 纠正「补打首发 tag」过时表述并补齐覆盖台账闸门       |
| 2026-12-01 | 移除 `@iyowei/sweep` / `@iyowei/sweep-cli` 待首发 `private: true` 标注, 准备首次公开发布                          |
| 2026-12-03 | 「仓内私有库」例子补齐 `@iyowei/cli-i18n` 与 `@iyowei/cli-tty`; 补充 `.agents/skills/` 独立门禁与模板隔离边界说明 |
| 2026-12-03 | 收敛为「既有四套保留双包 + 新增按维护者显式选择决定单/双包」策略, 并注明 CLI 启动器须由单一生成器产出             |
