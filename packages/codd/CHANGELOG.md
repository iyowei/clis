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
