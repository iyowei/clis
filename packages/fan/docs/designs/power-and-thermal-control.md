# 电源状态机与积极散热温控设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/fan` (见 [主包文档入口](../README.md))

手动锁死风扇转速在日常使用 MacBook 时有两个绕不开的麻烦: 合盖放进背包或半夜触发后台维护唤醒时, 如果风扇还在全速转, 既吵又耗电; 反过来如果设了一个偏低的静音转速 (比如 30%) 或保留 `auto` 等待 macOS 迟缓的默认温控介入, 一旦跑编译或渲染让芯片温度飙升, 机器就容易提前闷热降频。

`com.iyowei.fan` 常驻 `LaunchDaemon` (macOS 系统级后台守护进程, 由 `fan-helper daemon` 承载) 把这两件事收进同一套 `CFRunLoop` 事件循环里 (`packages/fan/native/daemon.c` 与 `thermal.c`), 一边盯住系统电源状态, 一边对 `floor` 保底模式与持久化 `auto` 模式执行可配置阈值的积极散热温控。

## `LaunchDaemon` 电源状态机

守护启动后会向 macOS `IOKit` 注册两路通知: 一路是 `IORegisterForSystemPower` (`kIOMessageCanSystemSleep`、`kIOMessageSystemWillSleep`、`kIOMessageSystemHasPoweredOn`), 另一路是针对 `IOPMrootDomain` (macOS 电源管理根节点) 的 `kIOGeneralInterest` 属性变化通知。

每次电源事件或属性变化都会触发 `daemon_reconcile()`, 按下面三条规则判断是否应该暂停手动控制并切回系统 `auto`:

1. **正在进入系统睡眠 (`system_sleeping`)**: 收到 `kIOMessageSystemWillSleep` 后立即释放所有手动风扇并允许睡眠继续。
2. **无外接显示器合盖 (`clamshell-closed`)**: 读取 `AppleClamshellState == 1` 且 `AppleClamshellCausesSleep != 0` 时立即切回 `auto`。当用户合盖接外接显示器办公 (Clamshell 模式) 时, 系统会把 `AppleClamshellCausesSleep` 置为 `0`, 这时守护继续保留手动转速。
3. **后台维护唤醒 (`DarkWake`)**: macOS 睡眠期间会悄悄醒来收邮件或做 Time Machine 备份, 这叫 `DarkWake` (`IOPMUserTriggeredFullWake == 0` 且 `IOPMUserIsActive != 1`, 属性缺失时不误判为 `DarkWake`)。醒来先等 `0.5s` 让电源域属性落稳再判定: 如果是 `DarkWake`, 风扇保持 `auto` 不吵人; 等用户掀盖或敲键盘亮屏, 电源域升格为 `FullWake` (`IOPMUserIsActive == 1` 或 `IOPMUserTriggeredFullWake == 1`), `on_interest_cb` 会立刻把 `state.json` 里的手动设定恢复回去。亮屏状态下仅仅息屏 (Display Sleep) 不会触发暂停。

从睡眠恢复 (`apply_saved_state`) 时, 部分 Mac 的 AppleSMC 刚上电会短暂拒绝写入, 所以守护最多重试 10 次 (每次间隔 `0.5s`)。重试间隙如果系统又合盖或休眠, 会立刻中止恢复并重新放回 `auto`。在上述睡眠态 (`is_sleeping`) 期间, 本地 IPC 拒绝一切 `mutate` 写入; 合盖/后台唤醒暂停态 (`is_suspended`) 期间拒绝手动锁速但放行 `auto` / 纯 `boostTempC` / `boostFullTempC` 曲线更新, 均返回 `DAEMON_FAILED` (`reason: 'daemon_suspended'`, 客户端不回退 `sudo`)。

## 积极散热曲线 (`auto` + `floor`)、可配置双阈值与非对称 EMA

`fan set` 和 `fan min` 默认写入 `strategy: 'floor'` (保底下限模式, 除非用户显式传 `--fixed` 锁死恒定转速), `fan auto` 写入 `mode: 'auto'`。两种持久化模式共享同一套**积极散热温区双阈值** (**默认策略散热很积极**, 用户可随时通过 `fan boost` 自行调整, 如 `fan boost 55 80`): `state.json` v1 可选字段 `boostTempC` (起始温度, 默认 `45.0°C` = `FAN_DEFAULT_BOOST_TEMP_C`, 可调范围 `30–85°C`) 与 `boostFullTempC` (满速温度, 默认 `63.0°C` = `FAN_DEFAULT_BOOST_FULL_TEMP_C`, 可调范围 `35–95°C`, 且要求最小间隔 `boostFullTempC >= boostTempC + 5.0°C` = `FAN_MIN_BOOST_SPAN_C`); 均可通过 `fan boost [start [full]|start..full|default]` 自定义; 若读取旧版 (`@iyowei/fan@1.8.0`) 仅保存高 `boostTempC` (`> 58°C`) 且缺省 `boostFullTempC` 的 `state.json`, 解析器自动按 `min(95, boostTempC + 18)` 顺延满速温度以保持向后兼容:

