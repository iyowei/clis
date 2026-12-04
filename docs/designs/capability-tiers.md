# 能力分档 (Capability Tiers)

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [集合仓定位](collection-positioning.md)

## 概念

集合的工程能力按「装备」组织。「装备」= 一组文件 + 一组挂载点 (闸门链 / hooks / CI)。装备分两档 (`core` / `standard`), 生成新项目时按档组装 (见[生成器契约](scaffold-contract.md)); 每套装备的裁剪点都有明文约定 (见下文「裁剪点约定」)。

## 两档

### 核心档 (`core`, 集合里的每个仓库默认全带)

工程骨架与发布闭环, 缺任何一项都算没完工:

- **仓骨架**: workspaces / turbo / 根 tsconfig (双态 paths) / 五个配置文件 (oxlint / prettier / editorconfig / gitattributes / gitignorerc) / nvmrc / 版本 pin (`packageManager`) / bunfig / 双运行时纪律的文档位;
- **提交与钩子链**: lefthook + `install-git-hooks` (没装 lefthook 时降级) + `safe-install`;
- **闸门链单源**: `scripts/ci.ts` 是唯一的步骤清单 (workflows / hooks / 文档都以它为准);
- **通用闸门**: 引用一致性 / 示例可编译 / CLI 契约 / 跨平台静态防线 / 锁文件同步 / 散落备份 (`lint:refs` / `lint:examples` / `lint:cli` / `lint:platform` / `lint:lockfile` / `lint:backups`);
- **发布闭环**: `.releaserc` (semrel) + release workflow (OIDC + environment 人工闸门) + 发布凭据预检 (`npm-trust-guard` + Release 的 `release` job 预检步, 2026-10-01 增) + 发布自证 (`verify:release`, 按包) + 启动器自证 (有 bin 的包);
- **文档体系**: docs 索引 / designs 最小单元组织 (本组文档就是范例) / ADR 模板 / CONTRIBUTING / SECURITY / 行为准则;
- **AI 协作文件**: AGENTS.md (turbo 托管块, 自动再生成) / `.vscode` 推荐配置。

### 标准档 (`standard`, 推荐, 默认开)

在核心档之上叠加长期演进治理装备 (不裁剪, 保留完整模板快照基线):

- **多包分层**: 工具 + 库 (薄壳模式); 单包工具可跳过本档的包结构部分 (该条的解读见「裁剪点约定」);
- **依赖方向闸门**: [依赖方向纪律](dependency-direction.md)由 `scripts/lint-dependency-direction.ts` (`lint:deps`) 物理强制执行;
- **测试体系**: 契约测试 + e2e (双载体参数化) + 冒烟 (node-smoke 直跑);
- **技术债登记册**: [技术债登记](tech-debt.md)里说的那本册子。

> 历史注记: 早先曾规划含跨语言转写契约套件 (`conformance`) 的第三档 (`full` 增强档)。随 [ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md) 将转写基建外迁至独立仓, 跨语言转写套件不再作为 `create-clis` 的一部分, `full` 档于 2026-12-04 正式移除, 档位收敛为 `core` 与 `standard` 两档。

## 裁剪点约定

`standard` 默认档即模板快照的完整基线 (空裁剪规则, 原样保留全套装备)。有独立载体的标准档装备在降级为 `core` 档时原子裁剪:

- **依赖方向闸门与技术债登记册**: 删除 `docs/designs/tech-debt.md`、`scripts/lint-dependency-direction.ts` 与 `scripts/lint-dependency-direction.test.ts`; 同步从 `scripts/ci.ts` 的 `STEPS` 表与 `VERIFY_GROUP` 摘除 `lint:deps` 步骤并校验括号配平与零残留; 同步把 `docs/designs/README.md` 中的技术债行替换为无死链占位 (`(待登记)`), 保障生成物立刻通过 `lint:refs`。
- 其余两套结构性装备为形状选择 / 豁免 (不落文件删除):
  - **多包分层**: 生成器的定位就是产出独立的新集合仓 (双包形态), 单包化要生成期重写而非删文件; `core` 档保留双包形态;
  - **测试体系**: 三类测试的实现件全在各包 `src/` 槽位 (该槽位已判 reset, 本就不进模板); 模板内剩余测试皆为核心档闸门 / 发布链各自的配套测试, 不落删除。

## 档位选择

- 生成新项目时默认采用 `standard` 标准档 (交互模式聚焦收集五个基础身份变量, 不额外提问档位; 需精简至 `core` 档时经 `--tier core` 显式指定, 见[生成器契约](scaffold-contract.md));
- 生成后升降档: 按「裁剪点约定」人工增删 (升档 = 从本仓搬入 `tech-debt.md` 与 `lint-dependency-direction.{ts,test.ts}` 并挂进 `ci.ts`; 降档 = 按裁剪点反向操作);
- 档位不写进任何配置文件 (没有 `tier` 字段): 它只是生成那一刻的装箱单, 不是一个需要长期保存的字段, 免得同一件事得在两个地方同步。

## 修订记录

| 日期       | 修订                                                                                                                                                                                        |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 三档清单、裁剪点约定 (含单源化前提) 与档位策略                                                                                                                                        |
| 2026-10-01 | 发布闭环补发布凭据预检装备; 裁剪点约定的单源化前提随落地更新为既成                                                                                                                          |
| 2026-10-01 | 裁剪点约定补结构性装备的形状选择 / 豁免口径                                                                                                                                                 |
| 2026-10-01 | 裁剪点约定补根 package.json 脚本挂载面 (conformance 悬空脚本修复随动)                                                                                                                       |
| 2026-11-20 | 裁剪点约定同步: `conformance` job 仅定义于 `.github/workflows/ci.yml` (`release.yml` 经 `workflow_call` 复用), 补齐 `ci.ts` 空壳分组与 `--conformance` 分支同步摘除口径                     |
| 2026-11-22 | 增强档与裁剪点同步: 纳入 `docs/conformance/`、`packages/<api>/docs/protocol/`、`lint:mutants`、`fuzz` / `fuzz:diff`、`conformance:portable` 与生成物模板 `docs/README.md` / PR 模板联动摘除 |
| 2026-11-22 | 档位选择口径对齐实现与 `scaffold-contract.md`: 默认采用 `standard` 档 (交互模式仅收集五项身份变量, 其余档位经 `--tier` 显式指定)                                                            |
| 2026-12-04 | 跨语言转写契约套件不再作为 `create-clis` 一部分, 移除 `full` 增强档与历史 conformance 裁剪路径, 正式收敛为 `core` / `standard` 两档                                                         |
