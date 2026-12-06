# @iyowei/fan [1.9.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.8.0...@iyowei/fan@1.9.0) (2026-12-06)


### Features

* 将 fan boost 升级为起速与满速双阈值线性散热曲线 ([60073c5](https://github.com/iyowei/clis/commit/60073c55070c8f0a510533d0dcdb9d8ad48320d8))

# @iyowei/fan [1.8.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.7.2...@iyowei/fan@1.8.0) (2026-12-05)


### Features

* 新增 'fan boost' 子命令并支持自定义积极散热阈值 ([8f1eaae](https://github.com/iyowei/clis/commit/8f1eaae15425d0fd568b3e45657b3dbb1f626506))

## @iyowei/fan [1.7.2](https://github.com/iyowei/clis/compare/@iyowei/fan@1.7.1...@iyowei/fan@1.7.2) (2026-12-05)


### Bug Fixes

* **cli-i18n,fan,wake:** 阻断同文件自穿越路径绕过并补齐 wake 可执行权限校验 ([0a84c7b](https://github.com/iyowei/clis/commit/0a84c7bb067aa495299ab1657ccf073cc54bc023))
* **codd,fan,create-clis:** 消除 POSIX 盘符与反斜杠软链绕过并补齐脚手架祖先软链守卫 ([9644556](https://github.com/iyowei/clis/commit/9644556364e9da81c537b5428de7bcf73d3821e4))
* **fan,fan-cli:** 收紧离线状态软链预检与升级后守护同步入口校验 ([742bcf4](https://github.com/iyowei/clis/commit/742bcf41fc91c389acda5057fcc6df2481f7cda9))
* **fan,wake:** 统一折叠状态与配置路径阻断 nonexistent/.. 绕过并收紧可执行校验 ([dfc55b5](https://github.com/iyowei/clis/commit/dfc55b501fcbd5e6da56585906b94e253fabaa26))
* **fan:** 修复不可遍历父目录 canWriteDirectly 抛 EACCES 阻断 sudo 提权 ([1073733](https://github.com/iyowei/clis/commit/10737330092b07014104aaa4b8e7b60fcb3d9ee2))
* **fan:** 修复原生 FIFO 持锁死锁与 TS 0700 提权断链并补齐子命令后置 --lang 吸收 ([301ab51](https://github.com/iyowei/clis/commit/301ab51562edc35c483a5ab1251e733857be1d01))
* **fan:** 修复原生守护 thermal 并发竞争与 TOCTOU 并为非交互模式补齐 sudo -n 守卫 ([00f9636](https://github.com/iyowei/clis/commit/00f96364eae5cb9bad76f194c25325c8284b78ce))
* **fan:** 修复原生守护状态解析堆释放后使用、转速上界与热保护状态机并加固 TS 读盘与 TTY 提权 ([000a8d7](https://github.com/iyowei/clis/commit/000a8d71c64cd42d8f9efc74b61eac0bea97e886))
* **fan:** 修复守护同步提权回归、原生暂停态温控旁路与 Node 直跑入口守卫 ([99a515b](https://github.com/iyowei/clis/commit/99a515b9b5d616a8112dc22741d45ef4e9c0003b))
* **fan:** 修正 sudo 状态落盘折叠路径与非目录祖先错误归一化 ([335a803](https://github.com/iyowei/clis/commit/335a8031195f868a61d1bb28d92a6275357ccb09))
* **fan:** 在 floor 运行期 state.json 损坏或删除时主动释放风扇回自动模式 ([f74f11a](https://github.com/iyowei/clis/commit/f74f11aba76378ede24e81ed3233ffc2d50b1c61))
* **fan:** 守护在线时严格拒止不可信环境变量状态路径并修复编程入口校验 ([45b4c21](https://github.com/iyowei/clis/commit/45b4c21eadb94f1b06818154b34acbd05e2d1fca))
* **fan:** 封堵 auto 与 apply 不可信状态路径绕过并修正 sudo SIGINT 分类 ([cf616e1](https://github.com/iyowei/clis/commit/cf616e1554261592e8bcbd9e5b9e7f3f1bbcadd6))
* **fan:** 防止重复停止信号打断守护收尾并阻断局部调速清空状态 ([b57ad90](https://github.com/iyowei/clis/commit/b57ad908e950ddf70f32f4089981de3275f81b01))
* **fan:** 阻断控制器将 FAN_STATE_PATH 透传至特权守护同步并补齐 daemon_suspended 双语与中断收口 ([1a051e5](https://github.com/iyowei/clis/commit/1a051e53eed5331dae0fc6e59603279a838ebef3))
* 逐段核验原始路径拦截 symlink/.. 逃逸与悬空软链探测写入 ([14ef6f6](https://github.com/iyowei/clis/commit/14ef6f6b779421ba1d7bcdcbb9739740c026181f))

## @iyowei/fan [1.7.1](https://github.com/iyowei/clis/compare/@iyowei/fan@1.7.0...@iyowei/fan@1.7.1) (2026-12-04)


### Bug Fixes

* 为 fan 双包声明仅限 darwin 平台并适配跨端安装冒烟校验 ([91a60b9](https://github.com/iyowei/clis/commit/91a60b9750cfba06c490ccb77097f7dd8551f79a))
* 修复 fan 温控模块高编号风扇 SMC 键值格式化错误 ([50ce841](https://github.com/iyowei/clis/commit/50ce8412e77ce65e54fa96ae37a2eb2d3334ddb8))

# @iyowei/fan [1.7.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.6.0...@iyowei/fan@1.7.0) (2026-12-04)


### Bug Fixes

* 修复 fan 状态写入在 Windows 只读句柄 fsync 报 EPERM 与守护测试跨平台依赖 ([61b0a0c](https://github.com/iyowei/clis/commit/61b0a0cd4fd1ea4bd98fe2a4c20c9bea5e5e3ec6))
* 加固 fan 原生 C11 助手安全边界并重编签名二进制 ([970a703](https://github.com/iyowei/clis/commit/970a703f73396d3b5b4e4165645480c23e103835))


### Features

* fan 与 fan-cli 支持原生双语透传并优化守护迁移 ([61b176b](https://github.com/iyowei/clis/commit/61b176b2367fa583ed4553c85135dabc61a224fa))
* 沉淀原生 C11 格式化与静态分析门禁 ([5746675](https://github.com/iyowei/clis/commit/57466754962420886ee365f4571b4f87911b04e5))

# @iyowei/fan [1.6.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.5.1...@iyowei/fan@1.6.0) (2026-12-03)


### Bug Fixes

* **fan:** 拦截 ensure_dir_secure 中间路径组件的非系统符号链接 ([2f1e606](https://github.com/iyowei/clis/commit/2f1e6068091d73b7e9ce989c0eea85540366970c))
* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 加固 fan 原生守护 IPC 与 SMC 写回滚及祖先目录防符号链接 ([ba6c0e3](https://github.com/iyowei/clis/commit/ba6c0e3209e02cbbfcdb00530bb8f88e84d68d53))


### Features

* 移除 fan 的 Python 依赖并改用纯 C 原生助手 ([bdf8adc](https://github.com/iyowei/clis/commit/bdf8adc0fdbcde2afe0940811f0333dccfa3102d))

## @iyowei/fan [1.5.1](https://github.com/iyowei/clis/compare/@iyowei/fan@1.5.0...@iyowei/fan@1.5.1) (2026-12-03)


### Bug Fixes

* 加固 fan 提权持久化、守护进程容错与 Xcode CLT 检测 ([531ad0d](https://github.com/iyowei/clis/commit/531ad0d87760a63f594ad1f2e03e2fb01ed99a0a))

# @iyowei/fan [1.5.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.4.0...@iyowei/fan@1.5.0) (2026-12-02)


### Bug Fixes

* 修复 fan 本地 IPC 服务端早关时客户端丢失错误回执的竞态 ([cfc33bf](https://github.com/iyowei/clis/commit/cfc33bf06a283c3af9ec5524e81fea45c0c4d479))


### Features

* 为 fan 守护卸载增加状态目录彻底清理选项 ([9a909c0](https://github.com/iyowei/clis/commit/9a909c0fce68871f1f8f9bcfeb8af89a75b877a2))

# @iyowei/fan [1.4.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.3.1...@iyowei/fan@1.4.0) (2026-12-02)


### Bug Fixes

* 修复 @iyowei/fan 守护 IPC 裸命令名路径误检并加固夹具 ([ef878c0](https://github.com/iyowei/clis/commit/ef878c0af659bba72e2ce17531950973f9c0df59))
* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))


### Features

* 为 @iyowei/fan 新增受控本地守护 Unix Socket IPC 能力 ([859ac07](https://github.com/iyowei/clis/commit/859ac071c7ce9bd97011bb2715fba86cc7948168))

## @iyowei/fan [1.3.1](https://github.com/iyowei/clis/compare/@iyowei/fan@1.3.0...@iyowei/fan@1.3.1) (2026-11-29)


### Bug Fixes

* 同步 @iyowei/fan 发布白名单并补充真实 pack 对齐校验 ([afc81d8](https://github.com/iyowei/clis/commit/afc81d83e146acba2d7a7b4c39a323a42d0ebbcb))

# @iyowei/fan [1.3.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.2.0...@iyowei/fan@1.3.0) (2026-11-29)


### Features

* 为 FanError 增加结构化 details 字段以支持精细错误分类 ([3fad4fa](https://github.com/iyowei/clis/commit/3fad4faef1fd46a7f13030b0417b7ae886593a15))
* 在 fan 核心采集并返回芯片热点温度 ([ce8dfcc](https://github.com/iyowei/clis/commit/ce8dfcc596cd100012aaf2874ce25d317d6477d9))
* 在 fan 转速解析支持 rpm 后缀与小数取整并拦截相对写法 ([45f45b0](https://github.com/iyowei/clis/commit/45f45b0ee6dd89511c1a7d2128719e10b581481e))

# @iyowei/fan [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.1.0...@iyowei/fan@1.2.0) (2026-11-27)


### Bug Fixes

* 修复 AppleSMC 模式切换异步回读延迟与关风扇重试 ([bc79015](https://github.com/iyowei/clis/commit/bc79015eb5eb25ccaca6e0b7e707c4dc09041961))
* 修复守护进程对非 HID 唤醒升格与空闲息屏的误判 ([8e59dea](https://github.com/iyowei/clis/commit/8e59dea1d95ac738625f72e8f9b82c181913925f))
* 加固 CLI 实时转速收敛、外部切回告警与中断退出 ([8306439](https://github.com/iyowei/clis/commit/8306439f3322f6b992fd49928a92c77664f96141))
* 加固守护卸载归还自动温控、提权属主与状态键校验 ([7be53c2](https://github.com/iyowei/clis/commit/7be53c2f4ba3f51c2ca33a932f61f9fefd30a0f1))
* 加固控制器临时覆盖避让守护、安装后漂移补写与极值边界 ([a38e149](https://github.com/iyowei/clis/commit/a38e149501586e5f8be2b6ea545a0f8e8ca67ce5))


### Features

* 新增默认保底下限温控策略与守护核心温度自适应闭环 ([5cf4d15](https://github.com/iyowei/clis/commit/5cf4d15fd7326a7880955b63bc52502ef3c81ee4))

# @iyowei/fan [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/fan@1.0.2...@iyowei/fan@1.1.0) (2026-11-26)


### Bug Fixes

* 为 AppleSMC 传输补充写超时与 pgrep 进程探测超时 ([a27ad91](https://github.com/iyowei/clis/commit/a27ad91a176bb620de99a08886ba9be32790da40))
* 为 fan 守护补充缺少 IOPMrootDomain 服务时的告警日志 ([338baa9](https://github.com/iyowei/clis/commit/338baa9a0ed80b78ab28ee52ec0c283eb8a3b726))
* 为 fan 构建脚本补充子进程超时、非交互 stdio 与错误校验 ([c75c0b9](https://github.com/iyowei/clis/commit/c75c0b9a434a465168a8b198f0acd2237728b323))
* 修复 fan 守护在睡眠或合盖期间继续恢复手动转速的问题 ([5827734](https://github.com/iyowei/clis/commit/5827734671f9e0ee953a4ef0e890f69976cea4fe))
* 修复 fan 守护恢复百分比转速时的越界夹逼与四舍五入 ([6c68daf](https://github.com/iyowei/clis/commit/6c68dafe0239a826f4ddb5d8bf2ad0f0f007595c))
* 修正 AppleSMC 传输在非 POSIX 环境下的默认 geteuid 回退 ([5dd9d64](https://github.com/iyowei/clis/commit/5dd9d64c2241aa9d6e810e831669aba13cc903b9))
* 修正 fan 守护卸载在 macOS 缺失 Python 时未校验的问题 ([53f084e](https://github.com/iyowei/clis/commit/53f084e5819a4dceec4c9cf995f090abf32e1a4a))
* 修正 fan 构建脚本 .d.ts 内部模块引用泄露检查正则 ([3ec0902](https://github.com/iyowei/clis/commit/3ec0902e2a9b9980a6cdfd036b61d983bd63d1f0))
* 完善 fan 守护管理的依赖注入、sudo 检查与超时守卫 ([9c1a36d](https://github.com/iyowei/clis/commit/9c1a36da0bc3f4da2f83c319c71f13ec0e5e8bc6))
* 完善 fan 状态存储的递归可写探测、依赖注入与超时守卫 ([b5b26b3](https://github.com/iyowei/clis/commit/b5b26b3320f968864050f1fab1b7719f98cef615))
* 收紧 state.json 持久化条目的百分比与转速取值校验 ([9ceb73e](https://github.com/iyowei/clis/commit/9ceb73eb47347a12c960bd65d8577660c6eb9ca6))
* 避免 fan 发布校验在 dist 目录存在时吞掉读盘异常 ([b14f9b2](https://github.com/iyowei/clis/commit/b14f9b22bbe722fa51ac89b2c397fa6e14764a13))


### Features

* 为 fan 守护状态查询暴露损坏 state.json 的 stateError 诊断 ([64dea21](https://github.com/iyowei/clis/commit/64dea21445642e54d7318f6ee385e6f7635f1d06))
* 为 fan 控制器增加 platform 宿主机平台注入支持 ([7d97431](https://github.com/iyowei/clis/commit/7d974311f341081a821d5eae277e0ac88c3a1aa9))
* 为 fan 控制器增加损坏状态守卫、写入回滚与守护提示 ([3927d0a](https://github.com/iyowei/clis/commit/3927d0a3b683bd52e0abbd4be237a7bf586dee42))

## @iyowei/fan [1.0.2](https://github.com/iyowei/clis/compare/@iyowei/fan@1.0.1...@iyowei/fan@1.0.2) (2026-11-26)


### Bug Fixes

* **fan:** 兼容跨代 Mac 的 F0Md、Ftst 温控延迟解锁与 Intel FS! 位掩码协议 ([2d15314](https://github.com/iyowei/clis/commit/2d15314b1f982161661f0e12cf574ebfad23314a))

## @iyowei/fan [1.0.1](https://github.com/iyowei/clis/compare/@iyowei/fan@1.0.0...@iyowei/fan@1.0.1) (2026-11-25)


### Bug Fixes

* **fan:** 合盖睡眠与暗唤醒自动释放手动转速并支持按需同步守护服务 ([e2dce90](https://github.com/iyowei/clis/commit/e2dce9000c67d73cc9541a8102bd193752e740ce))

# @iyowei/fan 1.0.0 (2026-11-25)


### Bug Fixes

* **fan,fan-cli:** 隔离只读 SMC 探测 stdin、补充超时降级并加固 macOS CI 探测 ([ed71d3b](https://github.com/iyowei/clis/commit/ed71d3bcc086877d6587b3eeb940ec20343d2162))


### Features

* 新增 fan macOS 风扇转速控制双包 ([0a74234](https://github.com/iyowei/clis/commit/0a742341aa1ff0089f9c6fd8903c0f077b97b2f3))

# Changelog

All notable changes to `@iyowei/fan` will be documented in this file.
