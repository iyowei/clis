# ADR 0034: strict 防假绿 SKIP 策略与 --lang 唯一锁定

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-06
> **决策者**: 沈委
> **标签**: [产品, 契约, 质量门禁]
> **影响范围**: [packages/site-gate, packages/site-gate-cli]

## 上下文与问题

在将各仓库散落的审计脚本收拢为统一质量门禁 CLI 时, 有两类极易埋雷的语义漂移必须从第一天起钉死:

1. **CI 严格门禁中的「假绿 (False Green)」漏洞**: 在旧脚本中, 当某个 Lighthouse 类别因为页面异常、脚本超时或 `lhr.runtimeError` 返回 `score: null` 时, 或当某项门禁因环境条件缺失被静默跳过 (`skip`), 甚至当过滤参数误配导致实际执行了 `0` 项检查时, 粗放的比较逻辑很容易让 `--strict` 仍然退出 `0`, 把故障悄悄放行到生产环境。
2. **语言旗标的历史包袱 (`--locale` vs `--lang`)**: 旧的 `blank` / `fdm` 脚本使用 `--locale=zh`, 而本仓全套 CLI 在 [ADR 0028](../../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md) 与 [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md) 中已通过 `@iyowei/cli-i18n` 与 `lint:cli` 物理统一为 `--lang <system|en|zh>`。是否需要在新工具中保留 `--locale` 兼容别名?

## 放弃掉的替代方案

**[方案 A: `--strict` 下忽略 `skip` / `null` 得分项, 仅拦截显式数值低于阈值的项]**

放弃理由: 这等于给质量门禁开了后门。一旦 CI runner 出现页面加载中断、Lighthouse 内部 `runtimeError` 或某个必检项意外跳过, 门禁反而报绿灯, 失去 `--strict` 的全部意义。

**[方案 B: 同时支持 `--lang` 与 `--locale` 双别名做向后兼容]**

放弃理由: `site-gate` 是全新工具, 不存在已发布的外部 1.x 用户契约。保留两套同义旗标只会让帮助页、参数冲突优先级、文档示例与 AI Agent 调用产生长期歧义, 明确背离「锁定唯一标准参数名、不做兼容补丁」的决策。

## 决策与理由

1. **`--strict` 防假绿 `SKIP` 裁定契约**:
   - 门禁报告将检查项状态明确区分为五态:
     - `pass`: 已实际执行且满足阈值/断言;
     - `warn`: 已实际执行且命中非阻断提醒;
     - `fail`: 已实际执行且未达标或报错;
     - `skip`: 原本启用但运行期未能产出有效结果 (例如 Lighthouse 某类别 `score === null`、存在 `lhr.runtimeError`、关键指标 `NaN` 或运行期前置条件缺席);
     - `disabled`: 由调用方显式关闭 (例如 `--skip smoke` / `--only http` 或配置 `enabled: false`)。
   - 在 `--strict` 模式下:
     - 任一 `fail` 立即触发退出码 `1`;
     - 任一未在 `strictAllowSkip` 中显式豁免的 `skip` 一律升级为失败 (`SKIP_IN_STRICT_MODE`), 退出码 `1`;
     - 若整次运行实际执行检查数 (`pass + warn + fail`) 为 `0`, 一律以 `NO_CHECKS_EXECUTED` 判红退出 `1`。
   - 显式 `disabled` 项不计为意外 `skip`, 但必须在人类终端摘要与 `--json` 报告中明文列示, 拒绝隐形裁剪。
2. **永久锁定 `--lang`, 明确拒绝 `--locale`**:
   - CLI 层唯一语言选项锁定为 `--lang <system|en|zh>` (同时支持 `--lang=en`), 由 `@iyowei/cli-i18n` 统一前置剥离并遵循四层优先级 (`--lang` > `SITE_GATE_LANG` > `CLIS_LANG` > `~/.config/site-gate/lang.json` > OS 系统语言)。
   - 解析出的 `locale` (`'zh' | 'en'`) 同时驱动终端输出、API 原生双语消息与 Lighthouse 内部报告语言。
   - 不做任何 `--locale` 兼容别名; 传入 `--locale` 必须稳定以 `INVALID_ARGUMENT` 失败并退出 `1`, 由单元测试与契约测试永久守门。

## 后果与权衡取舍

**正面收益**:

- `--strict` 成为可信赖的发布守门人, 彻底封堵空跑、静默跳过与 `null` 得分造成的假绿风险;
- 全仓 6 个 CLI 共享完全一致的 `--lang` 契约与 `lint:cli` 零 CJK 校验, 命令面干净无历史噪音。

**代价**:

- 从旧 `scripts/lighthouse.ts` 迁移至 `site-gate` 时, 若有脚本曾传 `--locale=en`, 需显式改为 `--lang en` (本仓受管项目 `blank` 与 `fdm` 在迁移时已同步完成切换)。

## 关联引用

- 跨 CLI 公共契约与 JSON 信封: [ADR 0028](../../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md)
- API 主包原生双语与 SIGINT 分流契约: [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md)
- `site-gate` 命令面与 JSON 输出口径: [CLI 命令面与输出契约](../../../site-gate-cli/docs/designs/cli-surface.md)
