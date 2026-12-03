# ADR 0027: `@iyowei/cli-updater` 采用构建期内联私有库与多包管理器隔离更新引擎

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-03
> **决策者**: 沈委
> **标签**: [架构, 安全, 分发]
> **影响范围**: [packages/cli-updater, packages/sweep-cli, packages/codd-cli, packages/fan-cli, packages/wake-cli, packages/create-clis]

## 上下文与问题 (Context & Problem)

`iyowei/clis` 仓库里同时维护着多个面向终端用户的 CLI 工具 (`sweep`、`codd`、`fan`、`wake`、`create-clis`), 且承诺在 Bun 与 Node.js (`>= 22.18.0`) 双运行时下零第三方运行时依赖交付单文件 CLI 产物。

让用户跑 `<tool> update` 和 `<tool> uninstall` 时, 很快撞上三件麻烦事:

1. **安装来源混杂**: 同一份单文件 CLI 可能通过 `bun add -g`、`npm i -g`、`pnpm add -g`、`yarn global add`、`volta install`、Homebrew (`brew install`) 或一键独立安装脚本落到用户机器上, 甚至可能被 `npx` / `bunx` 临时拉起, 或从本地源码软链 (`bun link`) 启动。
2. **各自维护更新代码必定漂移**: 如果 5 个 CLI 各自实现一套来源探测、tarball 校验、Windows `.cmd` 转义和 `uninstall` 确认逻辑, 任何一处修了一个安全漏洞, 另外 4 个包就会漏掉。
3. **不能增加终端用户的安装依赖**: 如果把更新引擎作为普通 npm `dependencies` 发布, 会破坏各 CLI "零第三方运行时依赖、单文件分发" 的约束; 在 `standalone` 或离线裁剪环境下, 多一层包依赖也会让自更新自己踩到自己。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 B: 把 `@iyowei/cli-updater` 作为独立公开 npm 包由各 CLI 运行时 `dependencies` 引入]**

放弃理由: 违反各 CLI 零第三方运行时依赖的交付契约; 更致命的是在自更新或自卸载过程中, 包管理器更换或删除包目录时如果正在动态加载外部依赖树, 容易在 Windows 上触发文件占用锁死或半截替换失败。

**[方案 C: 在各个 `*-cli` 包里各自实现精简版更新/卸载脚本, 不建共享库]**

放弃理由: 7 类安装源探测、SRI (子资源完整性) 校验、防 Zip-Slip USTAR 解包与 Windows `node.exe` 直调逻辑合计超过数千行且安全边界密集, 复制 5 份必然快速分叉, 也无法通过单点测试覆盖全仓。

**[方案 D: 更新时按当前进程运行时 (`process.versions.bun` vs `node`) 直接调对应包管理器]**

放弃理由: 仓内 CLI 的启动器均为 Bun 优先, 即使用户当初是用 `npm i -g` 装的, 跑起来依然可能是 Bun 进程。按运行时猜安装器会导致跨管理器覆盖安装和 `PATH` 副本冲突。

## 决策与理由 (Decision & Why)

1. **仓内私有共享库 + 构建期全量内联**:
   - `@iyowei/cli-updater` 保持 `"private": true` 与 `"clisRole": "shared-lib"`, 不单独发布到 npm;
   - 各 CLI 包通过 `devDependencies` 引用它, 构建脚本将实际用到的导出全量打进各自的 `dist/cli.js` / `dist/create-clis.js` 单文件产物, 运行期零外部模块解析开销;
   - 顶层入口 `src/index.ts` 只暴露 6 个值导出 (`runSelfUpdate`、`readPackageMeta`、`UPDATE_VALUE_FLAGS`、`runSelfUninstall`、`UNINSTALL_VALUE_FLAGS`、`isWithinDir`) 与 10 个稳定类型, 内部算法不从 barrel 泄漏。
2. **以磁盘真实路径为唯一真相源, 隔离执行全部外部工具**:
   - 仅依据解析软链后的磁盘落位路径与安装标记 (`.clis-install.json` / `INSTALL_RECEIPT.json`) 判定 7 类安装源, 彻底摆脱对当前运行时的误判;
   - 全部外部包管理器调用在独立空临时目录 (`withIsolatedCwd`) + 净化环境变量 (`buildIsolatedEnv`) 下执行, 绝不读取当前工作目录的 `.npmrc` 或 `bunfig.toml`, Windows 优先直调 `node.exe` 绕过 `.cmd` 二次解析风险。
3. **声明式扩展钩子保持引擎通用性**:
   - 工具独有的后台服务或额外清理项 (如 `fan` 的 `LaunchDaemon`) 不写死在 `cli-updater` 里, 统一通过 `UninstallExtraHooks` (`keepFlags` / `inspect` / `cleanup` / `externalConfigNote`) 声明注入。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **安全边界单点加固、全仓受益**: 任意修补一处 tarball 解包、Windows 转义或路径探测逻辑, 5 个 CLI 在下次构建后同步生效;
- **单文件离线自洽**: 各 CLI 在运行 `update` / `uninstall` 时所有代码已在内存中, 即使卸载流程把磁盘上的包目录删掉也能正常收尾;
- **测试确定性高**: 全部 `fs`、`spawn`、`fetch`、`env`、`platform` 均支持依赖注入, 在 macOS / Linux / Windows 上都能无外网跑通契约测试。

**代价与风险**

- **略微增加各 CLI 单文件体积**: 全量内联引擎使每个 CLI 产物体积有所上升, 但换来了零运行时依赖与自卸载时不被文件锁死;
- **修改共享库需连带重建消费方**: 改动 `packages/cli-updater` 后, 消费它的 CLI 包需要重新执行构建与发版才能把修复带给终端用户 (由仓内 `scripts/ci.ts` 全量 build + test 门禁兜底)。

## 验证方式与关联引用 (Validation & References)

- 安装源探测与生命周期设计见 [安装源探测与生命周期编排](../designs/origin-and-lifecycle.md);
- 供应链校验与隔离机制见 [供应链校验与子进程隔离](../designs/supply-chain-and-isolation.md);
- 仓内依赖方向约束见 [依赖方向纪律](../../../../docs/designs/dependency-direction.md), 跨工作区 CLI 契约见 `scripts/lint-cli-contracts.ts`;
- `packages/cli-updater/src/*.test.ts` (含 `detect.test.ts`、`tarball.test.ts`、`registry.test.ts`、`uninstall.test.ts`、`runtime.node-smoke.test.ts` 等) 覆盖双运行时与跨平台契约。
