## @iyowei/redd-cli [1.1.2](https://github.com/iyowei/clis/compare/@iyowei/redd-cli@1.1.1...@iyowei/redd-cli@1.1.2) (2026-12-22)


### Performance Improvements

* **m3f:** single-pass BVH+Rayon 25x speedup, Blueprint solve/PF-20261221 coverage & native-binary installer support ([fcb40bd](https://github.com/iyowei/clis/commit/fcb40bd8bad874e885aab0d768b786c7c19b2870))

## @iyowei/redd-cli [1.1.1](https://github.com/iyowei/clis/compare/@iyowei/redd-cli@1.1.0...@iyowei/redd-cli@1.1.1) (2026-12-19)


### Bug Fixes

* 加固 codd、redd 与 taut 终端输出及探针子进程（OSC 52/RESP） ([436b937](https://github.com/iyowei/clis/commit/436b937c84d834c63eb7b4b78b728c3022fdec5f))

# @iyowei/redd-cli [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/redd-cli@1.0.0...@iyowei/redd-cli@1.1.0) (2026-12-18)


### Bug Fixes

* 钳制 codd/redd top 头部宽度至 80 列内并补宽终端测试 ([456c40f](https://github.com/iyowei/clis/commit/456c40f68e9df130970e9da4375e697a7d61f9d2))


### Features

* 支持离线 SSH 配置推导默认备份目录 ([be09599](https://github.com/iyowei/clis/commit/be0959962c39ff4b7e9966877949a0d0b4f4a9cd))
* 新增 '--bootstrap' 参数并防误删保留未清理首次凭据 ([080be3a](https://github.com/iyowei/clis/commit/080be3a6c49ff4c54d065e319cceb65a3f55c19a))
* 新增 redd top 实时监控面板与指标采样器 ([b20e3a1](https://github.com/iyowei/clis/commit/b20e3a177e68d0ad9ed5b4508566ce8ad85fd83d))
* 重构一次性凭据卡片与后续步骤终端视图 ([ac8c1da](https://github.com/iyowei/clis/commit/ac8c1da72583ab89549c2e9229fb6c7c566479b2))


### Dependencies

* **@iyowei/redd:** upgraded to 1.1.0

# @iyowei/redd-cli 1.0.0 (2026-12-08)


### Bug Fixes

* 收紧全仓 CLI 帮助页列宽与文案以消除折行并补充契约闸门 ([8d24005](https://github.com/iyowei/clis/commit/8d24005481ff884826cd5fafc829780a47d36eba))


### Features

* **redd:** 解除待首发隔离并补齐双包公开发布文档 ([cb0dd83](https://github.com/iyowei/clis/commit/cb0dd836502eefa05601a4fed0cf9106f909cd16))
* 新增 redd Redis 8 部署装配器与 CLI ([de7b1f9](https://github.com/iyowei/clis/commit/de7b1f9e837360d96fb22b5050a709c6310d6c58))


### Dependencies

* **@iyowei/redd:** upgraded to 1.0.0

# Changelog
