## create-clis [2.1.1](https://github.com/iyowei/clis/compare/create-clis@2.1.0...create-clis@2.1.1) (2026-12-22)


### Bug Fixes

* 补齐 create-clis 模板清单缺失的 tools-manifest 条目 ([3f144e3](https://github.com/iyowei/clis/commit/3f144e310ad9ed15585706299592eecc6e57a201))

# create-clis [2.1.0](https://github.com/iyowei/clis/compare/create-clis@2.0.3...create-clis@2.1.0) (2026-12-19)


### Features

* 扩充跨平台静态闸门至 19 项红线 ([586b987](https://github.com/iyowei/clis/commit/586b987ea790f57f3bbc853fd9e218cb6eb66ce0))

## create-clis [2.0.3](https://github.com/iyowei/clis/compare/create-clis@2.0.2...create-clis@2.0.3) (2026-12-19)


### Bug Fixes

* 加固 create-clis 词汇校验、环境剥离与格式化性能 ([4f098dd](https://github.com/iyowei/clis/commit/4f098ddef307ce6736015266f0503ff3561a2e2f))

## create-clis [2.0.2](https://github.com/iyowei/clis/compare/create-clis@2.0.1...create-clis@2.0.2) (2026-12-08)


### Bug Fixes

* **ci:** 修复跨平台超时扫描器词法与辅助函数盲区并补齐模板骨架超时与自检 ([97e9b97](https://github.com/iyowei/clis/commit/97e9b97a345774c9a8d1f4f984202e88e6bf26e4))

## create-clis [2.0.1](https://github.com/iyowei/clis/compare/create-clis@2.0.0...create-clis@2.0.1) (2026-12-05)


### Bug Fixes

* **cli-i18n,wake,create-clis:** 修复值槽 -- 截断双语 JSON 预扫、兼容 Linux arp 与设备前缀拦截 ([f90374d](https://github.com/iyowei/clis/commit/f90374d1bd16f7a704d46554b00cc5b9e43119ae))
* **cli-updater,cli-tty,codd-cli:** 封堵悬空软链与已结束流挂死及 Homebrew 误判 ([d4e9578](https://github.com/iyowei/clis/commit/d4e95781f5bfbe5cc34471c5e04a648be1864c46))
* **cli-updater,installer:** 封堵 Homebrew 环境变量执行劫持、跨分支软链解析与 HTTPS 锁存 ([adf60c4](https://github.com/iyowei/clis/commit/adf60c491d60b5539d83fd931bd97bf143cf25f9))
* **cli-updater:** 隔离更新期预加载与协议白名单并同步脚手架 Windows 批处理防注入 ([4eb4e1c](https://github.com/iyowei/clis/commit/4eb4e1c5181b846d6c1632baa8d21b00255186ed))
* **cli:** 对齐全仓 CLI 与模板的语言优先级、终端转义净化与根值旗标作用域 ([c9bfb3f](https://github.com/iyowei/clis/commit/c9bfb3fc48b059d3a64b85244cafb2168e0e0c3b))
* **cli:** 收紧子命令值旗标作用域并统一复用外部错误消毒原语 ([096307b](https://github.com/iyowei/clis/commit/096307b1b729d252a0583badbaa0a263baf88e05))
* **codd,cli-i18n,cli-shells:** 补齐 Podman 信号凭据清理与全仓状态机参数/ANSI/spinner 契约 ([761dbd1](https://github.com/iyowei/clis/commit/761dbd107f0ec846112c54c6e9bcc2985fa9e362))
* **codd,cli-shells:** 补齐演练沙箱信号退出判断与全仓子命令值槽边界 ([7af47b5](https://github.com/iyowei/clis/commit/7af47b507c4acb3afe42e49cd5b2e10d8f0527a4))
* **codd,fan,create-clis:** 消除 POSIX 盘符与反斜杠软链绕过并补齐脚手架祖先软链守卫 ([9644556](https://github.com/iyowei/clis/commit/9644556364e9da81c537b5428de7bcf73d3821e4))
* **codd:** 修复折叠叶路径覆写、只读备份清理、诊断取消与跨端路径守卫 ([c9ba0c3](https://github.com/iyowei/clis/commit/c9ba0c3291bd4915150827bd21c534d54a50af71))
* **codd:** 补齐行读取器 SIGINT 收敛与跨端路径边界护栏 ([becd086](https://github.com/iyowei/clis/commit/becd086b2af007ef81d5b94c340b74ee1951ab8a))
* **create-clis:** 拦截 --repo 注释逃逸代码注入并修复非 GitHub 模板单测与 Windows 钩子解析 ([39ad500](https://github.com/iyowei/clis/commit/39ad500bfb2b449b9c5af95082143b89d0761afd))
* **create-clis:** 补全模板快照 ci-remote-safety.ts 并新增相对导入闭包闸门 ([4ad9c3e](https://github.com/iyowei/clis/commit/4ad9c3e242bae7e6d4ffbe45e75ba6cb81ee5b60))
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
* **sweep,wake,codd,create-clis,cli-i18n:** 保留默认配置未折叠路径、统一平台路径原语并补齐脚手架盘符与权限守卫 ([cca8be9](https://github.com/iyowei/clis/commit/cca8be93ce931e781d613e26aa8b43cdcba08f1f))
* **wake,create-clis:** 隔离中继保留子命令目标名并拦截普通文件祖先穿越 ([fae30fd](https://github.com/iyowei/clis/commit/fae30fd4932252091ad3f4595af05a07d3e35ad0))
* 修复 lang 环境覆盖假报与摘要语言泄漏并对齐全仓控制面参数路由与契约门禁 ([a5e1254](https://github.com/iyowei/clis/commit/a5e1254679805c04cc83b8080700e3450e9a559b))
* 修复 Windows 安装垫片吞退出码、install.sh 降级拦截及卸载收口缺陷 ([9734bb6](https://github.com/iyowei/clis/commit/9734bb6cd3265de43065244f4b03f919dee99a38))
* 加固安装器与 cli-updater 逐跳防降级下载、PATH 转义及 Windows 卸载收口 ([dc9698c](https://github.com/iyowei/clis/commit/dc9698cad86a9387502c0550d055598aeec2d60b))
* 消除 Windows .cmd 引号奇偶反转命令注入、剥离暂存私有 devDeps 并加固 Windows 卸载守卫 ([5935aff](https://github.com/iyowei/clis/commit/5935aff440847f5eda42cf7f4f9cae272ad1b70f))
* 消除 Windows CWD 裸名调用残留并加固批处理入口与仓库 URL 校验 ([c56436d](https://github.com/iyowei/clis/commit/c56436de927928bc23a75c459e62f397e84c64fb))
* 禁止生产源码裸名调用 reg.exe 与 git 并固化 Windows 防 CWD 劫持门禁 ([7bbd4ab](https://github.com/iyowei/clis/commit/7bbd4ab0bcd9424957c73f61a4834572b4483ec3))
* 统一全仓 CLI 布尔与带值旗标契约、启动器守卫并修复 new:tool、发版锁同步与文档漂移 ([2f5aa13](https://github.com/iyowei/clis/commit/2f5aa13b06fed56d96edd2b20cdb488d23187f69))

# create-clis [2.0.0](https://github.com/iyowei/clis/compare/create-clis@1.14.0...create-clis@2.0.0) (2026-12-04)


* feat!: 移除 create-clis 的 full 档位并收敛为 core 与 standard 两档 ([11d305a](https://github.com/iyowei/clis/commit/11d305a22bffa379000a1fdc09e7608218fe0fc0))


### Bug Fixes

* 拦截 create-clis 非首位 uninstall 子命令防误建目录 ([56cc87f](https://github.com/iyowei/clis/commit/56cc87f81b923c4769a95b32751d8d04d1cdd0f3))


### BREAKING CHANGES

* create-clis 不再接受 full 档位参数，原使用 full 档位的调用请改用默认 standard 档位

# create-clis [1.14.0](https://github.com/iyowei/clis/compare/create-clis@1.13.3...create-clis@1.14.0) (2026-12-04)


### Bug Fixes

* 统一全仓 CLI 取消态 stderr 与 JSON 输出及 130 退出码 ([c86c47c](https://github.com/iyowei/clis/commit/c86c47c5cdb8578c50f187f4ad2cd078d3d065dc))


### Features

* create-clis 支持原生双语透传并移除正则回译 ([0554625](https://github.com/iyowei/clis/commit/05546254be847d718260cc70ffd236e60985098e))
* 引入 tools.manifest.json 单源工具清单与安装器同步 ([7c931be](https://github.com/iyowei/clis/commit/7c931be1c2d1b820c72c1f2c21dd95340dcc6e78))

## create-clis [1.13.3](https://github.com/iyowei/clis/compare/create-clis@1.13.2...create-clis@1.13.3) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 单源化 CLI 启动器并修复 wake-cli 打包与防劫持缺陷 ([6b18803](https://github.com/iyowei/clis/commit/6b1880382b23a1a748cce24decf3fe025b9a9b1c))

## create-clis [1.13.2](https://github.com/iyowei/clis/compare/create-clis@1.13.1...create-clis@1.13.2) (2026-12-03)


### Bug Fixes

* 为 create-clis 模板骨架 CLI 帮助补齐退出码段落以通过 lint:cli ([e916636](https://github.com/iyowei/clis/commit/e91663686afcf6204a85d683c3a3cee4790d4e85))

## create-clis [1.13.1](https://github.com/iyowei/clis/compare/create-clis@1.13.0...create-clis@1.13.1) (2026-12-03)


### Bug Fixes

* 拆分 ci-env 辅助模块以维持 scripts/ci.ts 步骤字面量形态供模板裁剪 ([dc1eefe](https://github.com/iyowei/clis/commit/dc1eefe82f3155b7ed5454443e81f4e1f42f138f))

# create-clis [1.13.0](https://github.com/iyowei/clis/compare/create-clis@1.12.0...create-clis@1.13.0) (2026-12-02)


### Features

* 为 create-clis 接入 uninstall 子命令并校准产物体积上限 ([aad015f](https://github.com/iyowei/clis/commit/aad015fc96015546b606b9bb3f590da2b6d9f8b8))

# create-clis [1.12.0](https://github.com/iyowei/clis/compare/create-clis@1.11.2...create-clis@1.12.0) (2026-12-02)


### Features

* 为 create-clis 与模板骨架统一 --json 结构化输出契约 ([0612ccb](https://github.com/iyowei/clis/commit/0612ccbdca133fd9cfc3d785fa3244e0b0161c44))

## create-clis [1.11.2](https://github.com/iyowei/clis/compare/create-clis@1.11.1...create-clis@1.11.2) (2026-12-02)


### Bug Fixes

* 修复 create-clis 前置 --lang 无法路由至子命令的问题 ([1aed4d2](https://github.com/iyowei/clis/commit/1aed4d23b899e984a46b9947c86363bccf96a075))
* 补齐 create-clis 脚手架收尾钩子与错误的英文输出 ([4ac1073](https://github.com/iyowei/clis/commit/4ac1073cf15d03d6f44b99f98967c22c7b975476))

## create-clis [1.11.1](https://github.com/iyowei/clis/compare/create-clis@1.11.0...create-clis@1.11.1) (2026-12-02)


### Bug Fixes

* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))
* 统一脚手架交互提问层级并补全 EOF 换行与警示取消终态 ([40a34a2](https://github.com/iyowei/clis/commit/40a34a2d5c3f1975f2771f6045ef8609491bc048))

# create-clis [1.11.0](https://github.com/iyowei/clis/compare/create-clis@1.10.0...create-clis@1.11.0) (2026-11-30)


### Features

* 新增 '@iyowei/tty-color' 终端色彩探测与样式共享库 ([a00af8c](https://github.com/iyowei/clis/commit/a00af8c6472f8d50e4964201842639bec64e0c2a))
* 新增 '@iyowei/tty-spinner' 终端进度旋转与流光渲染共享库 ([38bc015](https://github.com/iyowei/clis/commit/38bc01595a54b167e3a2c85385d68c25c8d478ca))
* 新增 '@iyowei/tty-width' 终端列宽与排版原语共享库 ([7f4fdfd](https://github.com/iyowei/clis/commit/7f4fdfdb95e453fbc0f5a4a4d0ba7645208b7f85))

# create-clis [1.10.0](https://github.com/iyowei/clis/compare/create-clis@1.9.0...create-clis@1.10.0) (2026-11-30)


### Features

* 新增跨平台与锁文件静态闸门及 SSH 真机 CI 预演入口 ([6370b97](https://github.com/iyowei/clis/commit/6370b97a1aef5fb37869682e987d7b2cf5609647))

# create-clis [1.9.0](https://github.com/iyowei/clis/compare/create-clis@1.8.0...create-clis@1.9.0) (2026-11-29)


### Bug Fixes

* 在全仓安装器与各 CLI 启动器保留前置选项分隔符透传 ([17c3bc4](https://github.com/iyowei/clis/commit/17c3bc487193b8230afdd0b40b7261a37c224c8a))


### Features

* 新增跨工作区 CLI 契约一致性闸门脚本 ([ba50fef](https://github.com/iyowei/clis/commit/ba50fef7886f933be63a14e2a6409eabb52d8da5))

# create-clis [1.8.0](https://github.com/iyowei/clis/compare/create-clis@1.7.0...create-clis@1.8.0) (2026-11-29)


### Features

* 在 create-clis 启动器透传 CLIS_ENTRY_ARGV1 入口路径 ([fc7877f](https://github.com/iyowei/clis/commit/fc7877fbcdecd333fdeae1825b38a71e4a361d15))

# create-clis [1.7.0](https://github.com/iyowei/clis/compare/create-clis@1.6.0...create-clis@1.7.0) (2026-11-27)


### Bug Fixes

* 统一全仓 CLI 帮助页右栏单轴线左对齐并补齐对齐测试 ([7f90ddf](https://github.com/iyowei/clis/commit/7f90ddfe8ec883bc9ed11a289b743082b41a0a48))
* 解耦启动器 'isEntry' 宿主平台依赖并补齐双端单测 ([44c8f29](https://github.com/iyowei/clis/commit/44c8f29277c0f93efa83dfb65147aae8eaee2380))


### Features

* 新增 wake 跨网段 Wake-on-LAN 远程唤醒 CLI 与 API 包 ([a1d6611](https://github.com/iyowei/clis/commit/a1d66115afa50701db3a1329e19e3a924b67eee2))

# create-clis [1.6.0](https://github.com/iyowei/clis/compare/create-clis@1.5.1...create-clis@1.6.0) (2026-11-26)


### Bug Fixes

* 统一各 CLI 帮助面板的章节高亮与说明压暗层级 ([fa343a3](https://github.com/iyowei/clis/commit/fa343a3008404fb7f690440ed30f490a0cb40cbb))


### Features

* 为 create-clis 帮助信息补充文档与源码地址 ([e74ff16](https://github.com/iyowei/clis/commit/e74ff16269d2df8739f6bcbaee4c07d005a909b9))
* 支持 create-clis 缺失全局 Bun 时回退隔离私有运行时 ([6d350f6](https://github.com/iyowei/clis/commit/6d350f607e57e0b0b3f7436bb685584ccdacc4d2))
* 新增跨平台一键安装脚本与各 CLI 独立安装入口 ([59fc608](https://github.com/iyowei/clis/commit/59fc608b82984519e15c9a5aad455dee68a01822))

## create-clis [1.5.1](https://github.com/iyowei/clis/compare/create-clis@1.5.0...create-clis@1.5.1) (2026-11-26)


### Bug Fixes

* 修复跨包启动器 win32 下空 PATH 未回退读取 Path 的问题 ([1c0c716](https://github.com/iyowei/clis/commit/1c0c7165c5b807d8bb463ef5aeb6a8db7c2d3954))

# create-clis [1.5.0](https://github.com/iyowei/clis/compare/create-clis@1.4.1...create-clis@1.5.0) (2026-11-26)


### Features

* 新增 cli-i18n 共享库并为全仓 CLI 接入中英双语与系统语言自适应 ([c6432d2](https://github.com/iyowei/clis/commit/c6432d2ce0d4f64b5fc8462ff6aa7c574d5fb64b))

## create-clis [1.4.1](https://github.com/iyowei/clis/compare/create-clis@1.4.0...create-clis@1.4.1) (2026-11-25)


### Bug Fixes

* **ci,create-clis:** 兼容最小模板 CLI 未知参数返回码并补齐契约回归测试 ([b351f43](https://github.com/iyowei/clis/commit/b351f436a2aeecddd1bb5a57d20b9ae267260f75))

# create-clis [1.4.0](https://github.com/iyowei/clis/compare/create-clis@1.3.0...create-clis@1.4.0) (2026-11-25)


### Bug Fixes

* 加固 CLI 启动器隔离校验与入口判定 ([10e24df](https://github.com/iyowei/clis/commit/10e24df3da4e583034da568a7dfb46888dc30b9f))
* 收窄模板禁词派生至领域包短名 ([fffad5d](https://github.com/iyowei/clis/commit/fffad5de5c7d2e51d6b294ff46eb29a52a388b02))
* 档位裁剪补齐配置族死路径与设计索引联动 ([02b7a7e](https://github.com/iyowei/clis/commit/02b7a7e425cf6a8c9e174012d50118bb8dadb449))
* 泛化反斜杠词汇并补启动器自证单测 ([78d2a47](https://github.com/iyowei/clis/commit/78d2a47b06a3e1512794506fb13ee40f2eeaa688))
* 补 CLI 参数守卫与仓库地址归一化 ([001ffb1](https://github.com/iyowei/clis/commit/001ffb1fb2fa87bf7cd18abd30a7f2854134735f))
* 词汇替换补反引号复合形态防占位残留 ([81d4bc0](https://github.com/iyowei/clis/commit/81d4bc001d425175971cbda431680bfca344dbf6))


### Features

* full 档预置可运行协议使开箱即绿 ([7c23fcf](https://github.com/iyowei/clis/commit/7c23fcf904d2db72d5e3385e3a4c144629ae5623))
* 扩面增强档裁剪规则并物理化文档摘除 ([a4d0996](https://github.com/iyowei/clis/commit/a4d0996e617d9c00102826078390b9f21d63583e))
* 支持复合形态词表替换并复核模板词汇 ([c5601f1](https://github.com/iyowei/clis/commit/c5601f10933c17d537adeb97acc0118618d5dbc3))
* 新增 fan macOS 风扇转速控制双包 ([0a74234](https://github.com/iyowei/clis/commit/0a742341aa1ff0089f9c6fd8903c0f077b97b2f3))
* 模板清单纳入转写引擎与协议骨架并补档位端到端验证 ([a31647c](https://github.com/iyowei/clis/commit/a31647c05e7b7ed26b445738467524ef9ea1fc61))
* 模板骨架预置行为契约、金样本与变异目标 ([d5b3e5d](https://github.com/iyowei/clis/commit/d5b3e5d583320f4ce30e62762156bbccdedb0261))
* 补齐模板转写差分模糊测试与档位裁剪 ([0f03699](https://github.com/iyowei/clis/commit/0f036991be1a2e0cd0fc01e2a9cab27e35f985fe))
* 重量级冒烟补 full 档端到端并拆分断言辅助模块 ([0b5c380](https://github.com/iyowei/clis/commit/0b5c380383b7879f4fec26f96ed42a8dc7e01a72))

# create-clis [1.3.0](https://github.com/iyowei/clis/compare/create-clis@1.2.0...create-clis@1.3.0) (2026-11-20)


### Features

* 新增 extract-shared-package 跨包复用抽离 skill ([18d50aa](https://github.com/iyowei/clis/commit/18d50aab58e9c775cc2fd28517f5dd6c8e60e89d))

# create-clis [1.2.0](https://github.com/iyowei/clis/compare/create-clis@1.1.0...create-clis@1.2.0) (2026-11-20)


### Features

* 为 create-clis 示例 CLI 模板补齐 --version 与 -V 及双运行时回归测试 ([d571cf5](https://github.com/iyowei/clis/commit/d571cf5a093aa16e5eebeb2725bd8a4612d0ec79))
* 重构全仓 CLI 帮助页为 Apple HIG 分层排版并补齐 codd -V 短旗标 ([7776a59](https://github.com/iyowei/clis/commit/7776a5962ff4ff0690b2d5afe7a1024b19846067))

# create-clis [1.1.0](https://github.com/iyowei/clis/compare/create-clis@1.0.0...create-clis@1.1.0) (2026-11-20)


### Bug Fixes

* 修正 full 档协议路径提示指向包内目录 ([b96f7e7](https://github.com/iyowei/clis/commit/b96f7e77264d038a98a23c4251c896857e4af8c5))
* 修正 scope 残留检测的短词失明与拼缝误报 ([1cc52c7](https://github.com/iyowei/clis/commit/1cc52c7c42283943bcaab82d9af0abf9a6a65be5))
* 修正残留检测对目标词汇超集的误报 ([b293226](https://github.com/iyowei/clis/commit/b29322616824f850ee46be60072b3be1b044d56d))
* 加固 create-clis 的 Windows 启动与模板裁剪 ([7abdc2a](https://github.com/iyowei/clis/commit/7abdc2a60d2d75b51e345b1cb4ac07de1b78df4b))
* 加固生成收尾 hook 的跨平台子进程与错误指引 ([e039f2f](https://github.com/iyowei/clis/commit/e039f2fd0e445fa68d03e58003df11dfb36a84b4))
* 双包派生与模板清单识别仓内共享私有库 ([3dc6199](https://github.com/iyowei/clis/commit/3dc6199d9a04e3a66ed99b6dfd7b194ab3ef0c70))
* 启动器强制隔离 Bun 配置与环境文件 ([04a06ec](https://github.com/iyowei/clis/commit/04a06ecc06872ebcabda0407b26510cb29cd6143))
* 把模板 API 包换成不含 sweep 内部实现的中性骨架 ([3eb0ec2](https://github.com/iyowei/clis/commit/3eb0ec23aeda1881c491fbea488e8bcf6caa57b6))
* 收紧 tier workflow job 裁剪并改用词法走查定位代码块 ([cb78130](https://github.com/iyowei/clis/commit/cb7813034de1cc7de27f3367028728cab3a2e295))
* 未隔离 Bun 改用 process.execPath 重派进入隔离态 ([b381790](https://github.com/iyowei/clis/commit/b381790bb6477700cb2ebb9a7ae6144615a7a780))
* 模板发布自证递归扫描产物目录 ([235af77](https://github.com/iyowei/clis/commit/235af77ff147b84011de3236894b8455cb0eae4e))
* 模板快照消除私有包路径与镜像源泄漏 ([63cc887](https://github.com/iyowei/clis/commit/63cc8871cc74da92b2a085b525cca97a824ae3db))
* 模板构建改为全检通过后再写盘, 失败不留半成品 ([1f473e4](https://github.com/iyowei/clis/commit/1f473e4282a3eb3e1f031ed2f7b0580a2074b51f))
* 模板资产与生成物保留可执行权限位 ([11d9612](https://github.com/iyowei/clis/commit/11d9612af72d67b0ae86a317fc0d3b49ef4edacb))
* 重做 CLI 旗标解析与交互命名, 前移目标目录校验 ([8f88f15](https://github.com/iyowei/clis/commit/8f88f15a91febf5cabf9eaa48c89ee5581dfe7fc))
* 重做三平台启动器运行时解析与进程派生模型 ([d61719b](https://github.com/iyowei/clis/commit/d61719b92ce94f7311ab9a352d93a5ecdb8a5aba))


### Features

* collectFacts 支持注入 pack 事实 ([08f77b6](https://github.com/iyowei/clis/commit/08f77b699839e326f6ff20eb40baa4a71628c9a7))
* create-clis 新增 update 自更新子命令 ([43208e5](https://github.com/iyowei/clis/commit/43208e57247cefa6cf32d1a22494d17769918e67))
* 档位裁剪摘除增强档 workflow job ([786fb6b](https://github.com/iyowei/clis/commit/786fb6b88be202ac04175e8179c9a33f96eaf2d3))
* 模板根包补齐 format-check 脚本 ([83047f1](https://github.com/iyowei/clis/commit/83047f10aa0de9f2efc24578a4eb8fc651597dc1))

# create-clis 1.0.0 (2026-10-01)


### Bug Fixes

* next steps 补 full 档红态提示 ([b2ea203](https://github.com/iyowei/clis/commit/b2ea2037fcc06e3bb3bb92a6c2de6405d3c3e619))
* 二道自检排除与目标词汇重合的形态 ([48d2a52](https://github.com/iyowei/clis/commit/48d2a52165b55ddb9c4d3b3b436d4392fe259e6d))
* 修正 create-clis 点目录参数被当作项目名 ([ceb26ce](https://github.com/iyowei/clis/commit/ceb26ce068796ae934f94d839a02fa3fcf10959a))
* 修正 next steps 指向生成物中不存在的文档 ([e1d0516](https://github.com/iyowei/clis/commit/e1d051632f7ed1da051f11ef37b96f9249ae952e))
* 包隔离机制由 ignorePackages 登记改为 private 标记 ([2df3097](https://github.com/iyowei/clis/commit/2df30975d11aa6d1aeb600afdc639a874422023b))
* 替换引擎移除裸词替换形态 ([9b00c30](https://github.com/iyowei/clis/commit/9b00c30dfee46d509c997655217251bffe9327e5))
* 模板 .gitignore 与 .npmrc 改载体名随包并在生成期还原 ([e2a7b40](https://github.com/iyowei/clis/commit/e2a7b40e5fe1bb84a64b948397045d85843254dd))
* 模板占位符改用双花括号大写形态 ([de7cc80](https://github.com/iyowei/clis/commit/de7cc8002a60c01218b5cb08da4e533c41232591))
* 模板清单四条目改判 reset 并补骨架 ([43c84f6](https://github.com/iyowei/clis/commit/43c84f6a193bd0a2b5be8c40a758f12d4ba64d24))
* 模板清单补正产品短名面, 10 条登记改判泛化 ([b579062](https://github.com/iyowei/clis/commit/b579062bbaf6a00e96baa028008440f045b43be5))
* 模板清单词面收窄, 10 条登记退出泛化面 ([6447e15](https://github.com/iyowei/clis/commit/6447e15832a15b24f2c2794938303aa48b1478ca))
* 生成物示例包改用中性骨架, 阻断原产品元数据外泄 ([24607aa](https://github.com/iyowei/clis/commit/24607aaccadf2f8fa8c4dda5abedb5999d578917))
* 目标拒绝类失败不再谎报半成品 ([4cd343b](https://github.com/iyowei/clis/commit/4cd343b41b9f6fbf7c028abbaff613140753f880))
* 补 turbo 构建缓存键的根级输入面 ([9e3aec3](https://github.com/iyowei/clis/commit/9e3aec3eb9c4af31817515f9f24e4d18c14ea3d6))
* 补齐生成期裸 slug 形态的替换回退 ([7af6b18](https://github.com/iyowei/clis/commit/7af6b18982cca4cf6867e39c0e28c5667f8f8681))
* 裁剪模板时摘净孤儿载体声明与来源导入 ([859b665](https://github.com/iyowei/clis/commit/859b665e9f6cc41ac874a2c97bf3dcd189ea14ab))
* 裁剪补齐根 package.json 脚本面, 消除悬空脚本 ([571730e](https://github.com/iyowei/clis/commit/571730e4c7b5b36add2b4c262840f6a47894e679))


### Features

* 实装 create-clis 发行面与发布自证链 ([5bee073](https://github.com/iyowei/clis/commit/5bee073469b8545e1cb93266a34b1f9488b857e6))
* 新增 create-clis 变量收集与交互问答 ([d314a3e](https://github.com/iyowei/clis/commit/d314a3e85f30c28244c02c70a57f022051240886))
* 新增 create-clis 档位裁剪能力 ([a49e18b](https://github.com/iyowei/clis/commit/a49e18bc9d8b9dde30b071f4531823c74e3a61b5))
* 新增 create-clis 模板快照构建链 ([60d7ab8](https://github.com/iyowei/clis/commit/60d7ab8650b01f4a0650e3ab4f0ec80058b2e731))
* 新增 create-clis 模板清单登记表与自证测试 ([5a3cd1f](https://github.com/iyowei/clis/commit/5a3cd1fcddedf1be13eccf3c15ca207285d8ad71))
* 新增 create-clis 生成主流程 ([351224d](https://github.com/iyowei/clis/commit/351224d1c2ed03030068c6877f8b3d4e53025020))
* 新增 create-clis 生成器包, 工作区判据适配第二个工具包 ([17473d7](https://github.com/iyowei/clis/commit/17473d7e88acd4d882d848de98998d5898aee0c9))
* 新增模板泛化替换引擎与自证测试 ([93b470b](https://github.com/iyowei/clis/commit/93b470b07c3af3203e58274705718ca0830d4fc7))
