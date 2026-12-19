## @iyowei/sweep-cli [1.3.4](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.3.3...@iyowei/sweep-cli@1.3.4) (2026-12-19)


### Bug Fixes

* 加固 sweep 规则匹配、安全闸与删除链路（ReDoS/TOCTOU） ([342d2cb](https://github.com/iyowei/clis/commit/342d2cb1b6723f7b9bfeed2a8b9c6c25b911a0c3))


### Dependencies

* **@iyowei/sweep:** upgraded to 1.1.2

## @iyowei/sweep-cli [1.3.3](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.3.2...@iyowei/sweep-cli@1.3.3) (2026-12-08)


### Bug Fixes

* 收紧全仓 CLI 帮助页列宽与文案以消除折行并补充契约闸门 ([8d24005](https://github.com/iyowei/clis/commit/8d24005481ff884826cd5fafc829780a47d36eba))

## @iyowei/sweep-cli [1.3.2](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.3.1...@iyowei/sweep-cli@1.3.2) (2026-12-05)


### Bug Fixes

* **cli-i18n,wake,create-clis:** 修复值槽 -- 截断双语 JSON 预扫、兼容 Linux arp 与设备前缀拦截 ([f90374d](https://github.com/iyowei/clis/commit/f90374d1bd16f7a704d46554b00cc5b9e43119ae))
* **cli-i18n:** 统一重复 --lang 最终语言与非吞噬占位并补齐跨 CLI 参数与控制符净化 ([cdea185](https://github.com/iyowei/clis/commit/cdea18581e0065c37e7269b237e6598bf3ecf22e))
* **cli-updater,installer:** 封堵 Homebrew 环境变量执行劫持、跨分支软链解析与 HTTPS 锁存 ([adf60c4](https://github.com/iyowei/clis/commit/adf60c491d60b5539d83fd931bd97bf143cf25f9))
* **cli:** 对齐全仓 CLI 与模板的语言优先级、终端转义净化与根值旗标作用域 ([c9bfb3f](https://github.com/iyowei/clis/commit/c9bfb3fc48b059d3a64b85244cafb2168e0e0c3b))
* **cli:** 收紧子命令值旗标作用域并统一复用外部错误消毒原语 ([096307b](https://github.com/iyowei/clis/commit/096307b1b729d252a0583badbaa0a263baf88e05))
* **installer:** 修复 wget 逐跳重定向路径解析、跨协议阻断与保留目录对称性 ([4a0ce25](https://github.com/iyowei/clis/commit/4a0ce25371088419a8731f3348ac0a58cc23c7cb))
* **installer:** 封堵安装脚本大写 HTTPS 降级、悬空软链卸载与垫片变量继承 ([f4e591d](https://github.com/iyowei/clis/commit/f4e591d21cf5adf9a298ff8c2bcaa30a3569df3c))
* **installer:** 清除 BUN_OPTIONS 与非标识符 npm_config、锁死依赖协议白名单并修复单包临时目录竞态 ([a5e16af](https://github.com/iyowei/clis/commit/a5e16afb4f11844e672d8aa19ef3f11e0bb4982c))
* **installer:** 统一大写 HTTPS 校验、修复 wget 签名查询串误杀并同步卸载护栏 ([1f7ad6a](https://github.com/iyowei/clis/commit/1f7ad6aa56c69b175f8ec06e1731d9ddf90eed95))
* **installer:** 隔离依赖安装配置、修复非 ASCII 垫片与 8.3 短名守卫并拒绝空校验参数 ([d32b360](https://github.com/iyowei/clis/commit/d32b360af0f4c9cda41970d4ab03f84fd0f58f24))
* **launcher:** 收口启动器 TTY 防重发 SIGINT 与全仓 CLI 取消收尾护盾并禁 Windows 强杀 ([7b8bc70](https://github.com/iyowei/clis/commit/7b8bc703964f3aa26570e758b7e43396761504ec))
* **launcher:** 转发启动器信号防终端锁死孤儿并静默 create-clis JSON 安装钩子 ([c105627](https://github.com/iyowei/clis/commit/c10562765f345135bdd2c02a117ade1cacaebaf9))
* **scripts,install:** 加固 wget 逐跳 HTTPS 防降级、Homebrew 与清单代码生成白名单及 ci-remote SSH 注入防护 ([0fb9066](https://github.com/iyowei/clis/commit/0fb90664216c58f86d064abea3e8fc0bb315804d))
* **scripts:** 拦截 ci-remote 点段与 UNC 目录并同步 Win32 启动器入口线索 ([0f46c91](https://github.com/iyowei/clis/commit/0f46c9156b755055616cb4f926b6f4d9e8b52f39))
* **sweep-cli:** 归一化初始化配置路径阻断 nonexistent/.. 静默覆写与 FIFO 销毁 ([6f3e910](https://github.com/iyowei/clis/commit/6f3e9107572f4a5b503c00142f2420c04819581e))
* **sweep,sweep-cli:** 全平台防护 .GIT 与根目录预检并阻断 init 产出非法根配置 ([68a8194](https://github.com/iyowei/clis/commit/68a8194a1e95fa4e9bedea9ef44e829930c99b39))
* **sweep,sweep-cli:** 封堵 Win32 NTFS 尾点空格与扩展 UNC 根逃逸并补齐 worktree/大小写/NFC 防线 ([6991656](https://github.com/iyowei/clis/commit/6991656a7c205b4b5ce2f9a13a3582c4f00f3b91))
* **sweep:** 对齐配置读写与迁移折叠路径风味并补齐 Win32 重命名重试 ([c12c5fd](https://github.com/iyowei/clis/commit/c12c5fdcc14b7b877190172d3485053de60b0652))
* **sweep:** 封堵前导空白软链绕过并对齐非目录祖先写查与迁移折叠路径 ([3b9c92b](https://github.com/iyowei/clis/commit/3b9c92bad60a05ca383717ab34fe5c193fae4a62))
* **sweep:** 显式空或相对 HOME 拒穿透 passwd 并补齐配置与双语护栏 ([c120cc9](https://github.com/iyowei/clis/commit/c120cc9af4c22294cf615531c7e7219a14a40741))
* **sweep:** 统一跨端家目录隔离、修复 Linux 空家目录回收站回归并拦截向导波浪线退化 ([098605f](https://github.com/iyowei/clis/commit/098605fa97c6b1154c22124f4aaa837a2746d23e))
* **sweep:** 阻止白名单含 .git 退化全盘删除并补齐 .git 祖先段与大小写及 Win32 护栏 ([84c4d2c](https://github.com/iyowei/clis/commit/84c4d2c0f18da39fc92755ce564c4a41ca75e97a))
* 修复 lang 环境覆盖假报与摘要语言泄漏并对齐全仓控制面参数路由与契约门禁 ([a5e1254](https://github.com/iyowei/clis/commit/a5e1254679805c04cc83b8080700e3450e9a559b))
* 修复 Windows 安装垫片吞退出码、install.sh 降级拦截及卸载收口缺陷 ([9734bb6](https://github.com/iyowei/clis/commit/9734bb6cd3265de43065244f4b03f919dee99a38))
* 加固安装器与 cli-updater 逐跳防降级下载、PATH 转义及 Windows 卸载收口 ([dc9698c](https://github.com/iyowei/clis/commit/dc9698cad86a9387502c0550d055598aeec2d60b))
* 加固跨端原始路径防软链越界写、家目录防崩溃、codd 原子状态锁与 Windows 路径拦截 ([403a808](https://github.com/iyowei/clis/commit/403a8086dbc8a542dc375ae39731c15e8ffe819f))
* 消除 Windows .cmd 引号奇偶反转命令注入、剥离暂存私有 devDeps 并加固 Windows 卸载守卫 ([5935aff](https://github.com/iyowei/clis/commit/5935aff440847f5eda42cf7f4f9cae272ad1b70f))
* 禁止空 HOME 与相对路径退化为 cwd 配置目录并修复语言探测解析 ([a26eaff](https://github.com/iyowei/clis/commit/a26eaff737da286ec9e3754e108e7c1a12803244))
* 统一全仓 CLI 布尔与带值旗标契约、启动器守卫并修复 new:tool、发版锁同步与文档漂移 ([2f5aa13](https://github.com/iyowei/clis/commit/2f5aa13b06fed56d96edd2b20cdb488d23187f69))
* 统一全仓 CLI 的 -- 选项终止符与控制面参数校验契约 ([197694b](https://github.com/iyowei/clis/commit/197694b48fc2872b4f5c27acab080161fd166b5c))
* 阻断显式无效 HOME 在 Node 穿透宿主机家目录并补齐 sweep FIFO/软链与安全家目录迁口 ([78e839d](https://github.com/iyowei/clis/commit/78e839d54466a156a567a408d6fc152b23cef152))


### Dependencies

* **@iyowei/sweep:** upgraded to 1.1.1

## @iyowei/sweep-cli [1.3.1](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.3.0...@iyowei/sweep-cli@1.3.1) (2026-12-04)


### Bug Fixes

* 补齐 sweep-cli 帮助目录中用户取消退出码 130 说明 ([44ca97b](https://github.com/iyowei/clis/commit/44ca97b5ca9a639175bd4350c6f3f3af6ab19e29))

# @iyowei/sweep-cli [1.3.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.2.2...@iyowei/sweep-cli@1.3.0) (2026-12-04)


### Bug Fixes

* sweep 在 JSON 执行模式下不再向 stderr 泄漏纯文本提示 ([ee59003](https://github.com/iyowei/clis/commit/ee590034cabf70cea4fb7a3c2924269eb08f0be5))
* 统一全仓 CLI 取消态 stderr 与 JSON 输出及 130 退出码 ([c86c47c](https://github.com/iyowei/clis/commit/c86c47c5cdb8578c50f187f4ad2cd078d3d065dc))


### Features

* sweep 与 sweep-cli 支持原生双语透传并移除正则回译 ([6895283](https://github.com/iyowei/clis/commit/6895283e2f6050b7bacd09ab4feda3276b09f5a9))
* 引入 tools.manifest.json 单源工具清单与安装器同步 ([7c931be](https://github.com/iyowei/clis/commit/7c931be1c2d1b820c72c1f2c21dd95340dcc6e78))


### Dependencies

* **@iyowei/sweep:** upgraded to 1.1.0

## @iyowei/sweep-cli [1.2.2](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.2.1...@iyowei/sweep-cli@1.2.2) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 单源化 CLI 启动器并修复 wake-cli 打包与防劫持缺陷 ([6b18803](https://github.com/iyowei/clis/commit/6b1880382b23a1a748cce24decf3fe025b9a9b1c))


### Dependencies

* **@iyowei/sweep:** upgraded to 1.0.3

## @iyowei/sweep-cli [1.2.1](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.2.0...@iyowei/sweep-cli@1.2.1) (2026-12-03)


### Bug Fixes

* 加固一键安装脚本与 cli-updater 解压校验并清除示例硬编码代理 ([5d92696](https://github.com/iyowei/clis/commit/5d926965f6a53912845193d2c27b2bc211f07d7c))

# @iyowei/sweep-cli [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.1.0...@iyowei/sweep-cli@1.2.0) (2026-12-02)


### Features

* 为 sweep-cli 接入 uninstall 子命令 ([75eac38](https://github.com/iyowei/clis/commit/75eac385303e112c638591390d523974c234f328))

# @iyowei/sweep-cli [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.0.2...@iyowei/sweep-cli@1.1.0) (2026-12-02)


### Features

* 为 sweep-cli 统一 --json 结构化输出与非交互错误契约 ([969db54](https://github.com/iyowei/clis/commit/969db54c78364bea424ee280a043688bb1030b52))

## @iyowei/sweep-cli [1.0.2](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.0.1...@iyowei/sweep-cli@1.0.2) (2026-12-02)


### Bug Fixes

* 补齐 sweep 英文模式告警与各类失败原因本地化 ([aa4ac94](https://github.com/iyowei/clis/commit/aa4ac94a58ade3eb17d2a17dc2715baaf2dcd7da))

## @iyowei/sweep-cli [1.0.1](https://github.com/iyowei/clis/compare/@iyowei/sweep-cli@1.0.0...@iyowei/sweep-cli@1.0.1) (2026-12-02)


### Bug Fixes

* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))
* 打磨 sweep 全交互状态排版、取消态与运行期中断提示 ([efd8e3e](https://github.com/iyowei/clis/commit/efd8e3e4952f7ae03f3ce4ece52793970b3093e1))


### Dependencies

* **@iyowei/sweep:** upgraded to 1.0.1

# @iyowei/sweep-cli 1.0.0 (2026-12-01)


### Bug Fixes

* --exclude 仅点名 .gradle 时关闭预设放行 ([d9d012e](https://github.com/iyowei/clis/commit/d9d012ecbe87831e782d52605ff744b3a609ea80))
* init 向导默认扫描根改用配置默认根 ([554ea16](https://github.com/iyowei/clis/commit/554ea163db0a57197789d6f9a5284bd8a8b3d4a7))
* **sweep,sweep-cli:** 修复 Windows 迁移单测 env 透传与 macOS du UTF-8 locale ([69fcec7](https://github.com/iyowei/clis/commit/69fcec7e8300a1d31e7794770ed50afee8eee1fa))
* 修复跨包启动器 win32 下空 PATH 未回退读取 Path 的问题 ([1c0c716](https://github.com/iyowei/clis/commit/1c0c7165c5b807d8bb463ef5aeb6a8db7c2d3954))
* 加固 CLI 启动器隔离校验与入口判定 ([10e24df](https://github.com/iyowei/clis/commit/10e24df3da4e583034da568a7dfb46888dc30b9f))
* 在全仓安装器与各 CLI 启动器保留前置选项分隔符透传 ([17c3bc4](https://github.com/iyowei/clis/commit/17c3bc487193b8230afdd0b40b7261a37c224c8a))
* 按路径风味渲染配置摘要与向导回显 ([935fe7a](https://github.com/iyowei/clis/commit/935fe7a029647d17ebf899f55a7997ab45e82033))
* 显式 migrate 前复核配置可加载 ([d46698c](https://github.com/iyowei/clis/commit/d46698c5ade002bee8313c372874c9c770a1f534))
* 统一全仓 CLI 帮助页右栏单轴线左对齐并补齐对齐测试 ([7f90ddf](https://github.com/iyowei/clis/commit/7f90ddfe8ec883bc9ed11a289b743082b41a0a48))
* 统一各 CLI 帮助面板的章节高亮与说明压暗层级 ([fa343a3](https://github.com/iyowei/clis/commit/fa343a3008404fb7f690440ed30f490a0cb40cbb))
* 解耦启动器 'isEntry' 宿主平台依赖并补齐双端单测 ([44c8f29](https://github.com/iyowei/clis/commit/44c8f29277c0f93efa83dfb65147aae8eaee2380))


### Features

* **sweep:** prepare public npm release ([d58e63d](https://github.com/iyowei/clis/commit/d58e63d81ffb311cf20b2dc75782c1a4c6a4db0f))
* 为 CLI 进度指示器引入标准 SGR 流光跑马灯渲染 ([bdfb04a](https://github.com/iyowei/clis/commit/bdfb04a9d5543578756e43ba9870187ec34341c4))
* 为 sweep-cli 帮助信息补充文档与源码地址 ([538f60f](https://github.com/iyowei/clis/commit/538f60fd58a411934ce23ed209be4041a010094c))
* 在 sweep-cli 启动器透传 CLIS_ENTRY_ARGV1 入口路径 ([3b19787](https://github.com/iyowei/clis/commit/3b197872fff9a3d07570ab0dfa30453920d97ba5))
* 新增 cli-i18n 共享库并为全仓 CLI 接入中英双语与系统语言自适应 ([c6432d2](https://github.com/iyowei/clis/commit/c6432d2ce0d4f64b5fc8462ff6aa7c574d5fb64b))
* 新增跨平台一键安装脚本与各 CLI 独立安装入口 ([59fc608](https://github.com/iyowei/clis/commit/59fc608b82984519e15c9a5aad455dee68a01822))


### Dependencies

* **@iyowei/sweep:** upgraded to 1.0.0

# Changelog (`@iyowei/sweep-cli`)

> **包名演进说明**: `@iyowei/sweep-cli` (命令 `sweep`) 承继自 `@iyowei/sweep-node-modules-cli` (`sweep-nm`) 并演进为通用多技术栈工作区清理命令行工具 (`1.0.0` 起公开分发; 决策见 [ADR 0021](../sweep/docs/adrs/0021-sweep-general-cleaner-evolution.md))。以下保留原包历史发布记录供追溯。

# @iyowei/sweep-node-modules-cli [0.7.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules-cli@0.6.0...@iyowei/sweep-node-modules-cli@0.7.0) (2026-11-20)


### Features

* 为 cli-updater 自更新增加统一 UI 与异步静默捕获 ([9738e3a](https://github.com/iyowei/clis/commit/9738e3a0b294e204d0ac644b55759b769557fb92))


### Dependencies

* **@iyowei/sweep-node-modules:** upgraded to 1.2.0

# @iyowei/sweep-node-modules-cli [0.6.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules-cli@0.5.1...@iyowei/sweep-node-modules-cli@0.6.0) (2026-11-20)


### Features

* 为 sweep-nm 增加 TTY 实时扫描与清理进度指示器 ([59936a4](https://github.com/iyowei/clis/commit/59936a40a4dae8b2f154019a40833483b442b1e8))

## @iyowei/sweep-node-modules-cli [0.5.1](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules-cli@0.5.0...@iyowei/sweep-node-modules-cli@0.5.1) (2026-11-20)


### Bug Fixes

* 统一 sweep-nm 帮助页配色为主视图同源标准 SGR 单色系 ([237f670](https://github.com/iyowei/clis/commit/237f670d59a0ad0e5a03a2e148482d1738a11c50))


### Dependencies

* **@iyowei/sweep-node-modules:** upgraded to 1.1.1

# @iyowei/sweep-node-modules-cli [0.5.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules-cli@0.4.0...@iyowei/sweep-node-modules-cli@0.5.0) (2026-11-20)


### Features

* 为 create-clis 示例 CLI 模板补齐 --version 与 -V 及双运行时回归测试 ([d571cf5](https://github.com/iyowei/clis/commit/d571cf5a093aa16e5eebeb2725bd8a4612d0ec79))
* 重构全仓 CLI 帮助页为 Apple HIG 分层排版并补齐 codd -V 短旗标 ([7776a59](https://github.com/iyowei/clis/commit/7776a5962ff4ff0690b2d5afe7a1024b19846067))


### Dependencies

* **@iyowei/sweep-node-modules:** upgraded to 1.1.0

# @iyowei/sweep-node-modules-cli [0.4.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules-cli@0.3.0...@iyowei/sweep-node-modules-cli@0.4.0) (2026-11-20)


### Bug Fixes

* update 子命令要求位于参数首位并给出用法提示 ([9ea4368](https://github.com/iyowei/clis/commit/9ea4368ee022d5b4d4ee6dafd04ff6c051619671))
* 保住 update 多行输出并补齐命令面错误上下文 ([b91c891](https://github.com/iyowei/clis/commit/b91c891dbe882bef3717343a6cda77898324ec98))
* 修正 Windows 路径校验、软链拦截与入口判定 ([106036c](https://github.com/iyowei/clis/commit/106036cb5822d3d0d88a0edcfbd0dc14c1480787))
* 修正清单渲染宽字符列宽与根项目名兜底 ([f2e4bc2](https://github.com/iyowei/clis/commit/f2e4bc25d3699f6748c6de13ba33409453ec87f2))
* 修正渲染层家目录缩写与列宽边界 ([bf2b4fe](https://github.com/iyowei/clis/commit/bf2b4fe14fb8f5a8ebb1031ca33384d52c6b7fdf))
* 向导路径绝对化去重并前置拦截配置落盘冲突 ([6efa88a](https://github.com/iyowei/clis/commit/6efa88a4170e36edf9f64323a82401f5e8722c81))
* 启动器隔离工作目录 bunfig 与环境变量 ([df889db](https://github.com/iyowei/clis/commit/df889dbdaaa10aa37494acb380215c4a4a7db9da))
* 未隔离 Bun 改用 process.execPath 重派进入隔离态 ([b381790](https://github.com/iyowei/clis/commit/b381790bb6477700cb2ebb9a7ae6144615a7a780))
* 重做三平台启动器运行时解析与进程派生模型 ([d61719b](https://github.com/iyowei/clis/commit/d61719b92ce94f7311ab9a352d93a5ecdb8a5aba))


### Features

* sweep-nm 新增 update 自更新子命令 ([4178814](https://github.com/iyowei/clis/commit/4178814ffaecdf8b33a38c0043570905532bc45b))
* 命令面新增版本输出并补齐向导根形态校验 ([9b88fae](https://github.com/iyowei/clis/commit/9b88fae325d37874eb4cb7a0a4b706671b038bad))
* 路径风味可显式注入, 测试断言脱离宿主 OS ([00831a9](https://github.com/iyowei/clis/commit/00831a9f010698bac624cc79352334f4339576c9))


### Dependencies

* **@iyowei/sweep-node-modules:** upgraded to 1.0.0

# @iyowei/sweep-node-modules-cli [0.3.0](https://github.com/iyowei/sweep-node-modules/compare/@iyowei/sweep-node-modules-cli@0.2.1...@iyowei/sweep-node-modules-cli@0.3.0) (2026-09-30)


### Bug Fixes

* 收紧启动器 POSIX 分支的 PATH 解析防御 ([cec3c9c](https://github.com/iyowei/sweep-node-modules/commit/cec3c9c85cee66dcc3253f31b4c4751bfa2aa9d5))


### Features

* 帮助页登记 -h 别名 ([1ca2fb0](https://github.com/iyowei/sweep-node-modules/commit/1ca2fb0bdba4c5f61797197523f133cf777356e3))


### Dependencies

* **@iyowei/sweep-node-modules:** upgraded to 0.5.1

## @iyowei/sweep-node-modules-cli [0.2.1](https://github.com/iyowei/sweep-node-modules/compare/@iyowei/sweep-node-modules-cli@0.2.0...@iyowei/sweep-node-modules-cli@0.2.1) (2026-09-29)


* feat!: API 公开面收口, 补齐缺失导出并撤除越界项 ([0d345e2](https://github.com/iyowei/sweep-node-modules/commit/0d345e25ed8ef546ef5e0aee539267cb5421ff76))


### Bug Fixes

* CI conformance 补构建前置, 固化本地全量预演入口 ([d6fd050](https://github.com/iyowei/sweep-node-modules/commit/d6fd0501b6ab0bd8780d67b5718bbf7e9de2c5ae))


### Dependencies

* **@iyowei/sweep-node-modules:** upgraded to 0.5.0


### BREAKING CHANGES

* RenderEntry 类型改由 CLI 包导出, runtimeLabel 与 writeTextFile 不再自 API 包导出, 调用方需自取运行时信息并把写文件改用 node:fs/promises 的 writeFile

# @iyowei/sweep-node-modules-cli [0.2.0](https://github.com/iyowei/sweep-node-modules/compare/@iyowei/sweep-node-modules-cli@0.1.2...@iyowei/sweep-node-modules-cli@0.2.0) (2026-09-29)


* feat!: 跳过集册结果形态落定, 入参解耦并补候选构造 ([6f4f450](https://github.com/iyowei/sweep-node-modules/commit/6f4f450938f79249c159ce2b2bd1b7dffb561122))
* feat!: 公开面刀 B 收口, 安全闸 / 设备边界 / 删除侧结果形态落地 ([1e4ca5f](https://github.com/iyowei/sweep-node-modules/commit/1e4ca5fc4dff62bfae6cb6713d85e18bf81db5e2))
* feat!: 体积告警结构化并补全结果三桶划分 ([d0e26bb](https://github.com/iyowei/sweep-node-modules/commit/d0e26bbc415b2099ec2335afd1b403e9442b30dc))
* feat!: 扫描告警结构化并收紧名单字段必填 ([56a1863](https://github.com/iyowei/sweep-node-modules/commit/56a18632fe7e87f1177a36db48ab86d50ad24633))


### Features

* 编排层 createSweeper 落地, CLI 退化为渲染薄壳 ([5f81bd9](https://github.com/iyowei/sweep-node-modules/commit/5f81bd92c6f24de932f3c6722ae582536e56f164))


### BREAKING CHANGES

* collectSkips / deletionBatch / skipsBatch 第三参改收 SweepPolicy 对象, 调用点改传 { releaseSuspects: <原 boolean> }; RenderEntry.suspect 改必填, 构造处需显式给出该字段
* RejectedTarget 与 AbortedBatch 的 reason 拆为 code 与 message (定位信息进 details / path), FailedTarget 更名 TargetFailure 并把 error 拆为 code / errno / message / partialRisk, findCrossDeviceTargets 的返回由 Map 改为 CrossDeviceEntry[] 数组 (需 has / get 查询的调用方改走 crossDeviceIndex), ValidationResult 新增必填 mappings 字段
* SizeResult.warnings 元素由字符串改为对象, 取原文案读 message, unmeasured 项新增必填 code, 自定义 Sizer 实现须补 basis 并适配 measure 的新签名
* ScanResult.warnings 元素由字符串改为对象, 取原文案读 message, 自定义 Scanner 实现须为 excludeMatches 与 includeMatches 补空数组

## @iyowei/sweep-node-modules-cli [0.1.2](https://github.com/iyowei/sweep-node-modules/compare/@iyowei/sweep-node-modules-cli@0.1.1...@iyowei/sweep-node-modules-cli@0.1.2) (2026-09-29)


### Bug Fixes

* 更正作者标识为 iTonyYo ([2d2be63](https://github.com/iyowei/sweep-node-modules/commit/2d2be633b25455658ed905fbad310b284257a5ec))

## @iyowei/sweep-node-modules-cli [0.1.1](https://github.com/iyowei/sweep-node-modules/compare/@iyowei/sweep-node-modules-cli@0.1.0...@iyowei/sweep-node-modules-cli@0.1.1) (2026-09-29)


### Bug Fixes

* CLI 包依赖改归 devDependencies ([bf77fe2](https://github.com/iyowei/sweep-node-modules/commit/bf77fe2fa62183d25329026e902a4dbe6d392ad2))
* 依赖版本区间改为星号形态修复发布报错 ([ae5ab8c](https://github.com/iyowei/sweep-node-modules/commit/ae5ab8c1a6e76ec271c183fb1f7096fdb9dd2a0b))
* 初始化测试的配置路径改为动态构造 ([68abd73](https://github.com/iyowei/sweep-node-modules/commit/68abd73f3226c740ad4b938ee11eb2ecb20a0cb5))
* 发布闸门脏工作树拒绝原因附路径预览 ([3ea82fc](https://github.com/iyowei/sweep-node-modules/commit/3ea82fce0eb6f40f2d923424a9c48a7d6727674d))
