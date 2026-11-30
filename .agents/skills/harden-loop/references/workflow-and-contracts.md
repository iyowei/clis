# harden-loop 子命令契约、先红后绿机制与恢复手册

## 一、全部 CLI 子命令参考 (与 `cli-contract.ts` 单源同构)

入口命令统一为:

```shell
bun .agents/skills/harden-loop/scripts/harden.ts <command> [options]
```

支持全局帮助入口 `--help` / `-h` / `help [command]` (输出单源帮助并退出 `0`):

```shell
bun .agents/skills/harden-loop/scripts/harden.ts --help
bun .agents/skills/harden-loop/scripts/harden.ts help evaluate
bun .agents/skills/harden-loop/scripts/harden.ts evaluate --help
```

| 子命令            | 必填旗标                                                    | 可选旗标                                                                                          | 职责                                                                                                                           |
| :---------------- | :---------------------------------------------------------- | :------------------------------------------------------------------------------------------------ | :----------------------------------------------------------------------------------------------------------------------------- |
| `status`          | `--target`                                                  | `--repo`, `--max-rounds`                                                                          | 只读查看目标类型、切片地图、活跃轮次、`stopping` 决策、历史锁定与解封 (`reeligibleItems`)                                      |
| `scan`            | `--target`                                                  | `--repo`, `--slice`, `--no-coverage`, `--no-cli-fuzz`                                             | 1 秒确定性扫描 8 类攻击面 (静态红线 + LCOV 零覆盖区间 + 黑盒 CLI 模糊探针 + 文档漂移)                                          |
| `begin-round`     | `--target`                                                  | `--repo`, `--slice`, `--max-rounds`, `--no-coverage`, `--no-cli-fuzz`                             | 严格轮转下一切片、抓取目标基线快照与 `git status` 基线、注入上轮 1 跳涟漪文件并冻结必检 `surfaces`                             |
| `record-probe`    | `--target`, `--round`, `--surface`                          | `--repo`, `--cmd`, `--script`, `--expect-exit`, `--note`                                          | 在全套隔离家目录环境变量中实跑对抗探针 (`--cmd` 与 `--script` 二选一), 落盘带退出码、耗时与摘要的不可伪造回执                  |
| `dispose-surface` | `--target`, `--round`, `--surface`, `--verdict`, `--reason` | `--repo`, `--probe`, `--upgrade-trigger`, `--counter-evidence`                                    | 核销攻击面: `VERIFIED_SAFE` 强绑定合格 `--probe`; `DEFERRED` 强要求 `--upgrade-trigger`; `WONTFIX` 强要求 `--counter-evidence` |
| `evaluate`        | `--target`, `--round`, `--summary`                          | `--repo`, `--surfaces`, `--allow-no-red-test`, `--no-commit`, `--commit-message`, `--auto-revert` | 范围围栏校验 -> 门禁链 (`fmt`/`oxlint`/`typecheck`/`test`/`doc-refs`) -> 先红后绿双跑物理验真 -> 留存/回滚 -> 可选本地原子提交 |
| `close-round`     | `--target`, `--round`, `--note`                             | `--repo`                                                                                          | 关闭零改动复核轮: 物理强验零改动、零未核销攻击面且至少实跑 1 条满足预期的对抗探针, 通过后 `cleanStreak += 1`                   |
| `recover`         | `--target`                                                  | `--repo`, `--round`                                                                               | 从基线快照原子复原被改文件并删除本轮新建文件, 释放 `activeRoundId` 轮次锁                                                      |
| `report`          | `--target`                                                  | `--repo`                                                                                          | 输出完整结构化收敛报告 JSON (收敛决策、已修记录含先红后绿与 commit、暂缓观察池、否决排除表与解封项)                            |

---

## 二、退出码与错误契约

- **`0`**: 命令成功执行 (对于 `evaluate`, 仅 `verdict === "KEEP"` 返回 `0`)。
- **`1`**: 业务校验失败、门禁/先红后绿未通过 (`FIX_NEEDED` / `ROLLED_BACK` / `SCOPE_VIOLATION`) 或状态文件损坏 (干净诊断消息输出到 `stderr`, 不倾倒裸堆栈)。
- **`2`**: 参数用法错误 (未知命令、未知旗标、重复带值旗标、缺失取值、纯空白取值或非法枚举/正整数)。

---

## 三、先红后绿双跑物理验真原理

当 `evaluate` 检测到本轮同时修改了生产文件 `P` 与测试文件 `T` (且未传 `--allow-no-red-test`) 时:

1. 先在候选代码 `P + T` 上跑通全部门禁 (`fmt` / `oxlint` / `typecheck` / `test` / `doc-refs`), 确认「绿」;
2. 将候选 `P` 暂存到临时目录, 用本轮基线快照里的旧 `P` 覆盖回工作区, **保留新测试 `T`**;
3. 在隔离家目录中运行 `bun test ./<T...>` 并记录 `redExitCode`;
4. 在 `finally` 块中**无条件还原候选 `P`** 并清理临时目录 (即使异常也不留脏工作区);
5. 若旧代码上 `T` 依然退出 `0`, 判定 `RED_BEFORE_GREEN_FAILED` (拦截未真正覆盖缺陷的虚假回归测试)。

---

## 四、上下文压缩免疫与中断恢复

所有状态保存在 `~/tmp/harden-loop/<repoHash>/<targetHash>/` (可通过 `HARDEN_LOOP_TMP_BASE` 覆盖用于测试隔离):

- `ledger.json`: 全局轮次、洁净连胜 `cleanStreak`、活跃轮次锁 `activeRoundId`、上轮涟漪队列与历史指纹锁表;
- `rounds/<roundId>.json`: 单轮冻结的 `surfaces`、实跑 `probes` 回执与逐条 `dispositions`;
- `snapshots/<roundId>/`: 该轮开始时的目标目录完整只读基线快照。

发生上下文压缩或进程中断后, 只需重新运行 `status --target <relDir>`, 即可按磁盘真源精确续跑或执行 `recover --target <relDir>` 无损恢复。
