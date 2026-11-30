---
name: harden-loop
description: >-
  Deterministic multi-round functional hardening and adversarial verification loop
  for TypeScript/Bun skills, packages, and directories. Replaces AI attention and
  self-discipline with deterministic dependency slicing, LCOV coverage-gap &
  cross-platform redline surface scanning, executable sandbox probe receipts,
  automated red-before-green regression verification, SHA-256 deferral locks,
  and disk-backed convergence gating immune to context compaction.
---

# 确定性功能双面加固闭环 (harden-loop)

本 Skill 将「功能缺口 × 副作用防御」的多轮加固拆为**确定性脚本裁判 + 窄域语义攻防**两层: 目标识别、依赖图切片与上轮涟漪注入、8 类静态/跨平台/LCOV 覆盖盲区/CLI 模糊攻击面扫描、隔离家目录探针执行回执、严格先红后绿双跑物理验真、范围围栏快照回滚、历史指纹锁解封与抗上下文压缩的磁盘状态机, 均由 [harden.ts](scripts/harden.ts) 确定性执行 (输出结构约束见 [output-contract.schema.json](schemas/output-contract.schema.json))。

**你只负责两件纯语义工作**: ① 实读本切片文件与攻击面, 构思真实对抗场景并写出可执行探针或最小闭环修复; ② 做双面反证 (权衡缺口修复收益 vs 误报/副作用/过拟合/维护税)。严禁凭记忆跳过读盘, 严禁口头宣称「无发现」。

## 规范前置阅读 (按需加载)

- 双面剖析判据、四级裁决矩阵与可执行探针编写准则: [dual-angle-rubric.md](references/dual-angle-rubric.md)
- 全部 9 个子命令参数契约、先红后绿机制、压缩恢复与退出码约定: [workflow-and-contracts.md](references/workflow-and-contracts.md)

## 执行工作流

### 第 0 步: 探测全局态与收敛决策 (`status` / `scan`)

每次启动或上下文压缩恢复后, **必须先读磁盘状态机**, 严禁凭摘要记忆续跑:

```shell
bun .agents/skills/harden-loop/scripts/harden.ts status --target <relDir>
```

按 `stopping.decision` 路由:

1. **`ACTIVE_ROUND`**: 存在未结案活跃轮次, 立即接续该 `activeRound.roundId` 完成探针/核销/`evaluate`/`close-round`, 或运行 `recover` 回滚;
2. **`CONVERGED`** / **`MAX_ROUNDS_REACHED`**: 直接跳至第 5 步生成终验报告并跑全仓 CI;
3. **`CONTINUE`**: 进入第 1 步开启下一轮 (按需先跑只读 `scan --target <relDir>` 预览全量攻击面)。

### 第 1 步: 开启严格轮转切片并冻结快照 (`begin-round`)

```shell
bun .agents/skills/harden-loop/scripts/harden.ts begin-round --target <relDir>
```

脚本自动按 `Slice 1 -> 2 -> ... -> K` 严格轮转, 抓取目标目录基线快照与 `git status` 基线 (自动容忍启动前既有脏文件如 `AGENTS.md`, 拦截本轮新增越界改动), 并输出:

- **`filesToRead`**: 本切片全部生产源码、伴生测试、契约文档与上轮改动的 1 跳涟漪文件; 你**必须逐一重新从磁盘读取**, 禁止跳过测试文件;
- **`surfaces`**: 本切片由程序自动提取的必检攻击面清单 (LCOV 零覆盖区间、未保护 `JSON.parse`、静默 `catch`、路径/软链高危点、跨平台红线、CLI 黑盒模糊异常、文档↔契约漂移);
- **`reeligibleItems`**: 历史上标记过 `DEFERRED`/`WONTFIX` 但关联源码 SHA-256 已发生变化的自动解封复审项。

### 第 2 步: 双面剖析 + 强制实跑对抗探针 (`record-probe` / `dispose-surface`)

对每条 `surfaces` 与你主动发现的缺口, 必须执行**双面剖析** (详见 [dual-angle-rubric.md](references/dual-angle-rubric.md)):

