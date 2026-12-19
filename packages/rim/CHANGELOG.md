# @iyowei/rim [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/rim@1.1.2...@iyowei/rim@1.2.0) (2026-12-19)


### Features

* 沉淀运行态资源与流量预算体检到 taut / rig / rim ([494ec9f](https://github.com/iyowei/clis/commit/494ec9fa63a64410d28c66914b74596903f96088))

## @iyowei/rim [1.1.2](https://github.com/iyowei/clis/compare/@iyowei/rim@1.1.1...@iyowei/rim@1.1.2) (2026-12-19)


### Bug Fixes

* 补齐 rim 发布白名单并增加真实 npm pack 对齐测试 ([d6d2cdd](https://github.com/iyowei/clis/commit/d6d2cdd86ed2ae1477bbb453e5a196d35d4f3672))

## @iyowei/rim [1.1.1](https://github.com/iyowei/clis/compare/@iyowei/rim@1.1.0...@iyowei/rim@1.1.1) (2026-12-19)


### Bug Fixes

* 加固 rim HTML 扫描、CDP 限流与文件写入安全（ReDoS/软链） ([c147cd1](https://github.com/iyowei/clis/commit/c147cd16ff03709cba03a847eba831ba1bb947e1))

# @iyowei/rim [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/rim@1.0.0...@iyowei/rim@1.1.0) (2026-12-08)


### Bug Fixes

* **rim:** harden --rule filtering, noise-retries validation and repro/gitCommit accuracy ([9b10a58](https://github.com/iyowei/clis/commit/9b10a58208f95c207376df6757775ce9dfac3df0))
* **rim:** 修复 init --site-profile 预算覆盖、CSP script-src-attr/宽泛 style-src-elem 盲区与真实 Chrome API 推断误提取 ([51681b7](https://github.com/iyowei/clis/commit/51681b7d62790278c5c2bb92670247e5147cf50c))


### Features

* **rim:** add --rule targeted replay, borderline noise retries, owner/repro feedback and protocol roadmap ([ea0758b](https://github.com/iyowei/clis/commit/ea0758b21939ebe26870b1d4e0f730fc77fe4c65))
* **rim:** 增强 CSP style 细粒度审计、分端 perf 门槛与 siteProfile、本地探测及 AI 根因诊断 ([2c59ac4](https://github.com/iyowei/clis/commit/2c59ac431667ba24150617bdf8ab10d71e5a9d36))
* **rim:** 支持 Homebrew 纯 JS 离线捆绑安装方式 ([75d8906](https://github.com/iyowei/clis/commit/75d89061e09f8224830b043ee06508c4d006bf8b))
* 为 rim 的 Chrome 启动超时错误附加 stderr 诊断信息 ([ec1c01f](https://github.com/iyowei/clis/commit/ec1c01f325379931123290904169e970f9140773))

# @iyowei/rim 1.0.0 (2026-12-06)


### Bug Fixes

* **rim:** 修复外部 axe 覆盖、quality 启用边界、CHROME_PATH 回退与文档安装节 ([3ac7404](https://github.com/iyowei/clis/commit/3ac74048026e46ca7f510f4cf48a2661ad97dd1b))
* **rim:** 放宽压测在途请求收口超时下限避免短窗口高负载误杀 ([3c565d7](https://github.com/iyowei/clis/commit/3c565d74380a0b8d1ec087c719e67dfad0072185))


### Features

* **rim:** prepare public npm release ([c46825f](https://github.com/iyowei/clis/commit/c46825ff3389712da70bc6d0cc662e8190418268))

# Changelog
