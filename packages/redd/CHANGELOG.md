## @iyowei/redd [1.1.1](https://github.com/iyowei/clis/compare/@iyowei/redd@1.1.0...@iyowei/redd@1.1.1) (2026-12-19)


### Bug Fixes

* 加固 codd、redd 与 taut 终端输出及探针子进程（OSC 52/RESP） ([436b937](https://github.com/iyowei/clis/commit/436b937c84d834c63eb7b4b78b728c3022fdec5f))

# @iyowei/redd [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/redd@1.0.0...@iyowei/redd@1.1.0) (2026-12-18)


### Bug Fixes

* **redd:** 加固 ACL 订阅选择器渲染期纵深校验、补齐 Schema __sentinel__ 拦截与文档同步 ([38175b4](https://github.com/iyowei/clis/commit/38175b42d58106c1620067c29d1ae798a4988bb9))


### Features

* **redd:** 支持业务 ACL 声明式跨应用只读 Pub/Sub 订阅频道 (subscribeChannels) ([ac5e842](https://github.com/iyowei/clis/commit/ac5e8426ac62c8eae8aaa8a41a936ae393c01c32))
* 新增 '--bootstrap' 参数并防误删保留未清理首次凭据 ([080be3a](https://github.com/iyowei/clis/commit/080be3a6c49ff4c54d065e319cceb65a3f55c19a))
* 新增 redd top 实时监控面板与指标采样器 ([b20e3a1](https://github.com/iyowei/clis/commit/b20e3a177e68d0ad9ed5b4508566ce8ad85fd83d))

# @iyowei/redd 1.0.0 (2026-12-08)


### Bug Fixes

* 为 codd 与 redd 构建脚本补充 db-state 冷启动兜底构建 ([66a4061](https://github.com/iyowei/clis/commit/66a4061180eb52598b05a6821f1cc39efbf48263))


### Features

* **redd:** 补全 Podman .env.secrets.tmpl 凭据模板 ([08a220c](https://github.com/iyowei/clis/commit/08a220c420749bee054e175693aa72f5eeab09a0))
* **redd:** 解除待首发隔离并补齐双包公开发布文档 ([cb0dd83](https://github.com/iyowei/clis/commit/cb0dd836502eefa05601a4fed0cf9106f909cd16))
* 新增 redd Redis 8 部署装配器与 CLI ([de7b1f9](https://github.com/iyowei/clis/commit/de7b1f9e837360d96fb22b5050a709c6310d6c58))

# Changelog
