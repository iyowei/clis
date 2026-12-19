## @iyowei/codd [1.8.2](https://github.com/iyowei/clis/compare/@iyowei/codd@1.8.1...@iyowei/codd@1.8.2) (2026-12-19)


### Bug Fixes

* 加固 codd spawnChecked 子进程退出收尾防偶发挂死 ([a4c77a2](https://github.com/iyowei/clis/commit/a4c77a2966c9acd2dff2f208374a8d009afc98e7))

## @iyowei/codd [1.8.1](https://github.com/iyowei/clis/compare/@iyowei/codd@1.8.0...@iyowei/codd@1.8.1) (2026-12-19)


### Bug Fixes

* 加固 codd、redd 与 taut 终端输出及探针子进程（OSC 52/RESP） ([436b937](https://github.com/iyowei/clis/commit/436b937c84d834c63eb7b4b78b728c3022fdec5f))

# @iyowei/codd [1.8.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.7.1...@iyowei/codd@1.8.0) (2026-12-18)


### Features

* 新增 '--bootstrap' 参数并防误删保留未清理首次凭据 ([080be3a](https://github.com/iyowei/clis/commit/080be3a6c49ff4c54d065e319cceb65a3f55c19a))
* 新增 codd top 实时监控面板与单应用连接池预算 ([c6bd7e8](https://github.com/iyowei/clis/commit/c6bd7e88f2db77ffd33f3d66e13b0510a3cc4926))

## @iyowei/codd [1.7.1](https://github.com/iyowei/clis/compare/@iyowei/codd@1.7.0...@iyowei/codd@1.7.1) (2026-12-08)


### Bug Fixes

* 为 codd 与 redd 构建脚本补充 db-state 冷启动兜底构建 ([66a4061](https://github.com/iyowei/clis/commit/66a4061180eb52598b05a6821f1cc39efbf48263))

# @iyowei/codd [1.7.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.6.1...@iyowei/codd@1.7.0) (2026-12-08)


### Bug Fixes

* 统一 codd 子进程终止逻辑并在 SIGKILL 后等待退出 ([b1771ec](https://github.com/iyowei/clis/commit/b1771ec6a95e0066b4e8e2557db14a1b76d42ba2))


### Features

* **codd:** 补全 Podman .env.secrets.tmpl 凭据模板 ([140549b](https://github.com/iyowei/clis/commit/140549bc477e9c11e6a9a56aa23804c182212dff))
* 升级 codd 无敏伴生锁架构并新增 migrate 数据库迁移 ([6a39e54](https://github.com/iyowei/clis/commit/6a39e545c494236efcb651ab3f478c55b93c4460))

## @iyowei/codd [1.6.1](https://github.com/iyowei/clis/compare/@iyowei/codd@1.6.0...@iyowei/codd@1.6.1) (2026-12-05)


### Bug Fixes

* **cli-i18n:** 修正 POSIX 路径风味误判并补齐 Win32 三斜杠跨盘锚定 ([5453474](https://github.com/iyowei/clis/commit/545347407f354fb00d5b2c579631f024c4bf55e7))
* **codd,cli-i18n,cli-shells:** 补齐 Podman 信号凭据清理与全仓状态机参数/ANSI/spinner 契约 ([761dbd1](https://github.com/iyowei/clis/commit/761dbd107f0ec846112c54c6e9bcc2985fa9e362))
* **codd,cli-shells:** 补齐演练沙箱信号退出判断与全仓子命令值槽边界 ([7af47b5](https://github.com/iyowei/clis/commit/7af47b507c4acb3afe42e49cd5b2e10d8f0527a4))
* **codd,fan,create-clis:** 消除 POSIX 盘符与反斜杠软链绕过并补齐脚手架祖先软链守卫 ([9644556](https://github.com/iyowei/clis/commit/9644556364e9da81c537b5428de7bcf73d3821e4))
* **codd:** 串行化僵尸写锁回收防竞态、拦截 FIFO 挂死并补齐软链拒写双语透传 ([b8c7ce9](https://github.com/iyowei/clis/commit/b8c7ce985aa75bba3364a09f398bceefef7c5b2a))
* **codd:** 使用单引号转义 K8s 部署与凭据查看建议命令防 Shell 注入 ([7718539](https://github.com/iyowei/clis/commit/7718539641fdb98d336e3e8fb8bce252f20b753d))
* **codd:** 保留 Win32 裸盘符相对形态与 UNC 锚定并补齐清单未折叠路径守卫 ([2810125](https://github.com/iyowei/clis/commit/2810125c414cf2c061d152c27f2a714dc7b9db8f))
* **codd:** 保留原始 workDir 软链预检、补齐 Helm 英文模板与非 systemd 容错 ([55c01c6](https://github.com/iyowei/clis/commit/55c01c63a0565e5484e7001748ff728bc333fe8f))
* **codd:** 修复发布目录切换失败回滚遗漏并加固向导清单安全落盘 ([8bca771](https://github.com/iyowei/clis/commit/8bca7718918a2357f0399ccd61486de696fe36d5))
* **codd:** 修复折叠叶路径覆写、只读备份清理、诊断取消与跨端路径守卫 ([c9ba0c3](https://github.com/iyowei/clis/commit/c9ba0c3291bd4915150827bd21c534d54a50af71))
* **codd:** 在信号收尾期冻结新启子进程与临时凭据写入 ([ee86cbf](https://github.com/iyowei/clis/commit/ee86cbfbf3a437dfbfab7fc7b99c2072dfae94ec))
* **codd:** 消除 Podman 模板信号清理栈的 finally/main 抢跑竞态 ([e3eede1](https://github.com/iyowei/clis/commit/e3eede13993dee77893cf076344135c894ebf59f))
* **codd:** 统一 Podman 模板 LIFO 信号清理栈并补齐原始终端流预关闭与错误守卫 ([dc89411](https://github.com/iyowei/clis/commit/dc89411f303ca41eda2b45b1130a798e6b28f09b))
* **codd:** 补齐行读取器 SIGINT 收敛与跨端路径边界护栏 ([becd086](https://github.com/iyowei/clis/commit/becd086b2af007ef81d5b94c340b74ee1951ab8a))
* **codd:** 锚定 Win32 正斜杠 UNC 软链守卫、修复演练进程泄漏并透传 K8s TZ ([9abcedc](https://github.com/iyowei/clis/commit/9abcedc6672b0065660b1beb1092657cf674ca7f))
* **codd:** 锚定 Win32 跨盘根相对路径软链校验并补齐向导外部 SIGINT 终端恢复 ([ab2d745](https://github.com/iyowei/clis/commit/ab2d745c0556d99e4a7e5939b2fa39de09613b2b))
* **codd:** 锚定空或相对 workDir 软链守卫并拦截尾点与未折叠文件软链 ([1ee692f](https://github.com/iyowei/clis/commit/1ee692f38df62a23bf19996907e1a4f7953f7be5))
* **scripts:** 转义新工具与安装器描述元字符、收紧 URL 列宽豁免并同步关联文档 ([d4f1dc4](https://github.com/iyowei/clis/commit/d4f1dc4cb55bce771550e52ea5eb5169f99f9eb3))
* **sweep,wake,codd,create-clis,cli-i18n:** 保留默认配置未折叠路径、统一平台路径原语并补齐脚手架盘符与权限守卫 ([cca8be9](https://github.com/iyowei/clis/commit/cca8be93ce931e781d613e26aa8b43cdcba08f1f))
* 修复发版锁文件同步、new:tool 脚手架合规与 codd 显式 keyFile 并同步文档 ([2262e30](https://github.com/iyowei/clis/commit/2262e30428b8b1b9b20df9c60fc69cd7d49d9364))
* 加固跨端原始路径防软链越界写、家目录防崩溃、codd 原子状态锁与 Windows 路径拦截 ([403a808](https://github.com/iyowei/clis/commit/403a8086dbc8a542dc375ae39731c15e8ffe819f))
* 逐段核验原始路径拦截 symlink/.. 逃逸与悬空软链探测写入 ([14ef6f6](https://github.com/iyowei/clis/commit/14ef6f6b779421ba1d7bcdcbb9739740c026181f))

# @iyowei/codd [1.6.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.5.0...@iyowei/codd@1.6.0) (2026-12-04)


### Bug Fixes

* 修正 codd 公式展示与看板中 nofile 上限说明 ([bef5493](https://github.com/iyowei/clis/commit/bef5493a53100586e933e5b3c89dea736939a788))
* 加固 codd 上传与启动指引的 Shell 路径转义 ([a064cf4](https://github.com/iyowei/clis/commit/a064cf47a2e4f302743609921073e6eda3cfc637))


### Features

* 支持 codd 模板运维脚本原生双语与镜像摘要钉死 ([194f980](https://github.com/iyowei/clis/commit/194f98066da046db82bfd232a80ed9240599d6e6))

# @iyowei/codd [1.5.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.4.3...@iyowei/codd@1.5.0) (2026-12-04)


### Bug Fixes

* 加固 codd 状态目录与凭据文件符号链接防护 ([5702d36](https://github.com/iyowei/clis/commit/5702d369e1d06417b386a05fd3909c7ce3660585))


### Features

* codd 与 codd-cli 支持原生双语透传并移除正则回译 ([e0c51a1](https://github.com/iyowei/clis/commit/e0c51a1f6b03c2d54b3806261fd197715ff7cf21))

## @iyowei/codd [1.4.3](https://github.com/iyowei/clis/compare/@iyowei/codd@1.4.2...@iyowei/codd@1.4.3) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 加固 codd K8s existingSecret 占位与 Podman 临时凭据目录 ([d5fe8dd](https://github.com/iyowei/clis/commit/d5fe8ddc317e013afd61c33ccc3dc6aa0afb91bd))

## @iyowei/codd [1.4.2](https://github.com/iyowei/clis/compare/@iyowei/codd@1.4.1...@iyowei/codd@1.4.2) (2026-12-03)


### Bug Fixes

* 修复 codd 生成原子提交、陈旧锁自愈与 Helm 初始化哨兵 ([990f7ba](https://github.com/iyowei/clis/commit/990f7ba4149f16c9e3513b62c30d067d52ed5f50))

## @iyowei/codd [1.4.1](https://github.com/iyowei/clis/compare/@iyowei/codd@1.4.0...@iyowei/codd@1.4.1) (2026-12-02)


### Bug Fixes

* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))

# @iyowei/codd [1.4.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.3.0...@iyowei/codd@1.4.0) (2026-11-25)


### Bug Fixes

* codd 构建补齐声明产物并新增双运行时冒烟 ([e538d1d](https://github.com/iyowei/clis/commit/e538d1da878282d53a460736afc4d00dcc6292e5))
* codd 路径校验改系统目录黑名单并对齐 schema ([62bb1cf](https://github.com/iyowei/clis/commit/62bb1cfee12afcde4b364e7e9c8e27b1d08f17b2))
* 修复 Helm init Job 标签触发反亲和死锁 ([8077cd0](https://github.com/iyowei/clis/commit/8077cd09cb6a5de7162a4a2026bca686979c3674))
* 修正 codd init 模板根解析与缺失清单提示 ([ce2b502](https://github.com/iyowei/clis/commit/ce2b5022f367a165fc16515fe28cd1180146afd5))
* 关闭 system.profile 双写并加固运行日志 ([b846ed3](https://github.com/iyowei/clis/commit/b846ed31979077db17261831ba51f32b251f0cb0))
* 加固 macOS 节点绑定告警与备份自启 ([d1991a7](https://github.com/iyowei/clis/commit/d1991a7dfc0892615387b29ef2fdc54d0e840344))
* 等待副本集成员就绪并校验主节点可写 ([36b2d86](https://github.com/iyowei/clis/commit/36b2d8684bfdc3e00c9740fad176edae30843f80))


### Features

* 按负载特征分化缓存与压缩公式 ([d8914d7](https://github.com/iyowei/clis/commit/d8914d766a7c621e0f92489aa3f2f2ab7ca3aed7))
* 补齐宿主机内核调优与内存预警 ([c2f597f](https://github.com/iyowei/clis/commit/c2f597fad205cfb7993e67dff11341c64858d255))

# @iyowei/codd [1.3.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.2.0...@iyowei/codd@1.3.0) (2026-11-20)


### Features

* **codd,codd-cli:** restore 与 drill 原生支持 weekly/ 周备解析及自动回退 ([eaebb2c](https://github.com/iyowei/clis/commit/eaebb2ce3c316c17780ebb0e2182f06c11e69e30))

# @iyowei/codd [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.1.0...@iyowei/codd@1.2.0) (2026-11-20)


### Features

* **codd,codd-cli:** 新增备份四重磁盘防爆守卫并优化连接串 Compass 兼容性 ([81f3097](https://github.com/iyowei/clis/commit/81f30974fc07ee2c33f8edd0a2f25c1cfb5fe074))

# @iyowei/codd [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/codd@1.0.0...@iyowei/codd@1.1.0) (2026-11-20)


### Features

* **codd,codd-cli:** 兼容 rootless Podman、完善部署指引并新增安全端口推荐 ([d2c9fe8](https://github.com/iyowei/clis/commit/d2c9fe8f56a15e2636c13c399f1a0eee1eab90b6))
