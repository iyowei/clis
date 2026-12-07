# ADR 0033: 内置可编程 Lighthouse、Bun 优先底座与默认零配置桥接

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-06
> **决策者**: 沈委
> **标签**: [产品, 架构, 性能]
> **影响范围**: [packages/rim, packages/rim-cli, tools.manifest.json]

## 上下文与问题

日常维护 `blank`、`fdm` 等 Web 站点时, 每个仓库都要各自复制四百多行 `scripts/lighthouse.ts`、三百多行 `scripts/e2e-smoke.ts` 并各自在 `devDependencies` 里装一份 `lighthouse`。把这套站点质量门禁抽成独立 CLI 工具 `rim` 时, 面对三个直接影响用户体验与性能的关键抉择:

1. **Lighthouse 引擎如何交付**: 是要求用户先手动 `npm i -g lighthouse` 并以子进程调用全局命令, 还是由我们自行重造一套简化审计器, 还是将官方可编程 `lighthouse` 包作为运行期依赖随 CLI 一并安装?
2. **运行时与热路径选型**: 本仓同时运行在 Bun 与 Node.js (`>= 22.18.0`) 下, 如何把 Bun 的原生性能吃满同时不破坏 Node 回退与跨平台契约?
3. **本地服务与冒烟桥接的易用性**: 不同项目既有纯静态产物 (`dist/web`、`dist`), 也有内存预压缩 Bun 应用 (`blank/src/server.ts`、`fdm/serve.ts`), 还有任意语言的外部启动命令; 如何做到用户敲一条 `rim` 就跑起来, 而不是先写几十行胶水脚本?

## 放弃掉的替代方案

**[方案 A: 要求用户预先全局安装 `lighthouse` 并通过子进程调用 `lighthouse` CLI]**

放弃理由: 用户装完 `rim` 还得另装全局 `lighthouse`, 使用门槛成倍增加; 同时每次跑 `mobile` / `desktop` 都要重起一遍 Node/Lighthouse 子进程并反复解析 15MB 级模块与序列化报告, 性能和稳定性都显著落后。

**[方案 B: 自行重新实现 Lighthouse 审计规则]**

放弃理由: Lighthouse 背后的 Core Web Vitals 模拟节流 (Lantern)、无障碍 (`axe-core`)、最佳实践与 SEO 审计矩阵极其庞大且随 Chrome 持续演进, 自研子集既无法与官方四维评分口径对齐, 也会背上沉重维护债。

**[方案 C: 仅提供外部脚本钩子, 不提供默认静态服务与默认 CDP 冒烟桥接]**

放弃理由: 绝大多数静态站或普通前端项目只想在根目录执行 `rim --strict` 即刻验真; 没有默认桥接意味着每个项目都要手写启动脚本与 CDP 客户端, 违背「用户使用必须简单」的核心目标。

## 决策与理由

1. **精确锁定官方可编程 `lighthouse` 为随包依赖 (`--external lighthouse` + 动态懒加载)**:
   - 在 `@iyowei/rim` 与 `@iyowei/rim-cli` 的 `dependencies` 中锁定 `"lighthouse": "13.7.0"` (已实测全依赖树 0 条 `postinstall`/`install` 生命周期脚本, 100% 兼容仓内 `install.sh` / `install.ps1` 的 `--ignore-scripts` 沙箱装包策略与 `smoke:install` 冒烟)。
   - `bun build` 声明 `--external lighthouse`, 保持 `dist/cli.js` 轻盈单文件; 运行期仅在真正执行 Lighthouse 审计时动态 `await import('lighthouse')` 并复用 ESM 模块缓存: 非审计命令 (`--help`/`--version`/`doctor`/`init`/`http`/`smoke`) 零加载开销, 多档位 (`mobile` + `desktop`) 仅支付一次 ~107ms (Bun 实测, 较 Node 快约 1.5x) 解析耗时且全进程内执行。
   - 测试与高阶调用支持通过 `deps.lighthouseRunner` 注入桩函数, 保障全仓离线单测毫秒级确定性运行。
