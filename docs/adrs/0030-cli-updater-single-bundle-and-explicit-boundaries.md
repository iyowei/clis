# ADR 0030: cli-updater 维持单文件内联与仓级边界收敛

> 状态: 已接受
> 日期: 2026-12-04
> 关联: [集合仓定位](../designs/collection-positioning.md)、[技术债登记](../designs/tech-debt.md)、[ADR 0028](0028-cross-cli-contract-and-json-envelope.md)、[ADR 0029](0029-unified-installer-and-homebrew-distribution.md)

## 背景

随着仓内 CLI 工具增长到 5 个 (`sweep`、`codd`、`fan`、`wake`、`create-clis`), 三类工程权衡浮出水面:

1. **是否将 `@iyowei/cli-updater` 按子命令拆分为懒加载多 chunk 产物**: `@iyowei/cli-updater` 同时包含 `update` 与 `uninstall` 逻辑, 全量内联到各 CLI 的单文件 `dist/cli.js` 后约占 ~60 KB (未压缩);
2. **新增 CLI 工具的跨仓登记摩擦力**: 新增一个工具过去需要手工同步 `install.sh`、`install.ps1`、各包 `install.{sh,ps1}`、`homebrew-formula-core.ts`、`install.test.ts` 与 `tsconfig.json`;
3. **跨语言转写框架与通用 AI 治理技能的归属**: 异构语言转写套件 (`conformance`) 与通用工程技能 (`.agents/skills/`) 属于通用 AI 研发设施, 与具体 CLI 产品生命周期不同步。

## 决策

### 1. `@iyowei/cli-updater` 暂不拆 chunk, 维持单文件内联

- **实测依据**: 在目标主运行时 Bun 下, 现有全量内联的 `dist/cli.js` 冷启动耗时仅约 `30-31ms`, 解析额外的 ~60 KB JS 带来的冷启动差异在毫秒级以下, 远低于一次终端交互或磁盘 I/O 延迟;
- **成本权衡**: 拆出多 chunk 会破坏单文件产物模型 (`dist/cli.js` + `dist/manifest.json` 的单一 `cliSha256` 自证契约), 增加打包脚本、安装脚本校验与打包白名单的复杂度;
- **重审触发条件** (见 [技术债登记](../designs/tech-debt.md) `TD-09`): 仅当需要显著压低单文件分发体积、冷启动出现可感知退化 (>100ms), 或出现第 2 个只需轻探针而无需下载器/卸载器的工具时, 再按子路径拆分。

### 2. 工具元数据收口到单源 `tools.manifest.json` + 零摩擦生成链

- 根目录 `tools.manifest.json` 成为全部 CLI 工具元数据的单一事实源;
- `scripts/sync-tools.ts` (`bun run sync:tools`) 负责双向校验工作区带 `bin` 包覆盖率、生成全部 `packages/<cli>/install.{sh,ps1}` (其中非 Windows 平台工具生成零网络秒拒脚本) 并同步根 `install.{sh,ps1}` 生成围栏段落, 由 `scripts/ci.ts` 的 `lint:tools` 门禁物理守住;
- `scripts/lib/homebrew-formula-core.ts` 与 `scripts/install.test.ts` 直接消费 `tools.manifest.json`, 消除手工复制表;
- `scripts/new-tool.ts` (`bun run new:tool <name>`) 一条命令完成建包、更新 `tsconfig.json`、`tools.manifest.json`、生成 `bin/*` 启动器与同步全仓安装器;
- 一键安装器生成的 POSIX/Windows shim 在安装期钉死可用运行时绝对路径 (`PINNED_RUNTIME` / `CLIS_PINNED_RUNTIME`), 热路径零子进程探测直接 `exec`, 运行时被移除时自动回退动态探测。

### 3. 通用技能与转写套件迁出至独立 `dotAI` 仓, 原生 C11 门禁沉淀进工程链

- `.agents/skills/` 4 个治理技能与 `conformance` 异构语言转写套件整体迁出至独立 `dotAI` 仓, 保持本仓轻盈聚焦 CLI 产品与双运行时工程门禁;
- 原生 C11 源码 (`packages/fan/native/`) 的 `clang-format` 与 `clang --analyze` 检查沉淀为 `packages/fan/native/.clang-format` 与 `scripts/lint-native-c.ts`, 经根 `package.json` (`lint:c` / `lint:c:fix` / `format:c` / `format-check:c`)、`lefthook.yml` 与 `scripts/ci.ts` (`lint:c`) 纳入常态工程链。

## 后果

- **正面**: 保持单文件分发与 `dist/manifest.json` SHA-256 校验简洁性; 新增 CLI 工具从 10+ 处手工改动收敛为一条命令; C11 代码与 TS 代码享受同等级别的格式化与静态分析门禁;
- **代价**: `dist/cli.js` 单文件体量继续携带完整 updater 代码 (~60 KB), 在触发 `TD-09` 阈值前有意接受这一冗余。
