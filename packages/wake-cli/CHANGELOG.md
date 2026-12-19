## @iyowei/wake-cli [1.1.4](https://github.com/iyowei/clis/compare/@iyowei/wake-cli@1.1.3...@iyowei/wake-cli@1.1.4) (2026-12-19)


### Bug Fixes

* 净化 wake、fan-cli 与 doze 终端输出并限制配置体积（OSC 52/1 MiB） ([67b7ea8](https://github.com/iyowei/clis/commit/67b7ea82b31bafed29186caa0d574a529509c714))


### Dependencies

* **@iyowei/wake:** upgraded to 1.1.3

## @iyowei/wake-cli [1.1.3](https://github.com/iyowei/clis/compare/@iyowei/wake-cli@1.1.2...@iyowei/wake-cli@1.1.3) (2026-12-08)


### Bug Fixes

* 收紧全仓 CLI 帮助页列宽与文案以消除折行并补充契约闸门 ([8d24005](https://github.com/iyowei/clis/commit/8d24005481ff884826cd5fafc829780a47d36eba))

## @iyowei/wake-cli [1.1.2](https://github.com/iyowei/clis/compare/@iyowei/wake-cli@1.1.1...@iyowei/wake-cli@1.1.2) (2026-12-05)


### Bug Fixes

* **cli-i18n,wake,create-clis:** 修复值槽 -- 截断双语 JSON 预扫、兼容 Linux arp 与设备前缀拦截 ([f90374d](https://github.com/iyowei/clis/commit/f90374d1bd16f7a704d46554b00cc5b9e43119ae))
* **cli-i18n:** 统一重复 --lang 最终语言与非吞噬占位并补齐跨 CLI 参数与控制符净化 ([cdea185](https://github.com/iyowei/clis/commit/cdea18581e0065c37e7269b237e6598bf3ecf22e))
* **cli-updater,installer:** 封堵 Homebrew 环境变量执行劫持、跨分支软链解析与 HTTPS 锁存 ([adf60c4](https://github.com/iyowei/clis/commit/adf60c491d60b5539d83fd931bd97bf143cf25f9))
* **cli-updater:** 兼容自定义 DataDir 延迟清理、降级配置清理异常并过滤已计划移除的 .cmd ([ec930e2](https://github.com/iyowei/clis/commit/ec930e28cf3ab0a75b1e1b9dd6bc8a0c6d1e99b0))
* **cli:** 对齐全仓 CLI 与模板的语言优先级、终端转义净化与根值旗标作用域 ([c9bfb3f](https://github.com/iyowei/clis/commit/c9bfb3fc48b059d3a64b85244cafb2168e0e0c3b))
* **cli:** 收紧子命令值旗标作用域并统一复用外部错误消毒原语 ([096307b](https://github.com/iyowei/clis/commit/096307b1b729d252a0583badbaa0a263baf88e05))
* **codd,cli-i18n,cli-shells:** 补齐 Podman 信号凭据清理与全仓状态机参数/ANSI/spinner 契约 ([761dbd1](https://github.com/iyowei/clis/commit/761dbd107f0ec846112c54c6e9bcc2985fa9e362))
* **codd,cli-shells:** 补齐演练沙箱信号退出判断与全仓子命令值槽边界 ([7af47b5](https://github.com/iyowei/clis/commit/7af47b507c4acb3afe42e49cd5b2e10d8f0527a4))
* **codd:** 修复折叠叶路径覆写、只读备份清理、诊断取消与跨端路径守卫 ([c9ba0c3](https://github.com/iyowei/clis/commit/c9ba0c3291bd4915150827bd21c534d54a50af71))
* **fan:** 修复守护同步提权回归、原生暂停态温控旁路与 Node 直跑入口守卫 ([99a515b](https://github.com/iyowei/clis/commit/99a515b9b5d616a8112dc22741d45ef4e9c0003b))
* **installer:** 修复 wget 逐跳重定向路径解析、跨协议阻断与保留目录对称性 ([4a0ce25](https://github.com/iyowei/clis/commit/4a0ce25371088419a8731f3348ac0a58cc23c7cb))
* **installer:** 封堵安装脚本大写 HTTPS 降级、悬空软链卸载与垫片变量继承 ([f4e591d](https://github.com/iyowei/clis/commit/f4e591d21cf5adf9a298ff8c2bcaa30a3569df3c))
* **installer:** 清除 BUN_OPTIONS 与非标识符 npm_config、锁死依赖协议白名单并修复单包临时目录竞态 ([a5e16af](https://github.com/iyowei/clis/commit/a5e16afb4f11844e672d8aa19ef3f11e0bb4982c))
* **installer:** 统一大写 HTTPS 校验、修复 wget 签名查询串误杀并同步卸载护栏 ([1f7ad6a](https://github.com/iyowei/clis/commit/1f7ad6aa56c69b175f8ec06e1731d9ddf90eed95))
* **installer:** 隔离依赖安装配置、修复非 ASCII 垫片与 8.3 短名守卫并拒绝空校验参数 ([d32b360](https://github.com/iyowei/clis/commit/d32b360af0f4c9cda41970d4ab03f84fd0f58f24))
* **launcher:** 收口启动器 TTY 防重发 SIGINT 与全仓 CLI 取消收尾护盾并禁 Windows 强杀 ([7b8bc70](https://github.com/iyowei/clis/commit/7b8bc703964f3aa26570e758b7e43396761504ec))
* **launcher:** 转发启动器信号防终端锁死孤儿并静默 create-clis JSON 安装钩子 ([c105627](https://github.com/iyowei/clis/commit/c10562765f345135bdd2c02a117ade1cacaebaf9))
* **scripts,install:** 加固 wget 逐跳 HTTPS 防降级、Homebrew 与清单代码生成白名单及 ci-remote SSH 注入防护 ([0fb9066](https://github.com/iyowei/clis/commit/0fb90664216c58f86d064abea3e8fc0bb315804d))
* **scripts:** 拦截 ci-remote 点段与 UNC 目录并同步 Win32 启动器入口线索 ([0f46c91](https://github.com/iyowei/clis/commit/0f46c9156b755055616cb4f926b6f4d9e8b52f39))
* 修复 lang 环境覆盖假报与摘要语言泄漏并对齐全仓控制面参数路由与契约门禁 ([a5e1254](https://github.com/iyowei/clis/commit/a5e1254679805c04cc83b8080700e3450e9a559b))
* 修复 new:tool 落盘自动格式化、收紧 wake list/doctor 旗标校验并同步文档口径 ([67ff188](https://github.com/iyowei/clis/commit/67ff1888b133948be185562b0a98b99ed2156c78))
* 修复 Windows 安装垫片吞退出码、install.sh 降级拦截及卸载收口缺陷 ([9734bb6](https://github.com/iyowei/clis/commit/9734bb6cd3265de43065244f4b03f919dee99a38))
* 加固安装器与 cli-updater 逐跳防降级下载、PATH 转义及 Windows 卸载收口 ([dc9698c](https://github.com/iyowei/clis/commit/dc9698cad86a9387502c0550d055598aeec2d60b))
* 消除 Windows .cmd 引号奇偶反转命令注入、剥离暂存私有 devDeps 并加固 Windows 卸载守卫 ([5935aff](https://github.com/iyowei/clis/commit/5935aff440847f5eda42cf7f4f9cae272ad1b70f))
* 统一全仓 CLI 布尔与带值旗标契约、启动器守卫并修复 new:tool、发版锁同步与文档漂移 ([2f5aa13](https://github.com/iyowei/clis/commit/2f5aa13b06fed56d96edd2b20cdb488d23187f69))


### Dependencies

* **@iyowei/wake:** upgraded to 1.1.2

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
