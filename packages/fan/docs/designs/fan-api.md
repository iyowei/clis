# `@iyowei/fan` API 面与 AppleSMC 传输设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/fan` (见[主包文档入口](../README.md))

## 1. 设计目标

1. 在 Bun 与 Node.js (`>= 22.18.0`) 下提供完全一致的可编程风扇控制 API, 且保持零第三方运行时依赖。
2. 通过可注入的 `FanTransport` 与 `FanStateStore` 抽象把 macOS AppleSMC 真机交互与纯 TypeScript 编排逻辑解耦, 确保单测可在 Linux / Windows / macOS 确定性通过。
3. 最小化权限边界与本地守护 IPC: 读取风扇状态与 `state.json` 无需 root, 直接调用随包分发的原生 Universal Mach-O 助手 (`assets/bin/fan-helper`, `arm64 + x86_64`, 零 Python / Xcode CLT 依赖, 见 [ADR 0026](../adrs/0026-native-macos-c-helper.md)); 首次持久化写入 (`set` / `max` / `min` / `auto` / `setBoostTemp`) 或 `persist install` 仅通过 1 次 `/usr/bin/sudo` 将 `fan-helper` 安装至 `/Library/Application Support/iyowei-fan/fan-helper` 并拉起常驻 root `LaunchDaemon` (`com.iyowei.fan`, 升级自旧版 `fan-daemon.py` 时自动清理迁移), 守护在 `/Library/Application Support/iyowei-fan/fan.sock` (`root:admin`, `0660`, 服务端经 `getpeereid` 校验 `root`/`admin` 调用方, 客户端连接前校验祖先目录及套接字均非符号链接、确为 `S_ISSOCK`、属主 `root` 且非全局可写, 连接后复核对端 `uid=0`) 暴露严格白名单的本地 Unix Domain Socket IPC (仅开放 `ping` 与带硬件范围/温度阈值校验的 `mutate`, 绝不接收文件路径、任意 SMC 键名或可执行代码)。守护就绪后, 后续 `set` / `max` / `min` / `auto` / `setBoostTemp` / `--once` / `apply` 全部经本地 IPC 完成硬件写入与原子落盘, 零重复 `sudo`; 安全校验不通过一律 fail-closed 抛 `PERMISSION_DENIED` 绝不静默降级, 仅在守护未装或套接字缺席 (`ipc_unavailable`) 时按需回退直连 `/usr/bin/sudo` 调用 `fan-helper`。
4. 默认自动记住、全系统积极散热温控、失败回滚与守护联动: `set` / `max` / `min` / `auto` / `setBoostTemp` 默认先预检并读取合并 `/Library/Application Support/iyowei-fan/state.json` (TS 侧与 C 侧均逐级拦截祖先目录符号链接, 若磁盘 `state.json` 已损坏, 持久化写入前置拒绝且不修改硬件或覆盖配置; 只读 `status` 与 `persist: false` 则保留硬件读数并上浮 `STATE_CORRUPT` 告警); 多风扇硬件写入失败或写入成功后写盘失败 (且错误非 `PERMISSION_DENIED`) 时, 会尽最大努力回滚写入前的风扇快照并抛出 `FanError` (TS 写盘失败回滚会在错误中附带明确回滚状态说明, C 直连 `fan-helper smc` 半途失败会静默回滚后透出底层错误); 执行持久化写入 (`set` / `max` / `min` / `auto` 且未传 `persist: false`, 以及固定持久化的 `setBoostTemp`) 时默认幂等确保 `com.iyowei.fan` 原生 `LaunchDaemon` 助手 (`fan-helper`) 与 `plist` 已安装并同步至最新版本 (`persist: false` 临时调速不安装或重载守护, 且守护会自动识别并避让未改写 `state.json` 的 `--once` 临时转速; 守护首次安装或更新重载后会自动复核硬件状态并在漂移时补写; 若守护预同步失败但既有 IPC 守护仍可用则放行本次写入并附带 `DAEMON_SYNC_FAILED` 告警, 无可用 IPC 且被拒权 `PERMISSION_DENIED` 则在改硬件前直接抛错, 直连回退完成改硬件与落盘后再同步失败则保留已一致状态并抛 `FanError`): `set` 与 `min` 默认采用 `strategy: 'floor'` 保底下限模式, 持久化 `auto` 亦接入同一套积极散热策略, 共享 `state.json` 可选字段 `boostTempC` (起始温度, 默认 `45°C`, 可调范围 `30–85°C`) 与 `boostFullTempC` (满速温度, 默认 `63°C`, 可调范围 `35–95°C`, 间隔 `>= 5°C`; 默认策略散热很积极, 用户可随时经 `setBoostTemp` 调整; 核心温度高于起始温度时守护通过 `AppleSMC` `Tp*`/`Te*`/`Tg*`/`TC0D` 或 `IOHIDEventSystemClient` `PMU tdie*` 采样并经非对称 EMA 与迟滞死区沿线性曲线快速上调 `F{i}Tg`, 达到 `boostFullTempC` 即拉满 `maxRpm`, 降温后 `floor` 回落至设定下限、`auto` 降至 `boostTempC - 3°C` 释放回 macOS 自动温控以允许 `0 RPM` 停转; 显式传 `fixed: true` 则写入 `strategy: 'fixed'` 恒定锁速且零温度轮询); 在开机 (`RunAtLoad`)、真实唤醒 (`FullWake` / 开盖) 与后台唤醒升格为用户活跃 (`IOPMUserIsActive == True`) 时恢复设定, 在无外接显示器合盖 (`AppleClamshellState && AppleClamshellCausesSleep`)、系统睡眠 (`kIOMessageSystemWillSleep`) 与无用户活跃的后台维护唤醒 (`DarkWake`: `IOPMUserTriggeredFullWake == False` 且 `IOPMUserIsActive != True`) 期间自动将手动风扇临时切回 `auto` 停转 (外接屏合盖办公与亮屏会话空闲息屏均保留手动转速)。

