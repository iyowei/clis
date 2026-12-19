## @iyowei/fan-cli [1.16.2](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.16.1...@iyowei/fan-cli@1.16.2) (2026-12-19)


### Bug Fixes

* 净化 wake、fan-cli 与 doze 终端输出并限制配置体积（OSC 52/1 MiB） ([67b7ea8](https://github.com/iyowei/clis/commit/67b7ea82b31bafed29186caa0d574a529509c714))

## @iyowei/fan-cli [1.16.1](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.16.0...@iyowei/fan-cli@1.16.1) (2026-12-08)


### Bug Fixes

* **ci:** 修复跨平台超时扫描器词法与辅助函数盲区并补齐模板骨架超时与自检 ([97e9b97](https://github.com/iyowei/clis/commit/97e9b97a345774c9a8d1f4f984202e88e6bf26e4))

# @iyowei/fan-cli [1.16.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.15.0...@iyowei/fan-cli@1.16.0) (2026-12-06)


### Features

* 优化 fan-cli 积极散热引导文案与 boost 状态面板 ([aeef8e0](https://github.com/iyowei/clis/commit/aeef8e0d1c1c25d10dbe3c08420af9e076a5faf5))

# @iyowei/fan-cli [1.15.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.14.0...@iyowei/fan-cli@1.15.0) (2026-12-06)


### Features

* 将 fan boost 升级为起速与满速双阈值线性散热曲线 ([60073c5](https://github.com/iyowei/clis/commit/60073c55070c8f0a510533d0dcdb9d8ad48320d8))


### Dependencies

* **@iyowei/fan:** upgraded to 1.9.0

# @iyowei/fan-cli [1.14.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.13.2...@iyowei/fan-cli@1.14.0) (2026-12-05)


### Features

* 为 fan status -w 增加交互终端原地重绘状态面板 ([05c7afd](https://github.com/iyowei/clis/commit/05c7afdc8524dfb532ef881ec406b456c5194276))
* 新增 'fan boost' 子命令并支持自定义积极散热阈值 ([8f1eaae](https://github.com/iyowei/clis/commit/8f1eaae15425d0fd568b3e45657b3dbb1f626506))


### Dependencies

* **@iyowei/fan:** upgraded to 1.8.0

## @iyowei/fan-cli [1.13.2](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.13.1...@iyowei/fan-cli@1.13.2) (2026-12-05)


### Bug Fixes

* **cli-i18n,wake,create-clis:** 修复值槽 -- 截断双语 JSON 预扫、兼容 Linux arp 与设备前缀拦截 ([f90374d](https://github.com/iyowei/clis/commit/f90374d1bd16f7a704d46554b00cc5b9e43119ae))
* **cli-i18n:** 统一重复 --lang 最终语言与非吞噬占位并补齐跨 CLI 参数与控制符净化 ([cdea185](https://github.com/iyowei/clis/commit/cdea18581e0065c37e7269b237e6598bf3ecf22e))
* **cli:** 对齐全仓 CLI 与模板的语言优先级、终端转义净化与根值旗标作用域 ([c9bfb3f](https://github.com/iyowei/clis/commit/c9bfb3fc48b059d3a64b85244cafb2168e0e0c3b))
* **cli:** 收紧子命令值旗标作用域并统一复用外部错误消毒原语 ([096307b](https://github.com/iyowei/clis/commit/096307b1b729d252a0583badbaa0a263baf88e05))
* **codd,cli-i18n,cli-shells:** 补齐 Podman 信号凭据清理与全仓状态机参数/ANSI/spinner 契约 ([761dbd1](https://github.com/iyowei/clis/commit/761dbd107f0ec846112c54c6e9bcc2985fa9e362))
* **codd,cli-shells:** 补齐演练沙箱信号退出判断与全仓子命令值槽边界 ([7af47b5](https://github.com/iyowei/clis/commit/7af47b507c4acb3afe42e49cd5b2e10d8f0527a4))
* **fan,fan-cli:** 收紧离线状态软链预检与升级后守护同步入口校验 ([742bcf4](https://github.com/iyowei/clis/commit/742bcf41fc91c389acda5057fcc6df2481f7cda9))
* **fan,wake:** 统一折叠状态与配置路径阻断 nonexistent/.. 绕过并收紧可执行校验 ([dfc55b5](https://github.com/iyowei/clis/commit/dfc55b501fcbd5e6da56585906b94e253fabaa26))
* **fan:** 修复原生 FIFO 持锁死锁与 TS 0700 提权断链并补齐子命令后置 --lang 吸收 ([301ab51](https://github.com/iyowei/clis/commit/301ab51562edc35c483a5ab1251e733857be1d01))
* **fan:** 修复原生守护 thermal 并发竞争与 TOCTOU 并为非交互模式补齐 sudo -n 守卫 ([00f9636](https://github.com/iyowei/clis/commit/00f96364eae5cb9bad76f194c25325c8284b78ce))
* **fan:** 修复原生守护状态解析堆释放后使用、转速上界与热保护状态机并加固 TS 读盘与 TTY 提权 ([000a8d7](https://github.com/iyowei/clis/commit/000a8d71c64cd42d8f9efc74b61eac0bea97e886))
* **fan:** 修复守护同步提权回归、原生暂停态温控旁路与 Node 直跑入口守卫 ([99a515b](https://github.com/iyowei/clis/commit/99a515b9b5d616a8112dc22741d45ef4e9c0003b))
* **fan:** 守护在线时严格拒止不可信环境变量状态路径并修复编程入口校验 ([45b4c21](https://github.com/iyowei/clis/commit/45b4c21eadb94f1b06818154b34acbd05e2d1fca))
* **fan:** 阻断控制器将 FAN_STATE_PATH 透传至特权守护同步并补齐 daemon_suspended 双语与中断收口 ([1a051e5](https://github.com/iyowei/clis/commit/1a051e53eed5331dae0fc6e59603279a838ebef3))
* **installer:** 修复 wget 逐跳重定向路径解析、跨协议阻断与保留目录对称性 ([4a0ce25](https://github.com/iyowei/clis/commit/4a0ce25371088419a8731f3348ac0a58cc23c7cb))
* **installer:** 封堵安装脚本大写 HTTPS 降级、悬空软链卸载与垫片变量继承 ([f4e591d](https://github.com/iyowei/clis/commit/f4e591d21cf5adf9a298ff8c2bcaa30a3569df3c))
* **installer:** 清除 BUN_OPTIONS 与非标识符 npm_config、锁死依赖协议白名单并修复单包临时目录竞态 ([a5e16af](https://github.com/iyowei/clis/commit/a5e16afb4f11844e672d8aa19ef3f11e0bb4982c))
* **installer:** 统一大写 HTTPS 校验、修复 wget 签名查询串误杀并同步卸载护栏 ([1f7ad6a](https://github.com/iyowei/clis/commit/1f7ad6aa56c69b175f8ec06e1731d9ddf90eed95))
* **installer:** 隔离依赖安装配置、修复非 ASCII 垫片与 8.3 短名守卫并拒绝空校验参数 ([d32b360](https://github.com/iyowei/clis/commit/d32b360af0f4c9cda41970d4ab03f84fd0f58f24))
* **launcher:** 收口启动器 TTY 防重发 SIGINT 与全仓 CLI 取消收尾护盾并禁 Windows 强杀 ([7b8bc70](https://github.com/iyowei/clis/commit/7b8bc703964f3aa26570e758b7e43396761504ec))
* **launcher:** 转发启动器信号防终端锁死孤儿并静默 create-clis JSON 安装钩子 ([c105627](https://github.com/iyowei/clis/commit/c10562765f345135bdd2c02a117ade1cacaebaf9))
* **scripts,install:** 加固 wget 逐跳 HTTPS 防降级、Homebrew 与清单代码生成白名单及 ci-remote SSH 注入防护 ([0fb9066](https://github.com/iyowei/clis/commit/0fb90664216c58f86d064abea3e8fc0bb315804d))
* **scripts:** 拦截 ci-remote 点段与 UNC 目录并同步 Win32 启动器入口线索 ([0f46c91](https://github.com/iyowei/clis/commit/0f46c9156b755055616cb4f926b6f4d9e8b52f39))
* **scripts:** 转义新工具与安装器描述元字符、收紧 URL 列宽豁免并同步关联文档 ([d4f1dc4](https://github.com/iyowei/clis/commit/d4f1dc4cb55bce771550e52ea5eb5169f99f9eb3))
* 修复 lang 环境覆盖假报与摘要语言泄漏并对齐全仓控制面参数路由与契约门禁 ([a5e1254](https://github.com/iyowei/clis/commit/a5e1254679805c04cc83b8080700e3450e9a559b))
* 消除 Windows .cmd 引号奇偶反转命令注入、剥离暂存私有 devDeps 并加固 Windows 卸载守卫 ([5935aff](https://github.com/iyowei/clis/commit/5935aff440847f5eda42cf7f4f9cae272ad1b70f))
* 统一全仓 CLI 布尔与带值旗标契约、启动器守卫并修复 new:tool、发版锁同步与文档漂移 ([2f5aa13](https://github.com/iyowei/clis/commit/2f5aa13b06fed56d96edd2b20cdb488d23187f69))
* 统一全仓 CLI 的 -- 选项终止符与控制面参数校验契约 ([197694b](https://github.com/iyowei/clis/commit/197694b48fc2872b4f5c27acab080161fd166b5c))


### Dependencies

* **@iyowei/fan:** upgraded to 1.7.2

## @iyowei/fan-cli [1.13.1](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.13.0...@iyowei/fan-cli@1.13.1) (2026-12-04)


### Bug Fixes

* 为 fan 双包声明仅限 darwin 平台并适配跨端安装冒烟校验 ([91a60b9](https://github.com/iyowei/clis/commit/91a60b9750cfba06c490ccb77097f7dd8551f79a))
* 修复 fan 升级 JSON 模式下后台守护同步阻塞与状态缺失 ([c0e6d71](https://github.com/iyowei/clis/commit/c0e6d71a5154a02e9fbff8a4996e3541038d0cb1))
* 补齐 fan-cli 帮助目录 persist 子命令中的 sync 动作说明 ([7f17cf9](https://github.com/iyowei/clis/commit/7f17cf9956839b41a2e5b181bc53173965fb8e68))


### Dependencies

* **@iyowei/fan:** upgraded to 1.7.1

# @iyowei/fan-cli [1.13.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.12.0...@iyowei/fan-cli@1.13.0) (2026-12-04)


### Features

* fan 与 fan-cli 支持原生双语透传并优化守护迁移 ([61b176b](https://github.com/iyowei/clis/commit/61b176b2367fa583ed4553c85135dabc61a224fa))
* 引入 tools.manifest.json 单源工具清单与安装器同步 ([7c931be](https://github.com/iyowei/clis/commit/7c931be1c2d1b820c72c1f2c21dd95340dcc6e78))


### Dependencies

* **@iyowei/fan:** upgraded to 1.7.0

# @iyowei/fan-cli [1.12.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.11.1...@iyowei/fan-cli@1.12.0) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 加固 fan 原生守护 IPC 与 SMC 写回滚及祖先目录防符号链接 ([ba6c0e3](https://github.com/iyowei/clis/commit/ba6c0e3209e02cbbfcdb00530bb8f88e84d68d53))
* 单源化 CLI 启动器并修复 wake-cli 打包与防劫持缺陷 ([6b18803](https://github.com/iyowei/clis/commit/6b1880382b23a1a748cce24decf3fe025b9a9b1c))


### Features

* 移除 fan 的 Python 依赖并改用纯 C 原生助手 ([bdf8adc](https://github.com/iyowei/clis/commit/bdf8adc0fdbcde2afe0940811f0333dccfa3102d))


### Dependencies

* **@iyowei/fan:** upgraded to 1.6.0

## @iyowei/fan-cli [1.11.1](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.11.0...@iyowei/fan-cli@1.11.1) (2026-12-03)


### Bug Fixes

* 加固 fan 提权持久化、守护进程容错与 Xcode CLT 检测 ([531ad0d](https://github.com/iyowei/clis/commit/531ad0d87760a63f594ad1f2e03e2fb01ed99a0a))
* 加固一键安装脚本与 cli-updater 解压校验并清除示例硬编码代理 ([5d92696](https://github.com/iyowei/clis/commit/5d926965f6a53912845193d2c27b2bc211f07d7c))

# @iyowei/fan-cli [1.11.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.10.0...@iyowei/fan-cli@1.11.0) (2026-12-02)


### Features

* 为 fan-cli 接入 uninstall 子命令与守护清理钩子 ([b71c7ab](https://github.com/iyowei/clis/commit/b71c7ab58c46cb0e915e30663282290fb3913443))


### Dependencies

* **@iyowei/fan:** upgraded to 1.5.0

# @iyowei/fan-cli [1.10.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.9.0...@iyowei/fan-cli@1.10.0) (2026-12-02)


### Features

* 为 fan-cli 集成 Homebrew 自更新并更新双语安装文档 ([1abe538](https://github.com/iyowei/clis/commit/1abe538a0b8f09939bb80d53489ecaa9ffc98062))

# @iyowei/fan-cli [1.9.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.8.0...@iyowei/fan-cli@1.9.0) (2026-12-02)


### Features

* 为 fan 新增 persist sync 动作与升级后守护自动同步 ([9bb0629](https://github.com/iyowei/clis/commit/9bb062943a2d52171feeaafce2d1e509834448cc))
* 调整 fan 页眉核心温度展示并补齐英文状态错误渲染 ([7293ee9](https://github.com/iyowei/clis/commit/7293ee9351b797b5712f09443e7ce3687c9abeb9))

# @iyowei/fan-cli [1.8.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.7.0...@iyowei/fan-cli@1.8.0) (2026-12-02)


### Bug Fixes

* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))
* 统一 fan 标准错误输出为 2 空格缩进与粗红叉号前缀 ([380559d](https://github.com/iyowei/clis/commit/380559df9163bb3b3c4353e5ca7d3b936fbddcc9))


### Features

* 为 @iyowei/fan-cli 接入本地守护 IPC 通道与状态展示 ([1e6f49c](https://github.com/iyowei/clis/commit/1e6f49c8a7b81ea63a79e6c8df389f6e5310d5c2))


### Dependencies

* **@iyowei/fan:** upgraded to 1.4.0

# @iyowei/fan-cli [1.7.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.6.0...@iyowei/fan-cli@1.7.0) (2026-11-29)


### Bug Fixes

* 兼容 cli-i18n 帮助路径压缩的 Windows 反斜杠分隔并消除测试目录名抖动 ([4d0b9e7](https://github.com/iyowei/clis/commit/4d0b9e7463656132a47ca242baa45ebc4429af97))
* 在全仓安装器与各 CLI 启动器保留前置选项分隔符透传 ([17c3bc4](https://github.com/iyowei/clis/commit/17c3bc487193b8230afdd0b40b7261a37c224c8a))


### Features

* 为 fan-cli 接入全局 JSON 输出、结构化错误与断管退出 ([297c7e1](https://github.com/iyowei/clis/commit/297c7e19f4ade6384ea0630b36641cedd75d2e0c))
* 为 fan-cli 新增子命令专项帮助并统一帮助渲染风格 ([48b80a7](https://github.com/iyowei/clis/commit/48b80a7a45c3374a531dc87b8a990fdfa26b5452))
* 在 fan-cli 状态面板与监控流中展示芯片热点温度 ([795301a](https://github.com/iyowei/clis/commit/795301a60713b8aaa1efdd2d293ded89537f36da))
* 完善 fan-cli 参数解析、新手纠错引导与选项边界 ([34289e9](https://github.com/iyowei/clis/commit/34289e9e2418daad4f5db56bec2342e7b47cc142))


### Dependencies

* **@iyowei/fan:** upgraded to 1.3.1

# @iyowei/fan-cli [1.6.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.5.1...@iyowei/fan-cli@1.6.0) (2026-11-29)


### Features

* 在 fan-cli 启动器透传 CLIS_ENTRY_ARGV1 入口路径 ([d06d338](https://github.com/iyowei/clis/commit/d06d33844fc4c9b027725161306c5e7d4a9aa76f))

## @iyowei/fan-cli [1.5.1](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.5.0...@iyowei/fan-cli@1.5.1) (2026-11-27)


### Bug Fixes

* 优化 fan-cli 实时稳态收敛与平台兜底判断 ([41c407a](https://github.com/iyowei/clis/commit/41c407a191da1d8859aafe9c80cc8d52527c4c58))

# @iyowei/fan-cli [1.5.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.4.0...@iyowei/fan-cli@1.5.0) (2026-11-27)


### Bug Fixes

* 加固 CLI 实时转速收敛、外部切回告警与中断退出 ([8306439](https://github.com/iyowei/clis/commit/8306439f3322f6b992fd49928a92c77664f96141))
* 收紧 watch 轮询间隔边界与负转速参数识别 ([66fd0b2](https://github.com/iyowei/clis/commit/66fd0b225ec0ad7c46ee69cb08b69eecc8a013cd))
* 统一全仓 CLI 帮助页右栏单轴线左对齐并补齐对齐测试 ([7f90ddf](https://github.com/iyowei/clis/commit/7f90ddfe8ec883bc9ed11a289b743082b41a0a48))
* 解耦启动器 'isEntry' 宿主平台依赖并补齐双端单测 ([44c8f29](https://github.com/iyowei/clis/commit/44c8f29277c0f93efa83dfb65147aae8eaee2380))


### Features

* 新增默认保底下限温控策略与守护核心温度自适应闭环 ([5cf4d15](https://github.com/iyowei/clis/commit/5cf4d15fd7326a7880955b63bc52502ef3c81ee4))


### Dependencies

* **@iyowei/fan:** upgraded to 1.2.0

# @iyowei/fan-cli [1.4.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.3.0...@iyowei/fan-cli@1.4.0) (2026-11-26)


### Bug Fixes

* 统一各 CLI 帮助面板的章节高亮与说明压暗层级 ([fa343a3](https://github.com/iyowei/clis/commit/fa343a3008404fb7f690440ed30f490a0cb40cbb))


### Features

* 为 CLI 进度指示器引入标准 SGR 流光跑马灯渲染 ([bdfb04a](https://github.com/iyowei/clis/commit/bdfb04a9d5543578756e43ba9870187ec34341c4))
* 为 fan-cli 帮助信息补充文档与源码地址 ([afa53d4](https://github.com/iyowei/clis/commit/afa53d4b10964e782163bc762f4025dc2f0ec553))
* 新增跨平台一键安装脚本与各 CLI 独立安装入口 ([59fc608](https://github.com/iyowei/clis/commit/59fc608b82984519e15c9a5aad455dee68a01822))

# @iyowei/fan-cli [1.3.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.2.1...@iyowei/fan-cli@1.3.0) (2026-11-26)


### Bug Fixes

* 修复 fan-cli liveSettle 未随 NO_COLOR 关闭及输出流回退 ([063d971](https://github.com/iyowei/clis/commit/063d971ed1a11dc4675a452308cae5a77c7fb74c))
* 修复 fan-cli 中 -w 后接无效数字轮询间隔未报错的问题 ([d104c4a](https://github.com/iyowei/clis/commit/d104c4a9b80af0c8c64f7f0a397afcb269cefdd9))
* 修复 fan-cli 入口未透传注入平台与自定义 statePath 的问题 ([816af8d](https://github.com/iyowei/clis/commit/816af8dd047dc7f12fbaa37721feace9c294f0c1))
* 修复 fan-cli 实时刷新在窄终端换行残影与告警丢失问题 ([7790e6a](https://github.com/iyowei/clis/commit/7790e6a99f9660af7712c0d187a63c22c4b4a72a))
* 修复 fan-cli 英文平台错误未按注入平台本地化的问题 ([4be1339](https://github.com/iyowei/clis/commit/4be13390127ec81fff13c9a0737b9717e5d049bd))
* 修复 watch 模式收到 SIGINT 后需等待周期结束才退出的问题 ([412ddf9](https://github.com/iyowei/clis/commit/412ddf9706d71981c4bfab13e2c2f7dd102946da))
* 修复跨包启动器 win32 下空 PATH 未回退读取 Path 的问题 ([1c0c716](https://github.com/iyowei/clis/commit/1c0c7165c5b807d8bb463ef5aeb6a8db7c2d3954))
* 修正 fan-cli 中 update 与 lang 后接帮助选项无法生效的问题 ([7ba917b](https://github.com/iyowei/clis/commit/7ba917b153327c34371ae7c92eca16a83b416a63))


### Features

* 为 fan-cli persist 状态面板补充状态文件损坏诊断展示 ([8ca0497](https://github.com/iyowei/clis/commit/8ca0497814d1e23c321ad933b786f0919f8a5aad))
* 为 fan-cli 报告渲染补充 STATE_CORRUPT 英文告警提示 ([522076e](https://github.com/iyowei/clis/commit/522076ec032d2343a5c62f2c980436487cbeffac))


### Dependencies

* **@iyowei/fan:** upgraded to 1.1.0

## @iyowei/fan-cli [1.2.1](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.2.0...@iyowei/fan-cli@1.2.1) (2026-11-26)


### Bug Fixes

* **fan-cli:** 收紧手动百分比调速实时追踪为全扇精确十分位收敛 ([6339d5a](https://github.com/iyowei/clis/commit/6339d5a9ddf25879e629e3b4cd822ed3102503f1))


### Dependencies

* **@iyowei/fan:** upgraded to 1.0.2

# @iyowei/fan-cli [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.1.0...@iyowei/fan-cli@1.2.0) (2026-11-26)


### Bug Fixes

* **fan-cli:** 修复手动百分比调速实时追踪在双风扇未全达标时提前退出的问题 ([48fc7b1](https://github.com/iyowei/clis/commit/48fc7b140c3ff9b2bf8eabad687645862088c0bf))


### Features

* 新增 cli-i18n 共享库并为全仓 CLI 接入中英双语与系统语言自适应 ([c6432d2](https://github.com/iyowei/clis/commit/c6432d2ce0d4f64b5fc8462ff6aa7c574d5fb64b))

# @iyowei/fan-cli [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/fan-cli@1.0.0...@iyowei/fan-cli@1.1.0) (2026-11-25)


### Features

* **fan-cli:** 重构渐变矩阵终端界面并支持转速实时追踪到位与守护自动同步 ([4a77a54](https://github.com/iyowei/clis/commit/4a77a54c33adb2b059a5e3b996e7dadce3521a63))


### Dependencies

* **@iyowei/fan:** upgraded to 1.0.1

# @iyowei/fan-cli 1.0.0 (2026-11-25)


### Bug Fixes

* **fan-cli:** 注入 persistOps 时不受宿主机平台门控以稳定跨平台测试 ([f164dcb](https://github.com/iyowei/clis/commit/f164dcbadf2bc0ca9901cad6311c055798185432))
* **fan,fan-cli:** 隔离只读 SMC 探测 stdin、补充超时降级并加固 macOS CI 探测 ([ed71d3b](https://github.com/iyowei/clis/commit/ed71d3bcc086877d6587b3eeb940ec20343d2162))


### Features

* 新增 fan macOS 风扇转速控制双包 ([0a74234](https://github.com/iyowei/clis/commit/0a742341aa1ff0089f9c6fd8903c0f077b97b2f3))

# Changelog

All notable changes to `@iyowei/fan-cli` will be documented in this file.
