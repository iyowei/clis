# fan (API 主包与产品文档)

> 文档类型: 包级文档入口 (两级分层规则见[文档分层协议](../../../docs/designs/docs-layering.md))

`@iyowei/fan` 是 Mac 风扇读取与手动控制器的可编程 API 主包, 封装 AppleSMC IOKit 风扇读写、转速限幅、状态持久化、LaunchDaemon 开机唤醒恢复与 Macs Fan Control 冲突探测; CLI 包 (`@iyowei/fan-cli`, 命令 `fan`) 是其参数解析与终端渲染薄壳。用户向用法见[包 README](../README.md) / [中文 README](../README.zh-CN.md)。

## 包内设计

| 文档                                                                    | 一句话                                                                                                                                                            |
| ----------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [API 面与 SMC 传输契约](designs/fan-api.md)                             | 公开导出符号、跨代 AppleSMC 键值映射 (`FNum`/`F*Ac`/`F*Tg`/`F*Mn`/`F*Mx`/`F*md`/`F*Md`/`Ftst`/`FS! `) 与错误码契约                                                |
| [电源状态机与积极散热温控](designs/power-and-thermal-control.md)        | `LaunchDaemon` 电源状态机 (`DarkWake`/`FullWake`/合盖)、`auto`/`floor` 默认 `45°C -> 63°C` 可配置线性积极散热曲线、非对称 EMA、`--once` 避让与 4 次失温 fail-safe |
| [本地守护 IPC 与状态存储安全](designs/daemon-ipc-and-state-security.md) | `fan.sock` `v=1` 白名单协议、`getpeereid` 双向验真、16 KiB / 2.0s 防护、fail-closed 与 `state.json` 原子回滚                                                      |

## 产品 ADR

| 编号                                       | 标题                                                                    | 状态   | 日期       |
| ------------------------------------------ | ----------------------------------------------------------------------- | ------ | ---------- |
| [0026](adrs/0026-native-macos-c-helper.md) | `@iyowei/fan` 采用纯 C Universal Mach-O 原生助手取代 `/usr/bin/python3` | 已接受 | 2026-12-03 |

## 关联入口

- 仓库级: [仓库文档总索引](../../../docs/README.md) / [仓级设计索引](../../../docs/designs/README.md)
- CLI 薄壳包: [fan-cli 文档](../../fan-cli/docs/README.md) / [命令面设计](../../fan-cli/docs/designs/cli-surface.md)