## 2. AppleSMC 跨代键值契约

不同代际 Mac 的 AppleSMC FourCC 键区分大小写且协议不同 (键不存在时 IOKit 返回 `result = 132` / `0x84` `kSMCKeyNotFound`), 驱动与 `LaunchDaemon` 统一按探测优先级自适应兼容:

| 键       | 类型                     | 方向 | 适用代际与说明                                                                                            |
| -------- | ------------------------ | ---- | --------------------------------------------------------------------------------------------------------- |
| `FNum`   | `ui8 `                   | 只读 | 系统风扇数量; 无风扇机型 (如 MacBook Air) 缺失 (`132`) 或为 `0` 时返回空列表并映射为 `SMC_UNAVAILABLE`    |
| `F{i}Ac` | `flt ` / `fpe2`          | 只读 | 第 `i` 把风扇当前实际转速 (RPM, Apple Silicon 小端 `flt `, 经典 Intel 大端 14.2 定点 `fpe2`)              |
| `F{i}Mn` | `flt ` / `fpe2`          | 只读 | 第 `i` 把风扇最小允许转速                                                                                 |
| `F{i}Mx` | `flt ` / `fpe2`          | 只读 | 第 `i` 把风扇最大允许转速                                                                                 |
| `F{i}Tg` | `flt ` / `fpe2`          | 读写 | 第 `i` 把风扇目标转速 (只读固件缺失 `F{i}Tg` 时读取回退为 `F{i}Ac`)                                       |
| `F{i}md` | `ui8 `                   | 读写 | Apple M5 系列单扇模式键: `0` = 系统自动 (`auto`), `1` = 手动 (`manual`)                                   |
| `F{i}Md` | `ui8 ` / `flag`          | 读写 | Apple M1–M4 及 T2 / 后期 Intel 单扇模式键: `0` 或 `3` (`thermalmonitord` 托管) = `auto`, `1` = `manual`   |
| `Ftst`   | `ui8 ` / `flag`          | 读写 | M3/M4 等固件温控解锁键: `F{i}Md` 被锁定在 `3` 时先写 `Ftst = 1` 请求让权, 全部风扇恢复 `auto` 后写回 `0`  |
| `FS! `   | `ui16` / `hex_` / `{fds` | 读写 | 经典 Intel Mac 全局强制风扇位掩码 (无 `F{i}md`/`F{i}Md` 时回退): 第 `i` 位 (`1 << i`) 为 `1` 表示手动模式 |

