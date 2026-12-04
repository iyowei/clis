## @iyowei/wake-cli [1.1.1](https://github.com/iyowei/clis/compare/@iyowei/wake-cli@1.1.0...@iyowei/wake-cli@1.1.1) (2026-12-04)


### Dependencies

* **@iyowei/wake:** upgraded to 1.1.1

# @iyowei/wake-cli [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/wake-cli@1.0.1...@iyowei/wake-cli@1.1.0) (2026-12-04)


### Bug Fixes

* 统一全仓 CLI 取消态 stderr 与 JSON 输出及 130 退出码 ([c86c47c](https://github.com/iyowei/clis/commit/c86c47c5cdb8578c50f187f4ad2cd078d3d065dc))


### Features

* wake 与 wake-cli 支持原生双语透传并加固网络唤醒 ([3b9788a](https://github.com/iyowei/clis/commit/3b9788ac5f5772f9c26b19736f0c48aa8553c133))
* 引入 tools.manifest.json 单源工具清单与安装器同步 ([7c931be](https://github.com/iyowei/clis/commit/7c931be1c2d1b820c72c1f2c21dd95340dcc6e78))


### Dependencies

* **@iyowei/wake:** upgraded to 1.1.0

## @iyowei/wake-cli [1.0.1](https://github.com/iyowei/clis/compare/@iyowei/wake-cli@1.0.0...@iyowei/wake-cli@1.0.1) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 单源化 CLI 启动器并修复 wake-cli 打包与防劫持缺陷 ([6b18803](https://github.com/iyowei/clis/commit/6b1880382b23a1a748cce24decf3fe025b9a9b1c))


### Dependencies

* **@iyowei/wake:** upgraded to 1.0.1

# @iyowei/wake-cli 1.0.0 (2026-12-03)


### Bug Fixes

* 优化 wake-cli 帮助通俗度、分语言文档入口与跳板机上手指南 ([4004da1](https://github.com/iyowei/clis/commit/4004da125258410d7ced9439a868bafc28ea378a))
* 加固一键安装脚本与 cli-updater 解压校验并清除示例硬编码代理 ([5d92696](https://github.com/iyowei/clis/commit/5d926965f6a53912845193d2c27b2bc211f07d7c))
* 在全仓安装器与各 CLI 启动器保留前置选项分隔符透传 ([17c3bc4](https://github.com/iyowei/clis/commit/17c3bc487193b8230afdd0b40b7261a37c224c8a))
* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))
* 统一全仓 CLI 帮助页右栏单轴线左对齐并补齐对齐测试 ([7f90ddf](https://github.com/iyowei/clis/commit/7f90ddfe8ec883bc9ed11a289b743082b41a0a48))
* 补齐 wake 英文模式参数校验与中继失败本地化 ([f7e0d84](https://github.com/iyowei/clis/commit/f7e0d84d1ee770e4df7a020a393c53f56f17951b))
* 解耦启动器 'isEntry' 宿主平台依赖并补齐双端单测 ([44c8f29](https://github.com/iyowei/clis/commit/44c8f29277c0f93efa83dfb65147aae8eaee2380))
* 重构 wake init 向导交互排版、覆盖确认与中断收尾 ([9c352d0](https://github.com/iyowei/clis/commit/9c352d0c3082c7153f3a607d81ad5394bdff2fc0))


### Features

* 为 wake-cli 接入 uninstall 子命令 ([07c1a7f](https://github.com/iyowei/clis/commit/07c1a7f29bc25969c08c3b5331049fb1a0dff309))
* 为 wake-cli 统一 --json 结构化输出与非交互错误契约 ([53b7341](https://github.com/iyowei/clis/commit/53b7341b5d5c99ecda9b8c57160fca6a8f2fd000))
* 加固 wake 网络与 SSH 中继安全并解除首发隔离 ([6cc08c1](https://github.com/iyowei/clis/commit/6cc08c139fb543f3c18cadeaf270c74a1a80b904))
* 在 wake-cli 启动器透传 CLIS_ENTRY_ARGV1 入口路径 ([d4913d4](https://github.com/iyowei/clis/commit/d4913d40a05b0600f5b3e416f8b54933a29afaf2))
* 新增 wake 跨网段 Wake-on-LAN 远程唤醒 CLI 与 API 包 ([a1d6611](https://github.com/iyowei/clis/commit/a1d66115afa50701db3a1329e19e3a924b67eee2))

# Changelog

All notable changes to `@iyowei/wake-cli` will be documented in this file.
