# 电源状态机与保底下限温控设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/fan` (见 [主包文档入口](../README.md))

手动锁死风扇转速在日常使用 MacBook 时有两个绕不开的麻烦: 合盖放进背包或半夜触发后台维护唤醒时, 如果风扇还在全速转, 既吵又耗电; 反过来如果设了一个偏低的静音转速 (比如 30%), 一旦跑编译或渲染让芯片温度飙升, 死锁低转速又会让机器过热降频。

`com.iyowei.fan` 常驻 `LaunchDaemon` (macOS 系统级后台守护进程, 由 `fan-helper daemon` 承载) 把这两件事收进同一套 `CFRunLoop` 事件循环里 (`packages/fan/native/daemon.c` 与 `thermal.c`), 一边盯住系统电源状态, 一边做带保底下限的自适应温控。

## `LaunchDaemon` 电源状态机

守护启动后会向 macOS `IOKit` 注册两路通知: 一路是 `IORegisterForSystemPower` (`kIOMessageCanSystemSleep`、`kIOMessageSystemWillSleep`、`kIOMessageSystemHasPoweredOn`), 另一路是针对 `IOPMrootDomain` (macOS 电源管理根节点) 的 `kIOGeneralInterest` 属性变化通知。

每次电源事件或属性变化都会触发 `daemon_reconcile()`, 按下面三条规则判断是否应该暂停手动控制并切回系统 `auto`:

1. **正在进入系统睡眠 (`system_sleeping`)**: 收到 `kIOMessageSystemWillSleep` 后立即释放所有手动风扇并允许睡眠继续。
2. **无外接显示器合盖 (`clamshell-closed`)**: 读取 `AppleClamshellState == 1` 且 `AppleClamshellCausesSleep != 0` 时立即切回 `auto`。当用户合盖接外接显示器办公 (Clamshell 模式) 时, 系统会把 `AppleClamshellCausesSleep` 置为 `0`, 这时守护继续保留手动转速。
3. **后台维护唤醒 (`DarkWake`)**: macOS 睡眠期间会悄悄醒来收邮件或做 Time Machine 备份, 这叫 `DarkWake` (`IOPMUserTriggeredFullWake != 1` 且 `IOPMUserIsActive != 1`)。醒来先等 `0.5s` 让电源域属性落稳再判定: 如果是 `DarkWake`, 风扇保持 `auto` 不吵人; 等用户掀盖或敲键盘亮屏, 电源域升格为 `FullWake` (`IOPMUserIsActive == 1` 或 `IOPMUserTriggeredFullWake == 1`), `on_interest_cb` 会立刻把 `state.json` 里的手动设定恢复回去。亮屏状态下仅仅息屏 (Display Sleep) 不会触发暂停。

从睡眠恢复 (`apply_saved_state`) 时, 部分 Mac 的 AppleSMC 刚上电会短暂拒绝写入, 所以守护最多重试 10 次 (每次间隔 `0.5s`)。重试间隙如果系统又合盖或休眠, 会立刻中止恢复并重新放回 `auto`。

## `floor` 保底曲线与非对称 EMA

`fan set` 和 `fan min` 默认写入 `strategy: 'floor'` (保底下限模式, 除非用户显式传 `--fixed` 锁死恒定转速)。这个模式下, 用户设定的转速只是**最低下限**, 机器凉快时稳稳守在下限保持安静, 核心温度一上来就自动抬高转速帮着散热。

温度采样每 `2.5s` 跑一轮 (`THERMAL_POLL_SEC = 2.5`), 依次探测 `AppleSMC` 热点键 (`Tp*` / `Te*` / `Tg*` / `TC0D`) 或 `IOHIDEventSystemClient` (`PMU tdie*`)。拿到原始温度后先过一层**非对称 EMA (指数移动平均)** (`update_ema_temp`):

- **升温快跟 (`alpha = 0.55`)**: `raw_temp > ema_temp` 时权重高, 芯片突然跑满负载能快速响应;
- **降温缓落 (`alpha = 0.25`)**: `raw_temp <= ema_temp` 时权重低, 避免温度在临界点上下抖动导致风扇转速来回拉锯。

平滑后的温度 `ema_temp` 喂给 `compute_floor_boost_rpm()` 计算目标转速:

- `<= 65.0°C` (`TEMP_BOOST_START`): 直接维持用户的 `floor_rpm`;
- `>= 92.0°C` (`TEMP_BOOST_FULL`): 直接拉满风扇最大允许转速 `maxRpm`;
- `65.0°C ~ 92.0°C` 之间: 先归一化 `x = (temp_c - 65.0) / 27.0`, 再走一条先缓后陡的二次混合曲线:

```text
ratio = 0.35 * x + 0.65 * x^2
thermal_rpm = minRpm + ratio * (maxRpm - minRpm)
target = max(thermal_rpm, clamped_floor)
```

为了减少无意义的 SMC 写操作, 守护还加了**迟滞死区**: 目标转速贴近下限或上限边缘时死区收窄到 `5.0` RPM (确保能稳稳落回下限或顶满), 中间区间死区放宽到 `60.0` RPM。

## `--once` 临时转速避让 (`detached`)

用户有时会先开着持久化 `floor` (比如 30%), 然后临时跑一句 `fan set 80% --once` (`persist: false`) 压测一会儿。因为 `--once` 不改写磁盘上的 `state.json`, 如果守护傻傻地每 `2.5s` 读 `state.json` 覆盖硬件, 用户的临时转速瞬间就会被冲掉。

`thermal.c` 用每把风扇独立的 `detached[i]` 标记解决这个问题:

- 通过 IPC 下发 `persist: false` 且未传 `reattach` 时, 守护直接把对应风扇标为 `detached[i] = true`, 后续温控轮询自动跳过它;
- 即使临时调速走的是外部通道 (如直接 `sudo` 或第三方工具), 只要轮询发现当前 `F{i}Tg` 偏离守护上次写入值超过 `35.0` RPM, 或风扇被切回 `auto`, 也会自动进入 `detached` 避让;
- 什么时候重新接管? 两种情况: 要么 `state.json` 的纳秒级修改时间 (`mtime_ns`) 变了 (说明用户跑了一次新的持久化命令), 要么用户手动把转速调回距离 `floor_rpm` `25.0` RPM 以内, 守护就会顺势接回管辖。

## 连续 4 次失温 fail-safe

如果温度传感器在极端情况下突然读不到了 (比如驱动异常或休眠唤醒瞬间传感器掉线), 守护不会让风扇傻傻停在低转速闷烧。

`update_ema_temp` 连续 `4` 轮 (`MAX_CONSECUTIVE_TEMP_MISSES = 4`, 约 `10s`) 拿不到有效温度读数时, 会判定温度链路失效: 守护主动把所有自己托管的 `floor` 风扇切回系统 `auto` (交还 macOS `thermalmonitord` 接管), 记录 `temp_fail_safe_released = true` 并打日志告警, 同时跳过已经 `detached` 的风扇。等后续任意一轮重新读到合法温度, fail-safe 标志自动清除并恢复温控。

## 修订记录

| 日期       | 修订说明                                                             |
| ---------- | -------------------------------------------------------------------- |
| 2026-12-03 | 初版: 依据 `native/daemon.c`、`native/thermal.c` 与 `thermal.h` 整理 |
