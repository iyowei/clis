# ADR 0031: API 主包原生双语下沉与跨 CLI 的 SIGINT 分流契约

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-04
> **关联**: [ADR 0028](0028-cross-cli-contract-and-json-envelope.md)、[包分类与发布协议](../designs/package-classification.md)、[依赖方向纪律](../designs/dependency-direction.md)、[lint-cli-contracts.ts](../../scripts/lint-cli-contracts.ts)

---

## 背景

[ADR 0028](0028-cross-cli-contract-and-json-envelope.md) 把全仓 CLI 的帮助页排版、共享子命令和 JSON 控制面拉齐之后, 等 `--lang en` 真跑起来、终端里开始用 `Ctrl+C` 打断命令, 接缝处很快又冒出了新漏风。

先撞上的是英文模式 (`--lang en`) 漏字。只要 API 侧微调半句中文措辞, 命令行在英文模式下就会漏出半截汉字; 如果有人跳过命令行、直接 `import` API 主包做编程调用, 更是一句英文错误或告警都拿不到。这笔账是我当初图省事埋下的: 最初只在 CLI 薄壳包里接了 `@iyowei/cli-i18n` (仓内给 CLI 专用的私有双语库), `@iyowei/sweep`、`@iyowei/codd`、`@iyowei/fan`、`@iyowei/wake` 这四个 API 主包内部的错误消息、告警说明和参数公式文本全是硬编码中文。等 `--lang en` 上线, CLI 侧只好拿一堆正则去匹配 API 抛出的中文字符串再反译成英文, 这种靠字面硬抠的补丁一碰文案改动就会失配。

再往下是用户按 `Ctrl+C` 发出 `SIGINT` (终端发给前台进程的中断信号) 时的退出行为。没有明确契约前, 各命令的退出表现容易互相串味: 有的中断后退出码写成 `1`, 没按 POSIX (Unix/Linux/macOS 通用的系统接口规范) 约定的 `130` (`128 + 2`, 即信号退出基数加上 `SIGINT` 编号 `2`) 返回; 有的在 `--json` 模式下被取消后什么结构化错误都不输出, 上层脚本接到空输出直接当成异常崩溃; 还有人误以为持续输出数据的 `fan status -w` 按 `Ctrl+C` 也该算「失败退 130」。追到底, 是因为仓里长驻终端的流程本来就分两种脾气: 一类手里正攥着没做完的事, 包括生成/装配向导 (`create-clis`、`codd wizard`) 和等待型长任务 (`sweep` 扫描/清理中断、`wake` 探测与等待目标上线); 另一类则谈不上执行失败, 包括持续监控的流式命令 (`fan status -w`), 以及在落盘前仅做「放弃写入」的初始化、迁移和确认提示 (`sweep init` / `migrate`、`wake init`、`uninstall` 交互确认)。这两类流程搅在一起, 退出语义自然立不住。

## 备选方案

动手前我先排除了三条看似省事的方案:

- **方案 A: 继续在 CLI 薄壳侧维护中文到英文的正则映射表**。正则反译把 CLI 死死耦合在 API 内部文案的字面上, 类型系统查不出任何文案漂移, 编程式 API 消费者照样拿不到英文消息; 一旦新增错误码或带动态插值的文案, `--lang en` 随时会泄漏中文字符 (CJK, 即中日韩统一表意文字)。
- **方案 B: 让四个 API 主包直接依赖 `@iyowei/cli-i18n`**。直接这么引会违反 [依赖方向纪律](../designs/dependency-direction.md), 也打破了 API 主包「零运行期外部依赖」的承诺。`packages/cli-i18n` 只面向 CLI 包在构建期内联, 里面混着终端宽度与配置文件读写逻辑, 不应污染纯库 API 包。
- **方案 C: 所有 CLI 收到 `SIGINT` 一律退出 `130`**。这种一刀切撞上持续输出实时遥测流的 `fan status -w` 就不成立: 这类命令本身没有「自然结束点」, 用户按 `Ctrl+C`, 或下游管道 (如 `head -n 5`) 关闭触发 `SIGPIPE`/`EPIPE` (管道对端关闭时的系统信号与写入错误), 本质上就是正常停流。把正常停流当成非零错误退 `130`, 会让所有开启 `set -e` (遇到非零退出码即刻中止的 shell 严格模式) 的脚本在正常采样结束后无端失败。

## 决策

### 1. 四个 API 主包自带零依赖双语 (`*Locale`), 撤掉 CLI 侧正则反译

既然不能靠 CLI 事后反译, 也不能让纯库 API 包去依赖 CLI 私有库, 最稳妥的做法就是把双语能力沉回源头。四个公开 API 主包各自在包内定义一份极简的零依赖双语原语 (`locale.ts`), 不引入任何外部库:

- `@iyowei/sweep`: `SweepLocale = 'zh' | 'en'` ([packages/sweep/src/locale.ts](../../packages/sweep/src/locale.ts)), 贯穿 `createSweeper` / `createScanner` / `removeTargets` / `removeBatch` / `moveToTrash` / 配置加载与迁移;
- `@iyowei/codd`: `CoddLocale = 'zh' | 'en'` ([packages/codd/src/locale.ts](../../packages/codd/src/locale.ts)), 贯穿 `generateBundle`、`computeSizing`、`validateManifest` 与 Podman/Helm 运维模板文案;
- `@iyowei/fan`: `FanLocale = 'zh' | 'en'` ([packages/fan/src/locale.ts](../../packages/fan/src/locale.ts)), 贯穿 `createFanController`、错误构造 (`formatFanErrorFromDetails`)、守护与 IPC (进程间通信) 诊断;
- `@iyowei/wake`: `WakeLocale = 'zh' | 'en'` ([packages/wake/src/locale.ts](../../packages/wake/src/locale.ts)), 贯穿 `wakeTarget`、`diagnoseWake`、配置校验与 SSH 中继协议解析。

