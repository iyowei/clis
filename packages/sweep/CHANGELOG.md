# @iyowei/sweep [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/sweep@1.0.3...@iyowei/sweep@1.1.0) (2026-12-04)


### Bug Fixes

* 加固 sweep 回收站属主与超时边界及通配符回溯防护 ([d64dfc3](https://github.com/iyowei/clis/commit/d64dfc38ea60f5f6c2a7f42ddc89c4f8cf07370c))
* 放宽 sweep 回收站外部进程超时至 60s 并解除跨挂载点单测宿主机 UID 耦合 ([08610a2](https://github.com/iyowei/clis/commit/08610a2ac5d8f4fbf923a90655405cb7f909c90f))


### Features

* sweep 与 sweep-cli 支持原生双语透传并移除正则回译 ([6895283](https://github.com/iyowei/clis/commit/6895283e2f6050b7bacd09ab4feda3276b09f5a9))

## @iyowei/sweep [1.0.3](https://github.com/iyowei/clis/compare/@iyowei/sweep@1.0.2...@iyowei/sweep@1.0.3) (2026-12-03)


### Bug Fixes

* 修复各发布包与模板定位字段并新增 lint:cli 契约检查 ([04c0a4c](https://github.com/iyowei/clis/commit/04c0a4c13d952672b33e65665b2575bc82212bf6))
* 加固 sweep 跨平台回收站与配置迁移并移除 runtime 死代码 ([b7619a9](https://github.com/iyowei/clis/commit/b7619a9bd0cfa67c3e94c97449d48af5dbcd614b))

## @iyowei/sweep [1.0.2](https://github.com/iyowei/clis/compare/@iyowei/sweep@1.0.1...@iyowei/sweep@1.0.2) (2026-12-03)


### Bug Fixes

* 让 sweep 在 POSIX 下遵循 XDG_CONFIG_HOME 默认配置路径 ([64fd4e5](https://github.com/iyowei/clis/commit/64fd4e53a59321f6f08250464fb75b24b763fa31))

## @iyowei/sweep [1.0.1](https://github.com/iyowei/clis/compare/@iyowei/sweep@1.0.0...@iyowei/sweep@1.0.1) (2026-12-02)


### Bug Fixes

* 将各包 README 切换链接改为完整 GitHub URL 并补充校验 ([9f84906](https://github.com/iyowei/clis/commit/9f849061ba7576b97b2d23ed8584f4ac338d3abd))

# @iyowei/sweep 1.0.0 (2026-12-01)


### Bug Fixes

* **sweep,sweep-cli:** 修复 Windows 迁移单测 env 透传与 macOS du UTF-8 locale ([69fcec7](https://github.com/iyowei/clis/commit/69fcec7e8300a1d31e7794770ed50afee8eee1fa))
* 修正 Windows 临时目录安装树误判与跨平台路径归一 ([d4831ce](https://github.com/iyowei/clis/commit/d4831ce1a6f6ca0ab6e476d1858f4b68b6e88f9c))
* 前移 presets/rules 校验至构造期并统一回收站结果桶语义 ([7bc67aa](https://github.com/iyowei/clis/commit/7bc67aadd99f99b6b26d9157d3c41f8e32fc945a))
* 基准脚本 JSON 模式静默进度并修正参数取值误判 ([3736d6b](https://github.com/iyowei/clis/commit/3736d6b453b004f7b18dfe54042003eb99a5b2b5))
* 收紧 .gradle 特批边界并阻断自定义规则借道 ([f64068d](https://github.com/iyowei/clis/commit/f64068d98f3f4b3ad1759ea26fd21d6ada419623))
* 统一全仓 CLI 帮助页右栏单轴线左对齐并补齐对齐测试 ([7f90ddf](https://github.com/iyowei/clis/commit/7f90ddfe8ec883bc9ed11a289b743082b41a0a48))
* 统一回收站并发消失复核并隔离 errno 类型 ([7de0855](https://github.com/iyowei/clis/commit/7de085543fc5dac307f8459c835b2c4be0b74fec))


### Features

* **sweep:** prepare public npm release ([d58e63d](https://github.com/iyowei/clis/commit/d58e63d81ffb311cf20b2dc75782c1a4c6a4db0f))
* 为 sweep-cli 帮助信息补充文档与源码地址 ([538f60f](https://github.com/iyowei/clis/commit/538f60fd58a411934ce23ed209be4041a010094c))
* 变异清单与探针注册表外置为包级协议资产 ([64ebcb7](https://github.com/iyowei/clis/commit/64ebcb72617b26b867b67ea33572e2fcb7534074))
* 扩展 corpus 断言原语并新增 9 条语料 ([e7a82f8](https://github.com/iyowei/clis/commit/e7a82f837ac6691d16c3d3c0283a9f0fd6fc7591))
* 新增 cli-i18n 共享库并为全仓 CLI 接入中英双语与系统语言自适应 ([c6432d2](https://github.com/iyowei/clis/commit/c6432d2ce0d4f64b5fc8462ff6aa7c574d5fb64b))
* 新增四个 fuzz 目标覆盖规则与安全闸导出 ([2876e2b](https://github.com/iyowei/clis/commit/2876e2b0d2edfe7405ae499bf1d34070773eb92a))

# Changelog (`@iyowei/sweep`)

> **包名演进说明**: `@iyowei/sweep` 承继自 `@iyowei/sweep-node-modules` 并演进为通用多技术栈工作区清理器 (配置 v2 / 6 大预设 / 自定义 `rules` / 三端零依赖 `trash`, `1.0.0` 起公开分发; 决策见 [ADR 0021](docs/adrs/0021-sweep-general-cleaner-evolution.md))。以下保留原包历史发布记录供追溯。

# @iyowei/sweep-node-modules [1.2.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules@1.1.1...@iyowei/sweep-node-modules@1.2.0) (2026-11-20)


### Features

* 基准工具链增加 JSON 输出与用例筛选 ([60ba4b6](https://github.com/iyowei/clis/commit/60ba4b6c8112a61f4cb4174f47b8512e3e6928df))


### Performance Improvements

* du 快路径中大批量改为有界并发分片 ([6da80dd](https://github.com/iyowei/clis/commit/6da80dd9a63dd8b3b2ad3e77483f97d93ed0c0d2))
* 安全闸与删除复核链只读元数据并发化 ([202df36](https://github.com/iyowei/clis/commit/202df3654cc74f7017dd6c47f5421c1c45ad9e85))
* 扫描升级多根共享原生回调池 ([f2c6b14](https://github.com/iyowei/clis/commit/f2c6b14b8c53c1cea796527a9e1cc3f5e6204141))
* 纯 JS 体积统计升级跨目标共享回调池 ([95bc459](https://github.com/iyowei/clis/commit/95bc459809db501c64cebfddf470811fea832ae4))

## @iyowei/sweep-node-modules [1.1.1](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules@1.1.0...@iyowei/sweep-node-modules@1.1.1) (2026-11-20)


### Bug Fixes

* 统一 sweep-nm 帮助页配色为主视图同源标准 SGR 单色系 ([237f670](https://github.com/iyowei/clis/commit/237f670d59a0ad0e5a03a2e148482d1738a11c50))

# @iyowei/sweep-node-modules [1.1.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules@1.0.0...@iyowei/sweep-node-modules@1.1.0) (2026-11-20)


### Features

* 重构全仓 CLI 帮助页为 Apple HIG 分层排版并补齐 codd -V 短旗标 ([7776a59](https://github.com/iyowei/clis/commit/7776a5962ff4ff0690b2d5afe7a1024b19846067))

# @iyowei/sweep-node-modules [1.0.0](https://github.com/iyowei/clis/compare/@iyowei/sweep-node-modules@0.5.1...@iyowei/sweep-node-modules@1.0.0) (2026-11-20)


* feat!: 让 SweepError 的 details 按 code 收窄并透传底层 cause ([d6092d4](https://github.com/iyowei/clis/commit/d6092d47c831d45078057c5b508ef70f96ea886d))


### Bug Fixes

* 体积统计分批调用 du 并先去重再测 ([9aeba3f](https://github.com/iyowei/clis/commit/9aeba3f0412256eb9bda3e34619ba96342f47208))
* 修正 win32 UNC 绝对路径正则兼容正斜杠 ([461558a](https://github.com/iyowei/clis/commit/461558a59081a932e6d1f7a878ea080a06e8e205))
* 修正 Windows 路径校验、软链拦截与入口判定 ([106036c](https://github.com/iyowei/clis/commit/106036cb5822d3d0d88a0edcfbd0dc14c1480787))
* 删除批次补 errno 并在回调抛错后立即停泵 ([f28c841](https://github.com/iyowei/clis/commit/f28c841158f0c0277431ded120af4e6d0ea1c96f))
* 加固 guard 与 classify 的路径判定并冻结路径风格常量 ([0d9846a](https://github.com/iyowei/clis/commit/0d9846a79851737b81d0ff62b462fc21dfb1e4ef))
* 加固 Windows 下 npm pack 的批处理调用与 PATH 解析 ([e775d51](https://github.com/iyowei/clis/commit/e775d51cbd8c32c1b73a29b067b31e77000817f5))
* 加固删除前安全复核链并让中止事件只发射一次 ([0884ed1](https://github.com/iyowei/clis/commit/0884ed171f5cd55e231526336a4624da06110533))
* 扫描器入口补齐取消预检并在目录不可读告警中透出 errno ([adb2ce5](https://github.com/iyowei/clis/commit/adb2ce562dffbe9d33ced83b3146154ebca084aa))
* 扫描并发池遇异常或取消立即停泵 ([16adad6](https://github.com/iyowei/clis/commit/16adad6351b60290e7be37c6816da9a97da7958d))
* 收窄发布类型面并加固构建与发布自证链 ([9654ef4](https://github.com/iyowei/clis/commit/9654ef4db3cfff458647be263d0c85ffeca2ddaf))
* 补强构造参数与配置校验, 拒绝空或相对 roots 与空 home ([94093d6](https://github.com/iyowei/clis/commit/94093d678c51ba204bde26e65597aa9c5dfb47ed))
* 重做 du stderr 解析以还原 GNU shell-escape 路径并降级子进程异常 ([bbc60e1](https://github.com/iyowei/clis/commit/bbc60e103f9a35c3c37b466e7fe120375cc12f84))


### Features

* collectFacts 支持注入 pack 事实 ([08f77b6](https://github.com/iyowei/clis/commit/08f77b699839e326f6ff20eb40baa4a71628c9a7))
* 基准套件支持自定义工作区根与压测独立存档 ([fb25812](https://github.com/iyowei/clis/commit/fb25812be90bd5764f684412baffa9751fd69ba4))
* 拆分拒绝与未尝试归因并透出清单 trailer ([114d46d](https://github.com/iyowei/clis/commit/114d46d960957635bfbf675de996a64d36120b31))
* 路径风味可显式注入, 测试断言脱离宿主 OS ([00831a9](https://github.com/iyowei/clis/commit/00831a9f010698bac624cc79352334f4339576c9))


### Performance Improvements

* 为成功侧 kind 常量标注纯构造以支持消费方 tree-shaking ([64cce4e](https://github.com/iyowei/clis/commit/64cce4e7ca880e1e9a054448a1fe0b0189305061)), closes [#__PURE__](https://github.com/iyowei/clis/issues/__PURE__)
* 体积统计改显式栈与 32 路有界并发并补 errno ([6fb1bec](https://github.com/iyowei/clis/commit/6fb1becac452a2d59426cea512006ccafc25cdae))


### BREAKING CHANGES

* isSweepError now narrows to a per-code union (NarrowedSweepError) instead of SweepError and rejects error-shaped objects without a string message; callers reading details fields without narrowing by code no longer type-check.

## @iyowei/sweep-node-modules [0.5.1](https://github.com/iyowei/sweep-node-modules/compare/@iyowei/sweep-node-modules@0.5.0...@iyowei/sweep-node-modules@0.5.1) (2026-09-30)


### Bug Fixes

* 补齐 du 批量调用前的取消检查点 ([1893a8f](https://github.com/iyowei/sweep-node-modules/commit/1893a8fad620cfda3bce095c33a6afb6bf9a33a9))

# @iyowei/sweep-node-modules [0.5.0](https://github.com/iyowei/sweep-node-modules/compare/@iyowei/sweep-node-modules@0.4.0...@iyowei/sweep-node-modules@0.5.0) (2026-09-29)


* feat!: API 公开面收口, 补齐缺失导出并撤除越界项 ([0d345e2](https://github.com/iyowei/sweep-node-modules/commit/0d345e25ed8ef546ef5e0aee539267cb5421ff76))
* feat!: 跳过集册结果形态落定, 入参解耦并补候选构造 ([6f4f450](https://github.com/iyowei/sweep-node-modules/commit/6f4f450938f79249c159ce2b2bd1b7dffb561122))
* feat!: 公开面刀 B 收口, 安全闸 / 设备边界 / 删除侧结果形态落地 ([1e4ca5f](https://github.com/iyowei/sweep-node-modules/commit/1e4ca5fc4dff62bfae6cb6713d85e18bf81db5e2))
* feat!: 体积告警结构化并补全结果三桶划分 ([d0e26bb](https://github.com/iyowei/sweep-node-modules/commit/d0e26bbc415b2099ec2335afd1b403e9442b30dc))
* feat!: 扫描告警结构化并收紧名单字段必填 ([56a1863](https://github.com/iyowei/sweep-node-modules/commit/56a18632fe7e87f1177a36db48ab86d50ad24633))


### Bug Fixes

* 中止报告取批次序最前触发条, 消除并发取值漂动 ([e0aaadf](https://github.com/iyowei/sweep-node-modules/commit/e0aaadf467bcef4f6bf1a008249dd3dbcdfbfd9c))
* 更正作者标识为 iTonyYo ([2d2be63](https://github.com/iyowei/sweep-node-modules/commit/2d2be633b25455658ed905fbad310b284257a5ec))
* 配置装载错误结构化, 对齐 SweepError 契约 ([7842f22](https://github.com/iyowei/sweep-node-modules/commit/7842f22949bcd37ee95e7ed6e0005366ae33cc75))


### Features

* API 包发布形态落地, 补齐构建链与发布闸门 ([3207a96](https://github.com/iyowei/sweep-node-modules/commit/3207a9663492a7f902b555b3c0c1cb39c3804837))
* 扫描侧实现取消信号与进度回调 ([baf5b64](https://github.com/iyowei/sweep-node-modules/commit/baf5b64114af26fc1ec8863abf1ab3e897647959))
* 扫描命中新增所属根字段 ([8ae50a7](https://github.com/iyowei/sweep-node-modules/commit/8ae50a73e70843b69ad3ffaa4ddc48ef4f11001a))
* 编排层 createSweeper 落地, CLI 退化为渲染薄壳 ([5f81bd9](https://github.com/iyowei/sweep-node-modules/commit/5f81bd92c6f24de932f3c6722ae582536e56f164))
* 落地公开面错误模型与域类型骨架 ([24d8292](https://github.com/iyowei/sweep-node-modules/commit/24d8292dfab24e89105f52d22773bc4c78917779))


### Performance Improvements

* 删除执行改 4 路有界并发, 保持输入序与中止语义 ([0f8e6af](https://github.com/iyowei/sweep-node-modules/commit/0f8e6af73ea235cb6d0dc9f01a35fed48eab201a))


### BREAKING CHANGES

* RenderEntry 类型改由 CLI 包导出, runtimeLabel 与 writeTextFile 不再自 API 包导出, 调用方需自取运行时信息并把写文件改用 node:fs/promises 的 writeFile
* collectSkips / deletionBatch / skipsBatch 第三参改收 SweepPolicy 对象, 调用点改传 { releaseSuspects: <原 boolean> }; RenderEntry.suspect 改必填, 构造处需显式给出该字段
* RejectedTarget 与 AbortedBatch 的 reason 拆为 code 与 message (定位信息进 details / path), FailedTarget 更名 TargetFailure 并把 error 拆为 code / errno / message / partialRisk, findCrossDeviceTargets 的返回由 Map 改为 CrossDeviceEntry[] 数组 (需 has / get 查询的调用方改走 crossDeviceIndex), ValidationResult 新增必填 mappings 字段
* SizeResult.warnings 元素由字符串改为对象, 取原文案读 message, unmeasured 项新增必填 code, 自定义 Sizer 实现须补 basis 并适配 measure 的新签名
* ScanResult.warnings 元素由字符串改为对象, 取原文案读 message, 自定义 Scanner 实现须为 excludeMatches 与 includeMatches 补空数组
