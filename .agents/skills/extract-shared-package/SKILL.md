---
name: extract-shared-package
description: >-
  Autonomous iterative cross-package essence extraction and degeneration
  re-absorption loop for monorepos. Combines deterministic AST/lexical clone
  detection, transitive domain reachability, cut-cost analysis, and
  Rust-transpilation readiness scoring with semantic essence abstraction to
  extract or retire single-responsibility private libraries until convergence.
---

# 跨包本质抽离与退化回收闭环 (`extract-shared-package`)

本 Skill 由 [extract-loop.ts](scripts/extract-loop.ts) 承担全部确定性扫描、拓扑校验、台账事务锁定与包规范体检 (输出结构定义见 [output-contract.schema.json](schemas/output-contract.schema.json)); AI 专注实读源码执行「本质行为抽象」与边界重构。

## 按需加载参考

- C 类语义裁决与 Rust 纯核拆解规范: [essence-rubric.md](references/essence-rubric.md)
- 新建包规格、迁移残余清理与 `reabsorb` 全参数手册: [lifecycle-and-scaffold.md](references/lifecycle-and-scaffold.md)

## 执行铁律

1. **单轮单动作**: 每轮只处置 1 项动作 (到期回收、残余清理、新建 1 个 `"private": true` 社区规格库或收口前整合 1 组过度碎片化的袖珍私库); 事务检查点会锁定同一时刻仅 1 个活跃轮次, 动工先传完整 `--touch` (含待改消费包 `package.json` 与源码), 中途新增改动调 `backup-file`, 随时可用 `round-status` 只读核查活跃轮次锁与备份清单。
2. **禁止脑补源码与忽略启动器**: 任何裁决前必先实读完整源码; 刻意保持零依赖的入口启动器 (`bin/*.mjs`) 与纯脚手架不抽进共享运行时包, 直接 `reject`。
3. **遵循 `nextAction` 优先路由**: 减法回收与残余清理优先于加法新建。
4. **通用共享库必须绝对「零业务概念」; 业务概念抽离须先询问用户并显式区分**:
   - 抽离出的通用基础包 (如 `cli-updater`、`cli-i18n`、`tty-*` 等 `shared-lib`) 严禁夹带任何业务产品名、单产品专属运行机制或专属旗标 (如某产品独有的守护进程、业务协议开关); 单产品差异化需求一律通过通用包暴露**声明式钩子 / 扩展契约**, 由各自业务包内联实现, 绝不写进通用包。
   - 本自主闭环**仅自动抽离零业务概念的通用共享库**。若发现带有明确业务/领域概念、且无法剥离为零业务原语的跨包候选逻辑, **禁止静默抽包, 必须先向用户汇报并询问是否抽离**; 经用户明确批准抽离业务共享包时, 须与用户约定在包名 (如显式带业务域前缀 `@scope/<domain>-*` 或领域标识) 与角色分类上与零业务基础库清晰区隔, 避免混为一谈。

## 闭环调度 (按 `scan` 路由推进)

每轮从确定性全量扫仓开始 (状态/快照按仓隔离于 `~/tmp/extract-shared-package/<repo-hash>/`):

```shell
bun .agents/skills/extract-shared-package/scripts/extract-loop.ts scan
```

按返回的 `nextAction.kind` 路由推进 (全命令与必填参数见 [lifecycle-and-scaffold.md](references/lifecycle-and-scaffold.md)):

- **`fix-graph-violations`**: 工作区存在依赖方向/环违规, 停止自动操作并向用户报告违规链路。
- **`reabsorb` / `cleanup-unused`**: 有私库连续冷却满期且无新产品接回 (`cooling-down` 中的库暂不处理)。走 `begin-round --mode reabsorb` → 整块迁为消费包内**独立子模块** (含门面、单测、禁反向引用; 零消费者跳过迁入传 `--unused`) → `verify-reabsorb` → `commit-round --mode reabsorb` (失败 `rollback-round` 自动清理半成品并恢复旧库), 回到 `scan`。
- **`cleanup-residue`**: 有新共享库已建立但业务源码仍留有同构旧代码。走 `begin-round --mode residue` (仅备份消费包文件) → 删残余并切换导入 → `verify-round --mode residue` → `commit-round --mode residue` (误报则 `reject --status rejected`), 回到 `scan`。
- **`extract-or-triage`**: 对高优 `topClusters` 按序实读源码, 依 [essence-rubric.md](references/essence-rubric.md) 评估:
  - 不值得或属故意隔离 (如无依赖 `bin/*.mjs` 启动器): `reject --fingerprint "<fp>" --status rejected --reason "<依据>"`, 换下一簇;
  - 值得抽离: 提炼单一社区命题与纯核/宿主 I/O 边界 → `check-proposal` → `begin-round --mode extract` → 落盘并执行 `bun install && bun fmt` → `verify-round` → `commit-round` (失败修一次仍挂则 `rollback-round` + `reject --status deferred`), 回到 `scan`。
- **`consolidate-or-triage`** (收口前全局包拓扑整合审视): 当抽离、残余清理与退化回收全部排空后, `scan` 会对全部活跃 `"private": true` 共享库做一次整体粒度复盘, 检出「包装税 > 隔离收益」的袖珍微库簇 (`cohesive-family-merge` / `subpath-family-package`) 或仅服务单一父库的叶微库 (`parent-absorbs-leaf`)。依 [essence-rubric.md](references/essence-rubric.md) §四 逐组裁决:
  - 确实属同一内聚技术子域且合并不会演变成垃圾桶包或引入依赖污染: 选定「同域扁平聚合 / 多子路径 exports / 父库内联吸收」之一 → `begin-round --mode consolidate --sources "<old1,old2>"` → 整合迁入、切换消费方导入并删除旧包 → `bun install && bun fmt` → `verify-round --mode consolidate` → `commit-round --mode consolidate`, 回到 `scan`;
  - 若各库正交、将独立发布或需保持独立 Rust crate 边界: `reject --fingerprint "<consFp>" --status rejected --reason "<保持独立依据>"`, 换下一组直至收敛。
- **`stop`**: 运行汇总脚本直接生成收尾汇报素材:

```shell
bun .agents/skills/extract-shared-package/scripts/extract-loop.ts summary
```

依 `summary` 输出向用户汇总: 本轮抽离的新库 (`extractedPackages`)、已完成回收的退化私库 (`reabsorbedPackages`)、已完成合并整合的私库 (`consolidatedPackages`)、待人工关注整合项 (`pendingConsolidations`)、观察中未到期私库 (`coolingDownLibs`)、公开孤立库警示 (`orphanedPublicLibs`)、合理否决记录 (`rejectedOrDeferred`) 与低 Rust 就绪度重构备忘 (`rustReadinessAlerts`)。