2. **Bun 第一优先, Node `>= 22.18.0` 仅作平滑回退**:
   - 继续沿用仓内单源三端启动器 (`Bun` 优先, `Node >= 22.18.0` 回退, 隔离 `bin/bunfig.toml`)。
   - 在 `@iyowei/rim` 的 `runtime.ts` 中以 `typeof Bun !== 'undefined'` 封装极薄能力检测: Bun 下优先走 `Bun.serve` / `Bun.file` / `Bun.write` / `Bun.sleep`, 无 Bun 时回退 `node:http` / `node:fs/promises` / `setTimeout`; Chrome 调试连接与 E2E 冒烟直接采用 Bun 与 Node 22+ 共有的原生全局 `WebSocket`, 零第三方 `ws` / `puppeteer` 运行时开销。
   - 在无头 Chrome 冷启动窗口并发运行 HTTP 探针, 用步进退避 (`15ms -> 25ms -> 50ms`) 加速 DevTools 端口发现并竞态捕获进程早退。
3. **默认零配置桥接 + 可选扩展桥接**:
   - **目标服务默认桥接**: 传 URL 直接审远端; 未传 URL 时自动加载 `.rim.json` / `rim.config.json`, 无配置则自动探测 `dist/web` / `dist` / `build` / `out` / `public` / `.` 中的 `index.html` 启动内置高性能预压缩静态服务 (`.br`/`.gz` 协商、ETag、安全路径隔离)。
   - **可选扩展桥接**: 需要生产等效动态边缘服务时, 可声明进程内 `module` 桥接 (直接挂载 `export` 指定的 `fetch` 或工厂函数如 `createBlankApp` / `handleRequest`, 0 额外子进程与 0 胶水脚本) 或任意语言 `command` 子进程桥接。
   - **冒烟默认桥接**: 默认内置零配置 Chrome CDP 运行时冒烟 (零未捕获异常、零控制台错误、零失败同源资源), 并支持配置声明式 `smoke.steps` (点击/填值/等待/断言/切页) 或外部命令钩子。

## 后果与权衡取舍

**正面收益**:

- 终端用户只需安装一个 `rim`, 无需额外全局安装 `lighthouse`, 一条命令即可完成 HTTP + Lighthouse + CDP 冒烟全量门禁;
- `blank` 与 `fdm` 可彻底删除各 450+ 行重复 `scripts/lighthouse.ts` 与 340+ 行 `scripts/e2e-smoke.ts` 以及各自 `devDependencies` 中的 `lighthouse`, 仅保留几十行声明式 `.rim.json`;
- 进程内复用 `lighthouse` + Bun 原生服务 + 并发 HTTP 重叠显著降低冷启动与双档审计总耗时。

**代价与边界**:

- `@iyowei/rim-cli` 声明了纯 JS 运行期外部依赖 (`lighthouse` 与 `axe-core`), 为保持 npm 压缩包轻盈并满足 [ADR 0029](../../../../docs/adrs/0029-unified-installer-and-homebrew-distribution.md) 的 Homebrew 离线沙箱约束, 在 [tools.manifest.json](../../../../tools.manifest.json) 显式登记为 `homebrew.bundleMode: "offline-bundle"`: `bun add -g` / `npm i -g` / `bunx` 及仓内跨平台一键安装器 (`install.sh` / `install.ps1`) 继续直接消费轻量 npm `.tgz`, 而 Homebrew (`brew install iyowei/tap/rim`) 消费由同步流水线在对应 GitHub Release 上审计并挂载的纯 JS 离线自包含压缩包 (0 原生二进制、0 安装期脚本), 无需用户联网补装依赖;
- 宿主机仍需具备任意可用的 Chrome / Chromium / Edge 浏览器二进制 (自动跨三端发现或经 `RIM_CHROME_PATH` / `CHROME_PATH` / `--chrome-path` 指定)。

## 关联引用

- 双运行时与 Bun 优先基线: [ADR 0006](../../../../docs/adrs/0006-dual-runtime-bun-first.md)
- 跨平台统一安装与运行时依赖隔离补装: [ADR 0029](../../../../docs/adrs/0029-unified-installer-and-homebrew-distribution.md)
- `rim` 详细架构与安全边界: [架构、桥接与 API 面设计](../designs/rim-architecture.md)
