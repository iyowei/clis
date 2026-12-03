# 依赖方向纪律 (Dependency Direction)

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [包分类与发布协议](package-classification.md)

## 契约

集合内各包之间的依赖构成**有向无环图**, 且方向受限:

| 允许                    | 说明                                                    |
| ----------------------- | ------------------------------------------------------- |
| CLI 工具 → 公开库       | 常规分层: 工具使用库                                    |
| CLI 工具 → 仓内私有库   | 同上                                                    |
| 公开库 → 公开库         | 允许, 但保持浅 (深度 ≤ 2); 出现更深的链条, 先提炼中间层 |
| 仓内私有库 → 公开库     | 允许                                                    |
| 仓内私有库 → 仓内私有库 | 允许, 须保持无环                                        |

**禁止**:

- 公开库 → CLI 工具 (库不得反向依赖工具);
- 仓内私有库 → CLI 工具 (同上);
- 公开库 / CLI 工具 → 仓内私有库 (运行期 `dependencies` / `peerDependencies` / `optionalDependencies`): 公开包发布到 npm 后, 下游消费者无法解析未发布的仓内私有库; 仅构建期零外部依赖打包的场景可置于 `devDependencies`;
- CLI 工具 ↔ CLI 工具 (工具之间禁止互相依赖, 出现共享需求时把共享部分**抽成一个库**)。

除上述「公开库构建期 `devDependencies`」例外外, 规则对 `dependencies`、`devDependencies`、`peerDependencies` 与 `optionalDependencies` 一视同仁: 测试期的跨工具引用同样禁止。

## 理由

- **独立发布**: 工具与库按各自的提交记录判定版本发布 (multi-release 按包独立); 反向依赖会让工具的发布被库的发布节奏绑架;
- **独立回滚**: 每个包的改动可单独回退, 不牵动其他包的历史;
- **脚手架可裁剪**: 生成新项目时按档裁剪包, 方向单一的依赖图裁剪后仍自洽 (见[能力分档](capability-tiers.md));
- **认知负担**: 单向依赖让「谁可以动、动了影响谁」一看便知。

## 执行 (已落地)

本仓已实现物理**依赖方向闸门** (`scripts/lint-dependency-direction.ts` 与单测 `scripts/lint-dependency-direction.test.ts`): 扫描全仓 `package.json` 的内部依赖 (覆盖 `dependencies` / `devDependencies` / `peerDependencies` / `optionalDependencies`), 对照上表核对方向、无环约束、公开库 (含暂标 `private: true` 的双包主包) 最大深度 2 及公开库运行期禁依私有库, 违规即亮红灯。该闸门已作为 `lint:deps` 挂载进 `scripts/ci.ts` 验证组, 在标准档 / 增强档启用、核心档按裁剪点摘除 (见[能力分档](capability-tiers.md))。

## 例外

破例必须先在[技术债登记](tech-debt.md)记一笔 (含理由与解除条件), 再引入依赖; 无登记的破例视为违规。

## 修订记录

| 日期       | 修订                                                                                               |
| ---------- | -------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 允许/禁止矩阵、理由、执行机制与例外路径                                                      |
| 2026-11-21 | 补齐 `peerDependencies` / `optionalDependencies`、禁止公开库运行期依赖仓内私有库与私有库间无环规则 |
| 2026-12-03 | Rule 5 补齐 CLI 包运行期禁依仓内私有库 (`fromKind === 'cli'`), 阻断发布后无法解析私库风险          |
