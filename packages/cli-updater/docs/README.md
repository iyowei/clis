# cli-updater (仓内自更新与自卸载共享引擎) 文档

> 文档类型: 包级文档入口 (两级分层规则见 [文档分层协议](../../../docs/designs/docs-layering.md))

`@iyowei/cli-updater` 是仓内全部 CLI 工具共用的自更新 (`update`) 与自卸载 (`uninstall`) 引擎。它是一份不对外发布到 npm 的私有共享库 (`"private": true`, `"clisRole": "shared-lib"`), 构建时直接内联进各 CLI 的单文件产物 (`dist/cli.js` / `dist/create-clis.js`)。用户与调用方接口见 [包 README](../README.md)。

## 包内设计

| 文档                                                            | 解决什么问题                                                                                   |
| --------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| [安装源探测与生命周期编排](designs/origin-and-lifecycle.md)     | 为什么不能靠运行时猜安装器, 7 类安装源怎么认, 以及 `update` / `uninstall` 如何安全收口与回滚   |
| [供应链校验与子进程隔离](designs/supply-chain-and-isolation.md) | 在线解包怎么防篡改与防炸弹, 家目录配置怎么按管理器分流, 以及子进程和 Windows `.cmd` 怎么防劫持 |

## 包级 ADR

| 编号                                                    | 标题                                                               | 状态   | 日期       |
| ------------------------------------------------------- | ------------------------------------------------------------------ | ------ | ---------- |
| [0027](adrs/0027-cli-updater-inline-isolated-engine.md) | `@iyowei/cli-updater` 采用构建期内联私有库与多包管理器隔离更新引擎 | 已接受 | 2026-12-03 |

## 关联入口

- 仓库级: [仓库文档总索引](../../../docs/README.md) / [仓级设计索引](../../../docs/designs/README.md) / [仓级 ADR 索引](../../../docs/adrs/README.md)
- 协同共享库: [`@iyowei/cli-i18n` README](../../cli-i18n/README.md) / [`@iyowei/cli-tty` README](../../cli-tty/README.md)
