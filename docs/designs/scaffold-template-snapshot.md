# 模板快照机制 (Template Snapshot)

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [生成器包](scaffold-package.md)

## 一句话说清

模板**不是**需要维护的副本, 而是本仓骨架的**泛化快照**: 由生成器包的构建步骤直接从本仓产出。仓库改了, 模板就跟着改, 不需要人工同步。

## 骨架清单 (纯白名单: 快照只取哪些文件)

快照采用**纯白名单**口径, 只列新建零业务 `clis` 工程骨架所需的最小核心文件 (其余业务产品包、仓内共享私有库、仓级运维脚本与历史 ADR 均默认不入模, 无需维护全仓排除清单)。白名单内的文件分三类处置:

| 类       | 内容                                                                                                                                                                                                                                                                                                                                          | 处置                                                                                                    |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| 直接快照 | 纯通用配置文件 (editorconfig / gitattributes / nvmrc / npmrc / prettierrc / releaserc / lefthook) / workflows / 无原项目词面的通用脚本 (`ci` / `ci-remote` / `install-git-hooks` / `safe-install` / `smoke-install` / `lint-cli-contracts` / `lint-cross-platform` / `lint-lockfile` / `lint-dependency-direction` / `lint-stray-backups` 等) | 原样进模板                                                                                              |
| 泛化替换 | 含原项目复合词面的骨架文件 (如 `CODE_OF_CONDUCT.md`、`LICENSE`、`lint-doc-examples`、`lint-doc-references`、`npm-trust-guard`、启动器与发布自证脚本等, 逐条登记在 `packages/create-clis/scripts/template-manifest.ts` 的 `generalize` 条目里; 数量随清单走, 不在此写死)                                                                       | 按词汇表替换后进模板                                                                                    |
| 重置     | 含本仓多产品排除项的根配置 (oxlint / prettierignore / gitignorerc / gitignore / bunfig / turbo / tsconfig / lint-doc-shared) / 根与包 README / docs 骨架 / 示例双包源码与测试骨架                                                                                                                                                             | 换成干净的模板化骨架 (无私有产品路径与区域镜像污染, 使 `standard` / `core` 两档生成物开箱全绿) 再进模板 |

这份清单 (`packages/create-clis/scripts/template-manifest.ts`) 是这套机制唯一需要登记的地方: 仅当新增**需要进新项目骨架**的通用基础设施文件时才往白名单加一行; 新增业务产品或仓级私有文件无需改清单。

## 泛化词汇表

| 变量           | 含义                                | 出现位置 (全部替换)                 |
| -------------- | ----------------------------------- | ----------------------------------- |
| `{{NAME}}`     | 项目名 (如 `sweep` 或 `my-tool`)    | 包名 / 目录名 / 文档标题            |
| `{{SCOPE}}`    | npm scope (如 `@iyowei`)            | 包名前缀                            |
| `{{BIN_NAME}}` | 主 bin 名 (如 `sweep` 或 `my-tool`) | bin 字段 / 启动器 / 帮助页          |
| `{{OWNER}}`    | 仓库所有者                          | LICENSE / package.json author       |
| `{{REPO_URL}}` | 仓库地址                            | repository / homepage / bugs / 徽章 |

## 构建自检 (构建即闸门)

快照产出后, 构建步骤必须检查:

1. 清单内每个文件都成功产出, 并透传源文件/骨架原有权限位 (保持 `bin/` 启动器 `+x`);
2. 泛化后模板内**不再出现原项目词汇** (无歧义复合形态, 见 `packages/create-clis/src/render.ts`);
3. **非模板包路径与区域镜像零泄漏**: 构建期自动扫描磁盘 `packages/*` 中所有非载体包 (排除白名单引用的 `packages/sweep` 与 `packages/sweep-cli`) 派生路径禁词 (如 `packages/codd`、`packages/create-clis`、`packages/cli-updater` 等) 并加上 `registry.npmmirror.com`、`sweep-lab`、`docs/sweep/`, 仅对非共享库 (`package.json` 无 `"clisRole": "shared-lib"`) 的业务包额外派生裸短名边界禁词 (共享基础库自动跳过短名黑名单以避免误杀英文常用词), 任一产出文件内容或路径命中即构建失败。

## 生成器怎么用模板

生成器 (详见[生成器契约](scaffold-contract.md)) 以 `assets/template/` 为唯一输入, 按档裁剪 (见[能力分档](capability-tiers.md)) 并代入用户变量, 产出新项目。

## 修订记录

| 日期       | 修订                                                                                                                                           |
| ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 四类处置清单、泛化词汇表、构建自检与生成器用法                                                                                           |
| 2026-10-01 | 占位符拼写改为双花括号大写形态 (`{{NAME}}` 式): 单花括号 `{name}` 是 JS 插值 `${name}` 的真子串, 会撞车                                        |
| 2026-10-01 | 骨架清单去掉写死的泛化计数 (改指构建清单文件); 构建自检口径与裸词收窄后的词面一致                                                              |
| 2026-11-20 | 同步词汇表示例为 `sweep`                                                                                                                       |
| 2026-11-21 | 排除包禁词按 `leakScope` 分流: `infra` 通用共享库仅拦截完整包路径, 避免短名误伤英文常用词                                                      |
| 2026-12-02 | 反转 `template-manifest.ts` 为纯白名单 (`snapshot` / `generalize` / `reset`), 非模板包禁词改为构建期按磁盘 `packages/*` 与 `clisRole` 自动派生 |
| 2026-12-04 | 清除已外迁的 `.agents/`、`docs/conformance/*`、`packages/<name>/docs/protocol/` 与 `full` 档描述, 同步两档 (`standard` / `core`) 快照基线      |