- **`floor` 模式 (`set` / `min`)**: 低温时稳稳守在用户设定的 `floor_rpm`, 核心温度超过 `boostTempC` 就沿线性曲线加速至 `boostFullTempC` 满速, 降温后回落至下限;
- **持久化 `auto` 模式 (`fan auto`)**: 低温空闲时保持 macOS 原生自动温控 (允许降至 `0 RPM` 停转); 核心温度超过 `boostTempC` 时守护自动介入 (`auto_active[i] = true`) 沿同一线性曲线积极提速散热, 降温至 `boostTempC - 3.0°C` (`TEMP_AUTO_HYSTERESIS = 3.0`, 默认 `42.0°C`) 以下时重新交还 macOS 原生 `auto` 并按需清零 `Ftst` (3°C 回差防止临界点反复启停); 执行 `fan auto` 或 `fan boost` 时若当前核心温度已高于阈值, 守护/控制器会立刻执行对应提速或释放, 无需等待下个轮询周期;
- **`--fixed` / `max` / `--once`**: 不参与积极散热提速 (`--fixed` 与 `max` 零温度轮询, `--once` 进入 `detached` 避让)。

温度采样每 `2.5s` 跑一轮 (`THERMAL_POLL_SEC = 2.5`), 依次探测 `AppleSMC` 热点键 (`Tp*` / `Te*` / `Tg*` / `TC0D`) 或 `IOHIDEventSystemClient` (`PMU tdie*`)。拿到原始温度后先过一层**非对称 EMA (指数移动平均)** (`update_ema_temp`):

- **升温快跟 (`alpha = 0.55`)**: `raw_temp > ema_temp` 时权重高, 芯片突然跑满负载能快速响应;
- **降温缓落 (`alpha = 0.25`)**: `raw_temp <= ema_temp` 时权重低, 避免温度在临界点上下抖动导致风扇转速来回拉锯。

平滑后的温度 `ema_temp` 与生效双阈值 `boost_start` (`state_resolve_boost_temp_c`)、`boost_full` (`state_resolve_boost_full_temp_c`) 喂给 `compute_thermal_boost_rpm()` 计算目标转速 (`auto` 模式下 `floor_rpm = minRpm`):

- `<= boost_start` (默认 `45.0°C`): `floor` 维持用户 `floor_rpm`; `auto` 在未激活态保持系统 `auto`, 在已激活态于 `(boost_start - 3.0°C, boost_start]` 迟滞带内缓守 `minRpm`, 降至 `<= boost_start - 3.0°C` 释放回系统 `auto`;
- `>= boost_full` (默认 `63.0°C`, `TEMP_BOOST_FULL` = `FAN_DEFAULT_BOOST_FULL_TEMP_C`): 直接拉满风扇最大允许转速 `maxRpm`;
- `boost_start ~ boost_full` 之间: 走陡峭均匀的线性提速曲线:

```text
ratio = (temp_c - boost_start) / (boost_full - boost_start)
thermal_rpm = minRpm + ratio * (maxRpm - minRpm)
target = max(thermal_rpm, clamped_floor)
```

为了减少无意义的 SMC 写操作, 守护还加了**迟滞死区**: 目标转速贴近下限或上限边缘时死区收窄到 `5.0` RPM (确保能稳稳落回下限或顶满), 中间区间死区放宽到 `60.0` RPM。

## `--once` 临时转速避让 (`detached`)

用户有时会先开着持久化 `floor` (比如 30%), 然后临时跑一句 `fan set 80% --once` (`persist: false`) 压测一会儿。因为 `--once` 不改写磁盘上的 `state.json`, 如果守护傻傻地每 `2.5s` 读 `state.json` 覆盖硬件, 用户的临时转速瞬间就会被冲掉。

`thermal.c` 用每把风扇独立的 `detached[i]` 标记解决这个问题:

- 通过 IPC 下发 `persist: false` 且未传 `reattach` 时, 守护直接把对应风扇标为 `detached[i] = true` 并清除 `auto_active[i]`, 后续温控轮询自动跳过它;
- 即使临时调速走的是外部通道 (如直接 `sudo` 或第三方工具), 只要轮询发现当前 `F{i}Tg` 偏离守护上次写入值超过 `35.0` RPM, 或风扇模式与守护托管态不一致, 也会自动进入 `detached` 避让;
- 什么时候重新接管? `state.json` 的纳秒级修改时间 (`mtime_ns`) 变更且条目改变、`fan apply` 显式传 `reattach: true`、睡眠/合盖唤醒重载, 或 `floor` 模式下手动转速回到距离 `floor_rpm` `25.0` RPM 以内, 守护都会重新接回管辖。

## 连续 4 次失温 fail-safe

如果温度传感器在极端情况下突然读不到了 (比如驱动异常或休眠唤醒瞬间传感器掉线), 守护不会让风扇傻傻停在低转速闷烧。

`update_ema_temp` 连续 `4` 轮 (`MAX_CONSECUTIVE_TEMP_MISSES = 4`, 约 `10s`) 拿不到有效温度读数时, 会判定温度链路失效: 守护主动把所有自己托管的手动风扇 (`floor` 及正处于 `auto_active` 提速中的 `auto` 风扇) 切回系统 `auto` (交还 macOS `thermalmonitord` 接管), 记录 `temp_fail_safe_released = true` 并打日志告警, 同时跳过已经 `detached` 的风扇。磁盘 `state.json` 损坏或被删除时亦执行同样的 fail-safe 释放。等后续任意一轮重新读到合法温度, fail-safe 标志自动清除并恢复温控。

## 修订记录

| 日期       | 修订说明                                                                                                                                                         |
| ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-03 | 初版: 依据 `native/daemon.c`、`native/thermal.c` 与 `thermal.h` 整理                                                                                             |
| 2026-12-06 | 全系统默认积极散热曲线收敛为线性 `45°C -> 63°C` 满速并覆盖 `auto` 模式 (3°C 迟滞释放), 支持 `state.json` `boostTempC` / `boostFullTempC` 双阈值 (最小跨度 `5°C`) |