> 注: C 侧 (`smc.c`、`daemon.c`、`thermal.c`) 对风扇键索引统一采用十六进制大写格式 `F%X*` (与 AppleSMC 规范一致, 兼容 `> 9` 槽位)。

## 3. 公开 API

- `createFanController(options?)`: 返回 `{ status, set, max, min, auto, apply, setBoostTemp }` (其中 `set` / `min` 支持 `fixed?: boolean`, 默认 `false` 对应 `ManualControlStrategy = 'floor'`; `setBoostTemp({ temp, fullTemp? })` 更新或重置 `state.json` 中的 `boostTempC` 与 `boostFullTempC`; `options.locale?: FanLocale` 控制返回告警与错误语言), 所有方法返回结构化 `FanStatusReport` (`{ fans, hotspotTempC?, macsFanControlRunning, warnings, persisted?, didPersist?, daemonAction?, daemonMigratedFromLegacy? }`, 其中 `warnings[].code` 含 `FAN_CLAMPED` / `MACS_FAN_CONTROL_RUNNING` / `STATE_CORRUPT` / `EXTERNAL_AUTO_OVERRIDE` / `DAEMON_SYNC_FAILED`)。
- `createAppleSmcTransport(overrides?)`: 默认通过随包原生 Universal Mach-O 助手 (`fan-helper`) 与 `/usr/bin/sudo` 调用 macOS `IOKit` 访问 `AppleSMC` (支持 `nonInteractive?: boolean`; 另导出 `resolveNativeHelperPath`、`FAN_HELPER_BIN_NAME`、`MACOS_SUDO_BIN`、`MACOS_PGREP_BIN`; 历史上保留的 `MACOS_PYTHON3_BIN` 常量与 `python3Bin` 选项均已标为 `@deprecated`, 不再参与运行期调用)。
- `createMacOsDaemonIpc(deps?)` / `resolveDaemonSocketPath` / `isIpcUnavailableError` / `DEFAULT_DAEMON_SOCKET_PATH` / `IPC_PROTOCOL_VERSION`: 免 `sudo` 的受控 Unix Domain Socket 同步 IPC 客户端 (`v=1` 封闭白名单协议 + 双向属主/对端 `getpeereid` 认证 + fail-closed 安全拦截; 守护睡眠/暂停态拒写返回 `DAEMON_FAILED` 且 `reason: 'daemon_suspended'`, 不回退 `sudo`)。
- `readPersistedState` / `mergePersistedState` / `createMacOsFanStateStore` / `DEFAULT_FAN_DIR` / `DEFAULT_FAN_STATE_PATH` / `getEnvSourcedStatePath` / `isEnvSourcedStateStore`: 无符号链接校验、跨风扇合并读写 `/Library/Application Support/iyowei-fan/state.json` (`v1`; 其中 `createMacOsFanStateStore` 支持 `nonInteractive?: boolean`), 持久化守护 IPC 与 `root`/`sudo` 落盘均拒绝 `FAN_STATE_PATH` 环境变量覆盖 (`untrusted_env_path`)。
- `ensurePersistDaemon` / `getPersistDaemonStatus` / `installPersistDaemon` / `uninstallPersistDaemon` / `buildLaunchDaemonPlist` 及系统路径常量 (`FAN_DAEMON_LABEL` / `DEFAULT_PLIST_PATH` / `DEFAULT_DAEMON_SCRIPT_PATH` / `LEGACY_DAEMON_SCRIPT_PATH` / `DEFAULT_DAEMON_LOG_PATH` / `MACOS_LAUNCHCTL_BIN`): 管理并幂等同步 `/Library/LaunchDaemons/com.iyowei.fan.plist` 守护服务与本地 IPC 套接字 (`installPersistDaemon` / `uninstallPersistDaemon` / `ensurePersistDaemon` 支持 `nonInteractive?: boolean`, `uninstallPersistDaemon({ purgeState?: boolean })` 可选同步清除 `state.json` 与 `/var/log/iyowei-fan.log` 并 `rmdir` 空支持目录; `PersistDaemonStatus` 暴露 `socketPath` / `ipcReady`, 并在读取 `state.json` 失败时通过 `stateError` 暴露诊断信息; 特权守护装卸/同步拒绝 `FAN_STATE_PATH` / `FAN_SOCKET_PATH` 环境变量覆盖 `untrusted_env_path`)。
- `parseSpeedSpec` / `resolveTargetRpm` / `computePercent`: 纯函数转速解析与区间夹逼。
- `parseBoostTempSpec` / `parseBoostFullTempSpec` / `parseBoostRangeSpec` / `computeThermalBoostRpm` / `resolveBoostTempC` / `resolveBoostFullTempC` / `defaultBoostFullForStart` / `isValidBoostTempC` / `isValidBoostFullTempC` / `normalizeBoostTempC` / `formatTempValue` 及类型 `BoostTempSpec` / `BoostRangeSpec` / `SetBoostTempOptions` 与常量 `DEFAULT_BOOST_TEMP_C` (`45`) / `MIN_BOOST_TEMP_C` (`30`) / `MAX_BOOST_TEMP_C` (`85`) / `DEFAULT_BOOST_FULL_TEMP_C` (`63`) / `MIN_BOOST_FULL_TEMP_C` (`35`) / `MAX_BOOST_FULL_TEMP_C` (`95`) / `MIN_BOOST_SPAN_C` (`5`) / `DEFAULT_BOOST_SPAN_C` (`18`) / `TEMP_BOOST_FULL_C` (`63`) / `AUTO_RELEASE_HYSTERESIS_C` (`3`): 纯函数积极散热起始/满速双阈值解析 (可调范围: 起始温度 `30–85°C`、满速温度 `35–95°C`、间隔 `>= 5°C`, 支持单参、`start..full`、`°C`/`℃`/`c` 与 `0.1°C` 精度及 `'default'` / `'reset'`) 与线性温控曲线计算。
- `FanLocale` / `formatFanErrorFromDetails` / `formatSystemErrorDetail`: 源头原生双语 (`'zh' | 'en'`) 与基于结构化 `FanErrorDetails` 的错误文案渲染原语 (详见 [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md))。
- `FanError` / `isFanError`: 统一结构化错误, 错误码包括 `UNSUPPORTED_PLATFORM`、`SMC_UNAVAILABLE`、`SMC_COMMAND_FAILED`、`INVALID_FAN_INDEX`、`INVALID_SPEED`、`INVALID_TEMPERATURE`、`PERMISSION_DENIED`、`STATE_CORRUPT`、`DAEMON_FAILED`。

## 4. 关联专篇

- [电源状态机与积极散热温控设计](power-and-thermal-control.md): `LaunchDaemon` 电源状态机、`auto` + `floor` 线性积极散热曲线 (默认 `45°C -> 63°C`)、非对称 EMA、`--once` `detached` 避让与 4 次失温 fail-safe;
- [本地守护 IPC 与状态存储安全设计](daemon-ipc-and-state-security.md): `fan.sock` `v=1` 白名单协议、`getpeereid` 双向验真、16 KiB / 2.0s Slowloris 防护、fail-closed 与 `state.json` 原子校验/硬件回滚;
- [ADR 0026](../adrs/0026-native-macos-c-helper.md): 为什么用纯 C11 Universal Mach-O 助手取代 `/usr/bin/python3`。