- **凡判定 `VERIFIED_SAFE` (实证安全)**, 必须先通过 `record-probe` 在隔离家目录中真实执行对抗命令或探针脚本拿到 `probeId`, 再绑定 `--probe` 核销:

```shell
bun .agents/skills/harden-loop/scripts/harden.ts record-probe --target <relDir> --round <roundId> --surface <surfaceId> --cmd "<shellCmd>" --expect-exit 0 --note "<探针说明>"
bun .agents/skills/harden-loop/scripts/harden.ts dispose-surface --target <relDir> --round <roundId> --surface <surfaceId> --verdict VERIFIED_SAFE --probe <probeId> --reason "<实证依据>"
```

- **低置信度/极低概率 (Tier 3)** 登记 `--verdict DEFERRED --upgrade-trigger "<触发升级条件>"`; **伪命题/弊大于利 (Tier 4)** 登记 `--verdict WONTFIX --counter-evidence "<提供后会导致什么问题>"`; 二者均自动绑定当前文件 SHA-256 指纹锁。

### 第 3 步: 高置信度修复与确定性物理验真 (`evaluate`)

本轮确认 1–3 项高置信度缺陷 (Tier 1) 时, 在 `target` 范围内完成最小闭环修复并补齐确定性回归测试, 然后交给脚本裁判:

```shell
bun .agents/skills/harden-loop/scripts/harden.ts evaluate --target <relDir> --round <roundId> --summary "<本轮修复摘要>" --surfaces <id1,id2>
```

脚本按顺序物理强制执行:

1. **范围围栏校验**: 任何 `target` 之外的新增改动立即判 `SCOPE_VIOLATION` 拒收;
2. **全套门禁链**: 自动探测并依次跑通 `fmt` / `oxlint` / `typecheck` / 隔离 `HOME` 下的 `bun test` / `lint-doc-references`;
3. **先红后绿双跑物理验真**: 临时还原被改生产文件基线快照、保留新增/修改测试并实跑, 确认测试在旧代码上**确实失败 (红)**, 随后在 `finally` 中无损恢复候选代码; 若测试在旧代码上依然通过则判 `RED_BEFORE_GREEN_FAILED` 拒收虚假回归测试 (纯静态/文档改动可显式传 `--allow-no-red-test`);
4. **留退与提交**: 首次失败返回 `FIX_NEEDED` 允许 1 次原地修正; 第 2 次失败 (或传 `--auto-revert`) 自动按基线快照无损回滚; 全绿后清零 `cleanStreak`、计算下轮涟漪文件并默认仅暂存目标变更创建本地原子提交 (传 `--no-commit` 可跳过提交, 严禁 `git push`)。

若中途异常中断或决定放弃本轮未稳改动, 立即执行原子恢复:

```shell
bun .agents/skills/harden-loop/scripts/harden.ts recover --target <relDir> --round <roundId>
```

### 第 4 步: 零改动复核轮物理关门 (`close-round`)

若本轮无高/中置信度新缺陷, **严禁直接跳过或口头记零**, 必须运行:

```shell
bun .agents/skills/harden-loop/scripts/harden.ts close-round --target <relDir> --round <roundId> --note "<本轮实证复核结论>"
```

脚本仅在同时满足以下 3 项磁盘物理凭证时才递增 `cleanStreak`: ① 目标目录相对基线零改动; ② 本轮全部必检 `surfaces` 已逐条核销 (零遗漏); ③ 本轮至少通过 `record-probe` 实跑过 1 条满足预期的可执行对抗探针。

### 第 5 步: 自然收敛收口与终验 (`report` + 全仓 CI)

当 `cleanStreak >= sliceCount` (完整轮转全部切片一整圈且每轮均经实跑探针确认洁净) 或达 `maxRounds` 时, 导出结构化报告并跑通全仓终验:

```shell
bun .agents/skills/harden-loop/scripts/harden.ts report --target <relDir>
bun run ci
```
