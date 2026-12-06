# doze (API 主包) 文档

> 文档类型: 产品级文档入口 (两级分层规则见[文档分层协议](../../../docs/designs/docs-layering.md))

`@iyowei/doze` 是跨平台 SSH 远程休眠与睡眠锁诊断引擎的可编程 API 主包, 承载免配置优先的目标解析、可选安全配置持久化、Windows / Linux / macOS 脱离延迟休眠载荷、下线确认轮询与只读唤醒锁诊断; CLI 薄壳见 [doze-cli 文档](../../doze-cli/docs/README.md), 用户向用法见[包 README](../README.md) / [中文 README](../README.zh-CN.md)。

## 包内文档

| 文档                                                                                             | 一句话                                                                               |
| ------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------ |
| [API 面与传输边界设计](designs/doze-api.md)                                                      | 公开导出 API、免配置优先与可选配置 v1、三端脱离延迟休眠载荷及只读唤醒锁解析          |
| [ADR 0037: 跨 OS 远程休眠载荷与 SSH 安全边界](adrs/0037-doze-cross-os-sleep-and-ssh-boundary.md) | 为什么保持与 `wake` 正交拆分、Windows 为何弃用 `rundll32` 改用 P/Invoke 脱离延迟触发 |

## 关联入口

- 仓库级: [仓库文档索引](../../../docs/README.md) / [设计文档索引](../../../docs/designs/README.md) / [ADR 索引](../../../docs/adrs/README.md)
- CLI 包: [doze-cli 文档入口](../../doze-cli/docs/README.md) / [CLI 命令面与输出契约](../../doze-cli/docs/designs/cli-surface.md)
