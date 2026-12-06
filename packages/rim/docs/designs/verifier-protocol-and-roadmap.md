# 外部验证器统一协议 v1 与多领域演进路线图 (ROADMAP)

> 文档类型: 产品协议与演进路线图
> 所属主包: `@iyowei/rim` (见 [主包文档入口](../README.md))

## 1. 边界定位: 为什么 `rim` 永远只做 Web 与 HTTP

`rim` 是一把专门面向 Web 站点与 HTTP 交付链路的黑盒手术刀, 职责严格收敛在五大统一探针 (`proto` / `sec` / `perf` / `quality` / `load`) 与本地等效桥接。

- **明确不做**: 绝不把原生 App UI 自动化 (`xcrun` / `Instruments` / Accessibility 树) 或嵌入式硬件在环 (串口 / 烧录 / 逻辑分析仪 / 功耗计) 塞进 `rim`。
- **原因**: Web 探针依赖标准 HTTP/TLS/CDP/Lighthouse 生态, 跨 macOS / Linux / Windows 三端保持零额外工具开箱即用; 强行塞入重型平台或硬件驱动会破坏轻量化安装体验、拖垮跨平台 CI 稳定性并制造臃肿的巨石工具。
- **扩展方式**: 领域不同就各自做一把独立、锋利的小手术刀 CLI, 但**共享同一份外部验证器 JSON 协议 v1**, 无缝挂入同一个上层 AI 闭环编排底座 (`dotAI` 的外环收敛与顶层双环上线封板体系)。

## 2. 外部验证器统一 JSON 协议 v1 (`External Verifier JSON Protocol v1`)

任何领域的黑盒验证器 CLI 只要实现以下最小契约, 即可零改码接入 AI 外环自动收敛与顶层双环封板闭环:

1. **确定性信封与退出码**:
   - 通过或只读查询: `stdout` 输出单份合法 JSON `{ ok: true, report }`, 退出码 `0`。
   - `--strict` 门禁未通过: `stdout` 输出 `{ ok: false, code: "GATE_FAILED", report }`, 退出码 `1`。
   - 参数非法、配置错误或运行期故障: `stderr` 输出单行无 ANSI `{ ok: false, error: { code, message } }`, `stdout` 为空, 退出码 `1`。
   - `SIGINT` / `SIGTERM` 中断: 清理全部子进程后退 `130`。
2. **统一探针数组 `report.probes[]`**:
   - 每个探针返回 `{ id, status, durationMs, metrics, findings[], evidence, reason? }`, 其中 `status` 严格限于 `PASS` | `WARN` | `FAIL` | `WAIVED` | `SKIP`。
3. **统一防假绿裁定 `report.verdict`**:
   - 返回 `{ passed, strict, checks[], failures[], warnings[], waived[], skipped[], disabled[], executedCount }`。
   - `--strict` 模式下, 任一 `fail`、未显式放行的 `skip` 或 `executedCount === 0` 必须判红, 绝不允许靠静默跳过或空跑蒙混过关。
4. **AI 友好反馈字段 (`owner` 与 `repro`)**:
   - 每条发现项 (`probes[].findings[]` 与 `verdict.*[]` 非禁用项) 携带两个结构化路由字段:
     - `owner`: 责任归属分类, 取值 `app-code` (应用源码)、`edge-config` (边缘网关/反代/CDN 配置)、`infra-tls` (证书/传输协议/基础设施)、`third-party` (外部三方依赖/外链) 或 `test-env` (测试环境/运行时故障/跳过)。上层编排器可直接据此分流「应用最小改码」「人工/运维交接清单」或「环境排查」。
     - `repro`: 最小可复制的单条靶向复测命令 (例如 `rim --local --only sec --rule sec:hsts --strict`), 不得泄漏退出即失效的临时随机端口, 供人类与 AI 秒级定向复核单条修复。
5. **单条靶向复测与局部运行显式标记 (`--rule` / `report.rules`)**:
   - 支持 `--rule <id>` (可重复或逗号分隔) 仅执行目标规则对应的最小探针与子阶段, 缩短修复迭代周期。
   - 只要启用 `--rule`, 报告根必须显式带上 `report.rules: string[]`, 顶层封板器据此物理拒绝把局部单条复测当作全量绿灯。
6. **抗噪声透明收敛 (`--noise-retries` / `stabilization`)**:
   - 对天然存在运行期抖动的指标 (如性能分数、主线程长任务、延迟尾值), 仅允许在阈值附近边缘失败时严格串行重跑, 并在 `stabilization` 中完整透明落盘每次样本与收敛状态; 对确定性失败 (无障碍违规、崩溃、缺失指标、远超阈值退化) 零重试。
7. **跨版本水位线归因 (`baseline` / `baselineDiff`)**:
   - 历史基线记录 (`history.jsonl`) 携带 `timestamp`、可选 `gitCommit` (纯文件系统零子进程读取) 与 `runtime` 指纹, `--diff` 直接输出回归/改善 delta 与提交区间, 让多轮回归定位到具体提交。

## 3. 多领域演进路线图 (ROADMAP)

- **阶段 1 (现役): Web & HTTP 交付验证器 (`rim`)**:
  - 已完成五大内置探针 (`proto` / `sec` / `perf` / `quality` / `load`)、随包 Lighthouse 与 `axe-core`、单条靶向复测 (`--rule`)、噪声指标边缘串行稳定 (`--noise-retries`)、`owner` / `repro` AI 反馈字段以及带 `gitCommit` 的基线水位线归因。
  - 已对接 `dotAI` 的外环黑盒收敛执行体 (`rim-loop`) 与顶层内外双环上线封板编排 (`launch-gate`), 支持反作弊配置锁与同 git 树哈希双绿验证。
- **阶段 2 (规划): 原生 App 外部黑盒验证器 (独立 CLI 兄弟包)**:
  - 面向 iOS / macOS / Android / 桌面原生客户端, 独立发包封装 `xcrun` / `simctl` / `Instruments` / Accessibility UI 树 / 冷启动耗时 / 掉帧率 / 崩溃日志探针。
  - 复用 External Verifier JSON Protocol v1 的 `verdict`、`probes[]`、`owner`、`repro`、`--rule` 与 `baselineDiff`, 无需重写上层闭环状态机。
- **阶段 3 (规划): 嵌入式与硬件在环验证器 (独立 HIL CLI 兄弟包)**:
  - 面向 MCU / 嵌入式固件与硬件样机, 独立发包封装串口日志断言、固件烧录健康检查、逻辑分析仪时序窗口、功耗计预算上限与看门狗稳定性探针。
  - 复用同一份 JSON 协议 v1, 通过 `owner` 清晰区分固件源码问题 (`app-code`) 与测试治具/供电/连线问题 (`test-env`), 挂入同一套双环封板底座。
- **长期演进原则**:
  - 每个领域的验证器保持独立仓库包、独立依赖边界与硬编码安全护栏;
  - 上层 AI 编排底座只认协议 v1 与确定性 SHA-256 磁盘回执, 不与单一工具实现硬耦合。

## 4. 修订记录

- 2026-12-06: 初版落盘, 固化 `rim` Web 边界、External Verifier JSON Protocol v1 与原生 App / 嵌入式 HIL 兄弟工具演进路线图。
