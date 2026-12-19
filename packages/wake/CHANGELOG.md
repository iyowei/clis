## @iyowei/wake [1.1.3](https://github.com/iyowei/clis/compare/@iyowei/wake@1.1.2...@iyowei/wake@1.1.3) (2026-12-19)


### Bug Fixes

* 净化 wake、fan-cli 与 doze 终端输出并限制配置体积（OSC 52/1 MiB） ([67b7ea8](https://github.com/iyowei/clis/commit/67b7ea82b31bafed29186caa0d574a529509c714))

## @iyowei/wake [1.1.2](https://github.com/iyowei/clis/compare/@iyowei/wake@1.1.1...@iyowei/wake@1.1.2) (2026-12-05)


### Bug Fixes

* **cli-i18n,fan,wake:** 阻断同文件自穿越路径绕过并补齐 wake 可执行权限校验 ([0a84c7b](https://github.com/iyowei/clis/commit/0a84c7bb067aa495299ab1657ccf073cc54bc023))
* **cli-i18n,wake,create-clis:** 修复值槽 -- 截断双语 JSON 预扫、兼容 Linux arp 与设备前缀拦截 ([f90374d](https://github.com/iyowei/clis/commit/f90374d1bd16f7a704d46554b00cc5b9e43119ae))
* **cli:** 收紧子命令值旗标作用域并统一复用外部错误消毒原语 ([096307b](https://github.com/iyowei/clis/commit/096307b1b729d252a0583badbaa0a263baf88e05))
* **codd:** 修复折叠叶路径覆写、只读备份清理、诊断取消与跨端路径守卫 ([c9ba0c3](https://github.com/iyowei/clis/commit/c9ba0c3291bd4915150827bd21c534d54a50af71))
* **fan,wake:** 统一折叠状态与配置路径阻断 nonexistent/.. 绕过并收紧可执行校验 ([dfc55b5](https://github.com/iyowei/clis/commit/dfc55b501fcbd5e6da56585906b94e253fabaa26))
* **sweep,wake,codd,create-clis,cli-i18n:** 保留默认配置未折叠路径、统一平台路径原语并补齐脚手架盘符与权限守卫 ([cca8be9](https://github.com/iyowei/clis/commit/cca8be93ce931e781d613e26aa8b43cdcba08f1f))
* **sweep,wake:** 收紧 Win32 绝对路径正则拒绝设备命名空间前缀 ([64de059](https://github.com/iyowei/clis/commit/64de0598b656eaa8df94296e64c43dd2394a702d))
* **sweep:** 统一跨端家目录隔离、修复 Linux 空家目录回收站回归并拦截向导波浪线退化 ([098605f](https://github.com/iyowei/clis/commit/098605fa97c6b1154c22124f4aaa837a2746d23e))
* **wake,create-clis:** 隔离中继保留子命令目标名并拦截普通文件祖先穿越 ([fae30fd](https://github.com/iyowei/clis/commit/fae30fd4932252091ad3f4595af05a07d3e35ad0))
* **wake,sweep:** 补齐发布白名单并修复相对路径与未折叠写盘绕过 ([5500190](https://github.com/iyowei/clis/commit/5500190dfd3e4cc791f41e6ca2b1c0430c752029))
* 加固跨端原始路径防软链越界写、家目录防崩溃、codd 原子状态锁与 Windows 路径拦截 ([403a808](https://github.com/iyowei/clis/commit/403a8086dbc8a542dc375ae39731c15e8ffe819f))
* 消除 Windows CWD 裸名调用残留并加固批处理入口与仓库 URL 校验 ([c56436d](https://github.com/iyowei/clis/commit/c56436de927928bc23a75c459e62f397e84c64fb))
* 逐段核验原始路径拦截 symlink/.. 逃逸与悬空软链探测写入 ([14ef6f6](https://github.com/iyowei/clis/commit/14ef6f6b779421ba1d7bcdcbb9739740c026181f))
* 阻断显式无效 HOME 在 Node 穿透宿主机家目录并补齐 sweep FIFO/软链与安全家目录迁口 ([78e839d](https://github.com/iyowei/clis/commit/78e839d54466a156a567a408d6fc152b23cef152))

## @iyowei/wake [1.1.1](https://github.com/iyowei/clis/compare/@iyowei/wake@1.1.0...@iyowei/wake@1.1.1) (2026-12-04)


### Bug Fixes

* 收紧 wake 配置 remoteWakeBin 校验以对齐中继协议 ([06daa03](https://github.com/iyowei/clis/commit/06daa0323f425836fe79a0bb414c9c7b05530c2b))

# @iyowei/wake [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/wake@1.0.1...@iyowei/wake@1.1.0) (2026-12-04)


### Bug Fixes

* 移除 wake 发行包白名单中多余的 CHANGELOG 声明 ([9f0a82c](https://github.com/iyowei/clis/commit/9f0a82cd73b291402b3cd8e57cf0aecf012a0276))


### Features

* wake 与 wake-cli 支持原生双语透传并加固网络唤醒 ([3b9788a](https://github.com/iyowei/clis/commit/3b9788ac5f5772f9c26b19736f0c48aa8553c133))

## @iyowei/wake [1.0.1](https://github.com/iyowei/clis/compare/@iyowei/wake@1.0.0...@iyowei/wake@1.0.1) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 加固 wake 二进制解析、卸载部分清理报错与安装脚本摘要校验 ([cceee99](https://github.com/iyowei/clis/commit/cceee99d2a469dab3c4b2e53dfad383dc912f22e))

# @iyowei/wake 1.0.0 (2026-12-03)


### Bug Fixes

* 为 wakeTarget 与 TCP 探测接入 AbortSignal 可取消等待支持 ([ff35d62](https://github.com/iyowei/clis/commit/ff35d62dfba9d289150cbc6c9bf48d7d5ac758a8))
* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))


### Features

* 加固 wake 网络与 SSH 中继安全并解除首发隔离 ([6cc08c1](https://github.com/iyowei/clis/commit/6cc08c139fb543f3c18cadeaf270c74a1a80b904))
* 新增 wake 跨网段 Wake-on-LAN 远程唤醒 CLI 与 API 包 ([a1d6611](https://github.com/iyowei/clis/commit/a1d66115afa50701db3a1329e19e3a924b67eee2))

# Changelog

All notable changes to `@iyowei/wake` will be documented in this file.