这套机制落地后, 我把上下游的分工钉在三条边界上:

1. **向后兼容, 默认 `'zh'`**: 所有公开 API 选项的 `locale?: *Locale` 都是可选字段, 调用方未传时默认 `'zh'`, 不破坏已有编程调用方。
2. **CLI 只透传 `locale`, 不反译正文**: CLI 薄壳从 `@iyowei/cli-i18n` 解析出当前 `locale` 后直接传给 API 主包; 仅在需要补充 CLI 专属操作提示 (如 `hint` 或把错误码映射为帮助指引) 时, 基于结构化的 `error.code` / `error.details` 渲染, 禁止再对 API 错误文本做中文正则回译。
3. **机检兜底零 CJK**: [scripts/lint-cli-contracts.ts](../../scripts/lint-cli-contracts.ts) (`lint:cli` 并行闸门) 会在 `--lang en` 下对工作区全部 CLI 执行实机黑盒探测, 强制校验主帮助页、`lang`/`update`/`uninstall` 子命令帮助页、`--unknown-contract-probe --lang en --json` 与非交互 `uninstall --lang en --json` 的输出完全不含 `/[\u4e00-\u9fff]/` 汉字字符, 一旦泄漏直接红灯拦截。

### 2. 按命令有没有待完成任务分流 `SIGINT`: 取消任务退 `130`, 停流或放弃退 `0`

处理 `Ctrl+C` (`SIGINT`) 与交互输入流关闭 (`EOF`, 即输入流结束标记) 的分界线只有一条: 这条命令当下有没有「待完成的目标任务」。手里有任务没做完就被打断, 归为取消未果, 统一退 `130`; 本身只是持续看流, 或在改动落盘前反悔退出, 归为正常停流或无改动放弃, 统一退 `0`。按这条分界线, 各命令在交互终端 (`TTY`) 与 `--json` 模式下的输出通道和退出码统一如下:

| 场景类别                 | 覆盖命令与流程                                                                                                                        | 人类终端 (`TTY`) 表现                                    | `--json` 模式表现                                                                                             | 退出码    |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- | --------- |
| **任务或生成向导中断**   | `create-clis` / `codd wizard` 向导、`sweep` 扫描或清理 (`SIGINT`)、`wake` 探测/等待目标上线 (默认等待, 非 `--no-wait`)                | 清掉同行进度条后向 `stderr` 打印单行告警, 保留现场不乱码 | `stdout` 保持空, 向 `stderr` 写单行 `{ ok: false, error: { code: "CANCELLED", message } }`                    | **`130`** |
| **流式停流或无改动放弃** | `fan status -w [sec]`、`fan set/max/min/auto/boost/apply` 转速爬升追踪; `sweep init` / `migrate` / `wake init` / `uninstall` 交互放弃 | 恢复隐藏光标并输出最终帧或单行「已取消/未变更」提示      | `fan status -w` 停止追加 NDJSON (按换行分隔的 JSON 行流), 已发出的每行保持合法 JSON; 交互确认非 `--json` 场景 | **`0`**   |

落到具体运行期, 还有两处容易挂死或误报错的收尾细节要一并处理:

- 对于 `sweep` (扫描/删除阶段) 与 `wake` (发送魔术包及等待目标开机) 这样等待底层 IO 或子进程收尾的命令, 第一次按 `Ctrl+C` 先通过 `AbortController` (标准异步取消控制器) 优雅取消并返回 `130`, 连续第二次按 `Ctrl+C` 直接调 `process.exit(130)` 防止挂死。
- `fan status -w` 同时监听 `SIGINT`、`SIGPIPE` 与 `process.stdout` 的 `EPIPE`/`close` 事件, 确保 `fan status -w --json | head -n 3` 这类管道截断同样安静退出 `0`。

## 后果

这套契约落定后, 四个 API 主包可以脱离 CLI 独立产出原生中英文消息, 同时继续守住零第三方运行时依赖的底线。`--lang en` 下的零汉字泄漏改由 `lint:cli` 物理兜住, 不会再因为改了半句提示文案就静默漏出中文。对自动化脚本与 AI Agent 来说, 中断和出错终于分清了账: 退出码 `130` 加上 `stderr` 里的 `CANCELLED` 稳定指向「用户取消」, 不会再跟退出码 `1` 的「程序出错」混为一谈; `fan status -w` 在管道里正常停流也不会再误触发 `set -e` 报错。

付出的代价同样明确: 每个 API 主包多了一份零依赖的本地 `locale.ts` (`sweep` / `codd` / `wake` 仅十几行, `fan` 另把结构化错误渲染收在同文件里), 以后新增错误或告警时都需要同时维护中英文两条文案。拿这点轻量重复换来 API 零外部依赖与源头双语确定性, 这笔账划得来。
