## @iyowei/codd-cli [1.9.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.9.0...@iyowei/codd-cli@1.9.1) (2026-12-04)


### Bug Fixes

* 补齐 codd-cli 帮助页退出码说明中的 uninstall 子命令 ([b939bab](https://github.com/iyowei/clis/commit/b939bab3189adeea62150f3e45d80e90710e7735))


### Dependencies

* **@iyowei/codd:** upgraded to 1.6.0

# @iyowei/codd-cli [1.9.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.8.2...@iyowei/codd-cli@1.9.0) (2026-12-04)


### Bug Fixes

* codd 清单校验失败前不再提前向 stdout 输出成功顶栏 ([ce95930](https://github.com/iyowei/clis/commit/ce959302d7cb8b9cf7a96d25cabd0cef69b2b809))
* 统一全仓 CLI 取消态 stderr 与 JSON 输出及 130 退出码 ([c86c47c](https://github.com/iyowei/clis/commit/c86c47c5cdb8578c50f187f4ad2cd078d3d065dc))


### Features

* codd 与 codd-cli 支持原生双语透传并移除正则回译 ([e0c51a1](https://github.com/iyowei/clis/commit/e0c51a1f6b03c2d54b3806261fd197715ff7cf21))
* 引入 tools.manifest.json 单源工具清单与安装器同步 ([7c931be](https://github.com/iyowei/clis/commit/7c931be1c2d1b820c72c1f2c21dd95340dcc6e78))


### Dependencies

* **@iyowei/codd:** upgraded to 1.5.0

## @iyowei/codd-cli [1.8.2](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.8.1...@iyowei/codd-cli@1.8.2) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 单源化 CLI 启动器并修复 wake-cli 打包与防劫持缺陷 ([6b18803](https://github.com/iyowei/clis/commit/6b1880382b23a1a748cce24decf3fe025b9a9b1c))


### Dependencies

* **@iyowei/codd:** upgraded to 1.4.3

## @iyowei/codd-cli [1.8.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.8.0...@iyowei/codd-cli@1.8.1) (2026-12-03)


### Bug Fixes

* 加固一键安装脚本与 cli-updater 解压校验并清除示例硬编码代理 ([5d92696](https://github.com/iyowei/clis/commit/5d926965f6a53912845193d2c27b2bc211f07d7c))

# @iyowei/codd-cli [1.8.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.7.0...@iyowei/codd-cli@1.8.0) (2026-12-02)


### Features

* 为 codd-cli 接入 uninstall 子命令 ([93467a0](https://github.com/iyowei/clis/commit/93467a0e141ab58665ab454b73fd7798aedb0ceb))

# @iyowei/codd-cli [1.7.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.6.3...@iyowei/codd-cli@1.7.0) (2026-12-02)


### Features

* 为 codd-cli 统一 --json 结构化输出与非交互错误契约 ([e0abe73](https://github.com/iyowei/clis/commit/e0abe7343a1ba04db3dfe2a70732447b91644619))

## @iyowei/codd-cli [1.6.3](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.6.2...@iyowei/codd-cli@1.6.3) (2026-12-02)


### Bug Fixes

* 修复 codd 前置 --lang 参数无法路由至子命令的问题 ([976cd11](https://github.com/iyowei/clis/commit/976cd110c1c9861e499334da5873ec5bdfecc7b6))
* 补齐 codd 核心错误在英文模式下的本地化映射 ([d07b241](https://github.com/iyowei/clis/commit/d07b24105291973b401ddaefef81a5847d7fead8))

## @iyowei/codd-cli [1.6.2](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.6.1...@iyowei/codd-cli@1.6.2) (2026-12-02)


### Bug Fixes

* 将 codd 向导取消提示由红色报错调整为橙黄警示字形 ([79fe12a](https://github.com/iyowei/clis/commit/79fe12ad482525f4ea37c56997eba88b25edfc23))
* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))


### Dependencies

* **@iyowei/codd:** upgraded to 1.4.1

## @iyowei/codd-cli [1.6.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.6.0...@iyowei/codd-cli@1.6.1) (2026-11-29)


### Bug Fixes

* 在全仓安装器与各 CLI 启动器保留前置选项分隔符透传 ([17c3bc4](https://github.com/iyowei/clis/commit/17c3bc487193b8230afdd0b40b7261a37c224c8a))

# @iyowei/codd-cli [1.6.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.5.1...@iyowei/codd-cli@1.6.0) (2026-11-29)


### Features

* 在 codd-cli 启动器透传 CLIS_ENTRY_ARGV1 入口路径 ([c0df03d](https://github.com/iyowei/clis/commit/c0df03de37a9cfb389651886c957edd2494e082a))

## @iyowei/codd-cli [1.5.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.5.0...@iyowei/codd-cli@1.5.1) (2026-11-27)


### Bug Fixes

* 统一全仓 CLI 帮助页右栏单轴线左对齐并补齐对齐测试 ([7f90ddf](https://github.com/iyowei/clis/commit/7f90ddfe8ec883bc9ed11a289b743082b41a0a48))
* 解耦启动器 'isEntry' 宿主平台依赖并补齐双端单测 ([44c8f29](https://github.com/iyowei/clis/commit/44c8f29277c0f93efa83dfb65147aae8eaee2380))

# @iyowei/codd-cli [1.5.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.4.1...@iyowei/codd-cli@1.5.0) (2026-11-26)


### Features

* 为 cli-updater 增加独立脚本安装来源识别与在线自更新 ([c5448bc](https://github.com/iyowei/clis/commit/c5448bc2f1094d19091441e0f828fb52604c7e8d))
* 为 codd-cli 帮助信息补充文档与源码地址 ([3ec8baa](https://github.com/iyowei/clis/commit/3ec8baa9ab2e712ccf83bc1614fe9ccba9d7575d))
* 新增跨平台一键安装脚本与各 CLI 独立安装入口 ([59fc608](https://github.com/iyowei/clis/commit/59fc608b82984519e15c9a5aad455dee68a01822))

## @iyowei/codd-cli [1.4.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.4.0...@iyowei/codd-cli@1.4.1) (2026-11-26)


### Bug Fixes

* 修复跨包启动器 win32 下空 PATH 未回退读取 Path 的问题 ([1c0c716](https://github.com/iyowei/clis/commit/1c0c7165c5b807d8bb463ef5aeb6a8db7c2d3954))

# @iyowei/codd-cli [1.4.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.3.1...@iyowei/codd-cli@1.4.0) (2026-11-26)


### Features

* 新增 cli-i18n 共享库并为全仓 CLI 接入中英双语与系统语言自适应 ([c6432d2](https://github.com/iyowei/clis/commit/c6432d2ce0d4f64b5fc8462ff6aa7c574d5fb64b))

## @iyowei/codd-cli [1.3.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.3.0...@iyowei/codd-cli@1.3.1) (2026-11-25)


### Bug Fixes

* 修正 codd init 模板根解析与缺失清单提示 ([ce2b502](https://github.com/iyowei/clis/commit/ce2b5022f367a165fc16515fe28cd1180146afd5))
* 兼容 --help 前置的 update 子命令 ([ffdac94](https://github.com/iyowei/clis/commit/ffdac94826289c2ca0970f90cc426ed69e6414f1))
* 分离 stdout 与 stderr 的色彩降级判定 ([f0ff4ba](https://github.com/iyowei/clis/commit/f0ff4ba60abcbd709a3305d1d0d4376acef44377))
* 加固 CLI 启动器隔离校验与入口判定 ([10e24df](https://github.com/iyowei/clis/commit/10e24df3da4e583034da568a7dfb46888dc30b9f))

# @iyowei/codd-cli [1.3.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.2.0...@iyowei/codd-cli@1.3.0) (2026-11-20)


### Features

* **codd,codd-cli:** restore 与 drill 原生支持 weekly/ 周备解析及自动回退 ([eaebb2c](https://github.com/iyowei/clis/commit/eaebb2ce3c316c17780ebb0e2182f06c11e69e30))


### Dependencies

* **@iyowei/codd:** upgraded to 1.3.0

# @iyowei/codd-cli [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.1.0...@iyowei/codd-cli@1.2.0) (2026-11-20)


### Features

* **codd,codd-cli:** 新增备份四重磁盘防爆守卫并优化连接串 Compass 兼容性 ([81f3097](https://github.com/iyowei/clis/commit/81f30974fc07ee2c33f8edd0a2f25c1cfb5fe074))


### Dependencies

* **@iyowei/codd:** upgraded to 1.2.0

# @iyowei/codd-cli [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.0.0...@iyowei/codd-cli@1.1.0) (2026-11-20)


### Features

* **codd,codd-cli:** 兼容 rootless Podman、完善部署指引并新增安全端口推荐 ([d2c9fe8](https://github.com/iyowei/clis/commit/d2c9fe8f56a15e2636c13c399f1a0eee1eab90b6))


### Dependencies

* **@iyowei/codd:** upgraded to 1.1.0
