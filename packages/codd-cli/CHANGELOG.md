## @iyowei/codd-cli [1.11.2](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.11.1...@iyowei/codd-cli@1.11.2) (2026-12-19)


### Dependencies

* **@iyowei/codd:** upgraded to 1.8.2

## @iyowei/codd-cli [1.11.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.11.0...@iyowei/codd-cli@1.11.1) (2026-12-19)


### Bug Fixes

* 加固 codd、redd 与 taut 终端输出及探针子进程（OSC 52/RESP） ([436b937](https://github.com/iyowei/clis/commit/436b937c84d834c63eb7b4b78b728c3022fdec5f))

# @iyowei/codd-cli [1.11.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.10.1...@iyowei/codd-cli@1.11.0) (2026-12-18)


### Bug Fixes

* 钳制 codd/redd top 头部宽度至 80 列内并补宽终端测试 ([456c40f](https://github.com/iyowei/clis/commit/456c40f68e9df130970e9da4375e697a7d61f9d2))


### Features

* 支持离线 SSH 配置推导默认备份目录 ([be09599](https://github.com/iyowei/clis/commit/be0959962c39ff4b7e9966877949a0d0b4f4a9cd))
* 新增 '--bootstrap' 参数并防误删保留未清理首次凭据 ([080be3a](https://github.com/iyowei/clis/commit/080be3a6c49ff4c54d065e319cceb65a3f55c19a))
* 新增 codd top 实时监控面板与单应用连接池预算 ([c6bd7e8](https://github.com/iyowei/clis/commit/c6bd7e88f2db77ffd33f3d66e13b0510a3cc4926))
* 重构一次性凭据卡片与后续步骤终端视图 ([ac8c1da](https://github.com/iyowei/clis/commit/ac8c1da72583ab89549c2e9229fb6c7c566479b2))


### Dependencies

* **@iyowei/codd:** upgraded to 1.8.0

## @iyowei/codd-cli [1.10.1](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.10.0...@iyowei/codd-cli@1.10.1) (2026-12-08)


### Bug Fixes

* 收紧全仓 CLI 帮助页列宽与文案以消除折行并补充契约闸门 ([8d24005](https://github.com/iyowei/clis/commit/8d24005481ff884826cd5fafc829780a47d36eba))

# @iyowei/codd-cli [1.10.0](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.9.2...@iyowei/codd-cli@1.10.0) (2026-12-08)


### Features

* 升级 codd 无敏伴生锁架构并新增 migrate 数据库迁移 ([6a39e54](https://github.com/iyowei/clis/commit/6a39e545c494236efcb651ab3f478c55b93c4460))


### Dependencies

* **@iyowei/codd:** upgraded to 1.7.1

## @iyowei/codd-cli [1.9.2](https://github.com/iyowei/clis/compare/@iyowei/codd-cli@1.9.1...@iyowei/codd-cli@1.9.2) (2026-12-05)


### Bug Fixes

* **cli-i18n,wake,create-clis:** 修复值槽 -- 截断双语 JSON 预扫、兼容 Linux arp 与设备前缀拦截 ([f90374d](https://github.com/iyowei/clis/commit/f90374d1bd16f7a704d46554b00cc5b9e43119ae))
* **cli-i18n:** 修正 POSIX 路径风味误判并补齐 Win32 三斜杠跨盘锚定 ([5453474](https://github.com/iyowei/clis/commit/545347407f354fb00d5b2c579631f024c4bf55e7))
* **cli-i18n:** 统一重复 --lang 最终语言与非吞噬占位并补齐跨 CLI 参数与控制符净化 ([cdea185](https://github.com/iyowei/clis/commit/cdea18581e0065c37e7269b237e6598bf3ecf22e))
* **cli-updater,cli-tty,codd-cli:** 封堵悬空软链与已结束流挂死及 Homebrew 误判 ([d4e9578](https://github.com/iyowei/clis/commit/d4e95781f5bfbe5cc34471c5e04a648be1864c46))
* **cli-updater,installer:** 封堵 Homebrew 环境变量执行劫持、跨分支软链解析与 HTTPS 锁存 ([adf60c4](https://github.com/iyowei/clis/commit/adf60c491d60b5539d83fd931bd97bf143cf25f9))
* **cli:** 对齐全仓 CLI 与模板的语言优先级、终端转义净化与根值旗标作用域 ([c9bfb3f](https://github.com/iyowei/clis/commit/c9bfb3fc48b059d3a64b85244cafb2168e0e0c3b))
* **cli:** 收紧子命令值旗标作用域并统一复用外部错误消毒原语 ([096307b](https://github.com/iyowei/clis/commit/096307b1b729d252a0583badbaa0a263baf88e05))
* **codd,cli-i18n,cli-shells:** 补齐 Podman 信号凭据清理与全仓状态机参数/ANSI/spinner 契约 ([761dbd1](https://github.com/iyowei/clis/commit/761dbd107f0ec846112c54c6e9bcc2985fa9e362))
* **codd,cli-shells:** 补齐演练沙箱信号退出判断与全仓子命令值槽边界 ([7af47b5](https://github.com/iyowei/clis/commit/7af47b507c4acb3afe42e49cd5b2e10d8f0527a4))
* **codd,fan,create-clis:** 消除 POSIX 盘符与反斜杠软链绕过并补齐脚手架祖先软链守卫 ([9644556](https://github.com/iyowei/clis/commit/9644556364e9da81c537b5428de7bcf73d3821e4))
* **codd:** 串行化僵尸写锁回收防竞态、拦截 FIFO 挂死并补齐软链拒写双语透传 ([b8c7ce9](https://github.com/iyowei/clis/commit/b8c7ce985aa75bba3364a09f398bceefef7c5b2a))
* **codd:** 使用单引号转义 K8s 部署与凭据查看建议命令防 Shell 注入 ([7718539](https://github.com/iyowei/clis/commit/7718539641fdb98d336e3e8fb8bce252f20b753d))
* **codd:** 保留 Win32 裸盘符相对形态与 UNC 锚定并补齐清单未折叠路径守卫 ([2810125](https://github.com/iyowei/clis/commit/2810125c414cf2c061d152c27f2a714dc7b9db8f))
* **codd:** 保留原始 workDir 软链预检、补齐 Helm 英文模板与非 systemd 容错 ([55c01c6](https://github.com/iyowei/clis/commit/55c01c63a0565e5484e7001748ff728bc333fe8f))
* **codd:** 修复发布目录切换失败回滚遗漏并加固向导清单安全落盘 ([8bca771](https://github.com/iyowei/clis/commit/8bca7718918a2357f0399ccd61486de696fe36d5))
* **codd:** 修复折叠叶路径覆写、只读备份清理、诊断取消与跨端路径守卫 ([c9ba0c3](https://github.com/iyowei/clis/commit/c9ba0c3291bd4915150827bd21c534d54a50af71))
* **codd:** 统一 Podman 模板 LIFO 信号清理栈并补齐原始终端流预关闭与错误守卫 ([dc89411](https://github.com/iyowei/clis/commit/dc89411f303ca41eda2b45b1130a798e6b28f09b))
* **codd:** 补齐行读取器 SIGINT 收敛与跨端路径边界护栏 ([becd086](https://github.com/iyowei/clis/commit/becd086b2af007ef81d5b94c340b74ee1951ab8a))
* **codd:** 锚定 Win32 正斜杠 UNC 软链守卫、修复演练进程泄漏并透传 K8s TZ ([9abcedc](https://github.com/iyowei/clis/commit/9abcedc6672b0065660b1beb1092657cf674ca7f))
* **codd:** 锚定 Win32 跨盘根相对路径软链校验并补齐向导外部 SIGINT 终端恢复 ([ab2d745](https://github.com/iyowei/clis/commit/ab2d745c0556d99e4a7e5939b2fa39de09613b2b))
* **codd:** 锚定空或相对 workDir 软链守卫并拦截尾点与未折叠文件软链 ([1ee692f](https://github.com/iyowei/clis/commit/1ee692f38df62a23bf19996907e1a4f7953f7be5))
* **installer:** 修复 wget 逐跳重定向路径解析、跨协议阻断与保留目录对称性 ([4a0ce25](https://github.com/iyowei/clis/commit/4a0ce25371088419a8731f3348ac0a58cc23c7cb))
* **installer:** 封堵安装脚本大写 HTTPS 降级、悬空软链卸载与垫片变量继承 ([f4e591d](https://github.com/iyowei/clis/commit/f4e591d21cf5adf9a298ff8c2bcaa30a3569df3c))
* **installer:** 清除 BUN_OPTIONS 与非标识符 npm_config、锁死依赖协议白名单并修复单包临时目录竞态 ([a5e16af](https://github.com/iyowei/clis/commit/a5e16afb4f11844e672d8aa19ef3f11e0bb4982c))
* **installer:** 统一大写 HTTPS 校验、修复 wget 签名查询串误杀并同步卸载护栏 ([1f7ad6a](https://github.com/iyowei/clis/commit/1f7ad6aa56c69b175f8ec06e1731d9ddf90eed95))
* **installer:** 隔离依赖安装配置、修复非 ASCII 垫片与 8.3 短名守卫并拒绝空校验参数 ([d32b360](https://github.com/iyowei/clis/commit/d32b360af0f4c9cda41970d4ab03f84fd0f58f24))
* **launcher:** 收口启动器 TTY 防重发 SIGINT 与全仓 CLI 取消收尾护盾并禁 Windows 强杀 ([7b8bc70](https://github.com/iyowei/clis/commit/7b8bc703964f3aa26570e758b7e43396761504ec))
* **launcher:** 转发启动器信号防终端锁死孤儿并静默 create-clis JSON 安装钩子 ([c105627](https://github.com/iyowei/clis/commit/c10562765f345135bdd2c02a117ade1cacaebaf9))
* **scripts,install:** 加固 wget 逐跳 HTTPS 防降级、Homebrew 与清单代码生成白名单及 ci-remote SSH 注入防护 ([0fb9066](https://github.com/iyowei/clis/commit/0fb90664216c58f86d064abea3e8fc0bb315804d))
* **scripts:** 拦截 ci-remote 点段与 UNC 目录并同步 Win32 启动器入口线索 ([0f46c91](https://github.com/iyowei/clis/commit/0f46c9156b755055616cb4f926b6f4d9e8b52f39))
* 修复 new:tool 落盘自动格式化、收紧 wake list/doctor 旗标校验并同步文档口径 ([67ff188](https://github.com/iyowei/clis/commit/67ff1888b133948be185562b0a98b99ed2156c78))
* 修复 Windows 安装垫片吞退出码、install.sh 降级拦截及卸载收口缺陷 ([9734bb6](https://github.com/iyowei/clis/commit/9734bb6cd3265de43065244f4b03f919dee99a38))
* 加固安装器与 cli-updater 逐跳防降级下载、PATH 转义及 Windows 卸载收口 ([dc9698c](https://github.com/iyowei/clis/commit/dc9698cad86a9387502c0550d055598aeec2d60b))
* 加固跨端原始路径防软链越界写、家目录防崩溃、codd 原子状态锁与 Windows 路径拦截 ([403a808](https://github.com/iyowei/clis/commit/403a8086dbc8a542dc375ae39731c15e8ffe819f))
* 消除 Windows .cmd 引号奇偶反转命令注入、剥离暂存私有 devDeps 并加固 Windows 卸载守卫 ([5935aff](https://github.com/iyowei/clis/commit/5935aff440847f5eda42cf7f4f9cae272ad1b70f))
* 统一全仓 CLI 布尔与带值旗标契约、启动器守卫并修复 new:tool、发版锁同步与文档漂移 ([2f5aa13](https://github.com/iyowei/clis/commit/2f5aa13b06fed56d96edd2b20cdb488d23187f69))
* 统一全仓 CLI 的 -- 选项终止符与控制面参数校验契约 ([197694b](https://github.com/iyowei/clis/commit/197694b48fc2872b4f5c27acab080161fd166b5c))


### Dependencies

* **@iyowei/codd:** upgraded to 1.6.1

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
