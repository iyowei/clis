## @iyowei/rim-cli [1.3.1](https://github.com/iyowei/clis/compare/@iyowei/rim-cli@1.3.0...@iyowei/rim-cli@1.3.1) (2026-12-22)


### Performance Improvements

* **m3f:** single-pass BVH+Rayon 25x speedup, Blueprint solve/PF-20261221 coverage & native-binary installer support ([fcb40bd](https://github.com/iyowei/clis/commit/fcb40bd8bad874e885aab0d768b786c7c19b2870))

# @iyowei/rim-cli [1.3.0](https://github.com/iyowei/clis/compare/@iyowei/rim-cli@1.2.0...@iyowei/rim-cli@1.3.0) (2026-12-19)


### Features

* 新增本地发布预检脚本并补 rim-cli 真实 npm pack 白名单测试 ([9941ee6](https://github.com/iyowei/clis/commit/9941ee6d61f7182e3c0b7c2404be985e8fb0a028))

# @iyowei/rim-cli [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/rim-cli@1.1.2...@iyowei/rim-cli@1.2.0) (2026-12-19)


### Features

* 沉淀运行态资源与流量预算体检到 taut / rig / rim ([494ec9f](https://github.com/iyowei/clis/commit/494ec9fa63a64410d28c66914b74596903f96088))


### Dependencies

* **@iyowei/rim:** upgraded to 1.2.0

## @iyowei/rim-cli [1.1.2](https://github.com/iyowei/clis/compare/@iyowei/rim-cli@1.1.1...@iyowei/rim-cli@1.1.2) (2026-12-19)


### Bug Fixes

* 加固 rim HTML 扫描、CDP 限流与文件写入安全（ReDoS/软链） ([c147cd1](https://github.com/iyowei/clis/commit/c147cd16ff03709cba03a847eba831ba1bb947e1))


### Dependencies

* **@iyowei/rim:** upgraded to 1.1.2

## @iyowei/rim-cli [1.1.1](https://github.com/iyowei/clis/compare/@iyowei/rim-cli@1.1.0...@iyowei/rim-cli@1.1.1) (2026-12-08)


### Bug Fixes

* 收紧全仓 CLI 帮助页列宽与文案以消除折行并补充契约闸门 ([8d24005](https://github.com/iyowei/clis/commit/8d24005481ff884826cd5fafc829780a47d36eba))

# @iyowei/rim-cli [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/rim-cli@1.0.0...@iyowei/rim-cli@1.1.0) (2026-12-08)


### Bug Fixes

* **rim:** 修复 init --site-profile 预算覆盖、CSP script-src-attr/宽泛 style-src-elem 盲区与真实 Chrome API 推断误提取 ([51681b7](https://github.com/iyowei/clis/commit/51681b7d62790278c5c2bb92670247e5147cf50c))


### Features

* **rim:** add --rule targeted replay, borderline noise retries, owner/repro feedback and protocol roadmap ([ea0758b](https://github.com/iyowei/clis/commit/ea0758b21939ebe26870b1d4e0f730fc77fe4c65))
* **rim:** 增强 CSP style 细粒度审计、分端 perf 门槛与 siteProfile、本地探测及 AI 根因诊断 ([2c59ac4](https://github.com/iyowei/clis/commit/2c59ac431667ba24150617bdf8ab10d71e5a9d36))
* **rim:** 支持 Homebrew 纯 JS 离线捆绑安装方式 ([75d8906](https://github.com/iyowei/clis/commit/75d89061e09f8224830b043ee06508c4d006bf8b))


### Dependencies

* **@iyowei/rim:** upgraded to 1.1.0

# @iyowei/rim-cli 1.0.0 (2026-12-06)


### Bug Fixes

* **rim:** 修复外部 axe 覆盖、quality 启用边界、CHROME_PATH 回退与文档安装节 ([3ac7404](https://github.com/iyowei/clis/commit/3ac74048026e46ca7f510f4cf48a2661ad97dd1b))


### Features

* **rim:** prepare public npm release ([c46825f](https://github.com/iyowei/clis/commit/c46825ff3389712da70bc6d0cc662e8190418268))


### Dependencies

* **@iyowei/rim:** upgraded to 1.0.0

# Changelog
