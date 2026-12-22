# clis 工程技术文档总索引

> 文档类型: 仓库级工程技术文档总入口
> 适用对象: 本仓维护者与 AI Agent
> 范围说明: 仓根 `docs/` 仅收录跨产品的仓库治理、工程机制、开发指南与仓级 ADR; 各工具产品的整体设计、协议与产品 ADR 全部内聚在各自产品主包的 `packages/<pkg>/docs/` 下。分层规则见 [文档分层协议](designs/docs-layering.md) 与 [ADR 0019](adrs/0019-two-tier-package-owned-docs.md)。
>
> 命名约定: `designs/` 下的文件名不带日期, 修订日期登记在正文的「修订记录」里; ADR 按全仓唯一四位编号顺延追加, 已接受的决定不原地改写。

## 包与产品文档入口

- **`create-clis` (集合仓生成器)**: 用户向用法见 [README](../packages/create-clis/README.md); 脚手架架构、快照与契约设计属仓库级设施, 见 [设计文档索引](designs/README.md)。
- **`sweep` (通用多技术栈工作区清理器, 双包)**:
  - 主包 / API 包 (`@iyowei/sweep`, `packages/sweep`): [主包文档入口](../packages/sweep/docs/README.md) (含 6 大内置预设 `node`/`rust`/`python`/`java`/`cpp`/`os-junk`、自定义 `rules`、零依赖三端回收站、配置 v2 `SWEEP_CONFIG` / `~/.config/sweep/config.json`、可编程 API 面、安全防护总账与产品 ADR `0001-0004` / `0007-0008` / `0021-0024`);
  - CLI 薄壳包 (`@iyowei/sweep-cli`, `packages/sweep-cli`, 命令 `sweep`): [CLI 包文档入口](../packages/sweep-cli/docs/README.md) (命令面、自动 `init`/`migrate`、输出与交互契约)。
- **`codd` (MongoDB 9.0 部署装配器, 双包)**:
  - 主包 / API 包 (`@iyowei/codd`): [主包文档入口](../packages/codd/docs/README.md) (含公式设计、Podman / Kubernetes 运维分册、可视化看板 `BOARD.html` 与产品 ADR `0012-0018`);
  - CLI 薄壳包 (`@iyowei/codd-cli`): [CLI 包文档入口](../packages/codd-cli/docs/README.md) (命令面、向导交互、退出码、无敏伴生锁 `<stem>.lock.json` 与全局索引契约)。
- **`fan` (macOS 风扇转速控制器, 双包)**:
  - 主包 / API 包 (`@iyowei/fan`, `packages/fan`): [主包文档入口](../packages/fan/docs/README.md) (含 AppleSMC 键值契约、API 面设计与原生 C 助手 ADR 0026);
  - CLI 薄壳包 (`@iyowei/fan-cli`, `packages/fan-cli`, 命令 `fan`): [CLI 包文档入口](../packages/fan-cli/docs/README.md) (命令面、选项与渲染契约)。
- **`wake` (跨网段 Wake-on-LAN 远程唤醒, 双包)**:
  - 主包 / API 包 (`@iyowei/wake`, `packages/wake`): [主包文档入口](../packages/wake/docs/README.md) (含网络传输设计与 ADR 0025);
  - CLI 薄壳包 (`@iyowei/wake-cli`, `packages/wake-cli`, 命令 `wake`): [CLI 包文档入口](../packages/wake-cli/docs/README.md) (命令面、选项与退出码契约)。
- **`rim` (全链路站点体检与上线门禁, 双包)**:
  - 主包 / API 包 (`@iyowei/rim`, `packages/rim`): [主包文档入口](../packages/rim/docs/README.md) (含五大统一探针、随包可编程 Lighthouse / `axe-core`、原生 `node:tls` / `node:http2` / 全链扫描、单条靶向复测、噪声边缘稳定、`owner`/`repro` AI 反馈协议与多领域路线图、Bun 优先双运行时底座、SSRF IP 钉选、基线水位线及 ADR `0033-0036`);
  - CLI 薄壳包 (`@iyowei/rim-cli`, `packages/rim-cli`, 命令 `rim`): [CLI 包文档入口](../packages/rim-cli/docs/README.md) (命令面、选项、退出码与统一 JSON 信封契约)。
- **`doze` (跨平台 SSH 远程休眠与睡眠锁诊断, 双包)**:
  - 主包 / API 包 (`@iyowei/doze`, `packages/doze`): [主包文档入口](../packages/doze/docs/README.md) (含免配置 SSH 解析、Windows P/Invoke 脱离休眠载荷、跨 OS 唤醒锁诊断与 ADR `0037`);
  - CLI 薄壳包 (`@iyowei/doze-cli`, `packages/doze-cli`, 命令 `doze`): [CLI 包文档入口](../packages/doze-cli/docs/README.md) (命令面、选项、退出码与 JSON 口径)。
- **`redd` (Redis 8 部署装配器, 双包)**:
  - 主包 / API 包 (`@iyowei/redd`, `packages/redd`): [主包文档入口](../packages/redd/docs/README.md) (含 COW 预留 `maxmemory` / 四层内核联动公式、Redis 8 ACL v2、四拓扑 `single`/`sentinel`/`k8s-single`/`k8s-sentinel` 与产品 ADR `0038-0040`);
  - CLI 薄壳包 (`@iyowei/redd-cli`, `packages/redd-cli`, 命令 `redd`): [CLI 包文档入口](../packages/redd-cli/docs/README.md) (命令面、4 步向导、退出码、无敏伴生锁 `<stem>.lock.json` / 全局索引与 JSON 口径)。
- **`@iyowei/db-state` (仓内私有共享库)**: 为 `codd` 与 `redd` 统一提供无敏伴生锁 (`<stem>.lock.json`)、软链守卫与硬链排他锁、无敏落盘红线校验、全局 XDG 索引与跨工具端口冲突检测、服务优先命名及一次性凭据载荷原语 (源码位于 `packages/db-state/`, 不对外发布; 见 [README](../packages/db-state/README.md) 与 [ADR 0041](adrs/0041-non-sensitive-db-state-and-split-credentials.md))。
- **`rig` (服务端工程与容器就绪度门禁 (12-Factor / 容器 / 编排 / 技术栈), 双包, 待首发 `private: true`)**:
  - 主包 / API 包 (`@iyowei/rig`, `packages/rig`): [包 README](../packages/rig/README.zh-CN.md);
  - CLI 薄壳包 (`@iyowei/rig-cli`, `packages/rig-cli`, 命令 `rig`): [CLI README](../packages/rig-cli/README.zh-CN.md)。
- **`reel` (高清终端演示视频与 GIF 渲染器 (VHS / 1080P / 居中浮窗), 双包, 待首发 `private: true`)**:
  - 主包 / API 包 (`@iyowei/reel`, `packages/reel`): [包 README](../packages/reel/README.zh-CN.md);
  - CLI 薄壳包 (`@iyowei/reel-cli`, `packages/reel-cli`, 命令 `reel`): [CLI README](../packages/reel-cli/README.zh-CN.md)。
- **`slim` (默认 100% 数学无损的图片压缩工具 (PNG / JPEG / AVIF / WebP), 双包, 待首发 `private: true`)**:
  - 主包 / API 包 (`@iyowei/slim`, `packages/slim`): [包 README](../packages/slim/README.zh-CN.md);
  - CLI 薄壳包 (`@iyowei/slim-cli`, `packages/slim-cli`, 命令 `slim`): [CLI README](../packages/slim-cli/README.zh-CN.md)。
- **`taut` (代码与运行态极客体检门禁 (0 死代码 / 内存稳态 / 0 拷贝 / 产物纯净), 双包, 待首发 `private: true`)**:
  - 主包 / API 包 (`@iyowei/taut`, `packages/taut`): [主包文档入口](../packages/taut/docs/README.md) (含 `rim` × `rig` × `taut` 三支柱边界、第三方优先探针矩阵、废弃 API / 未引用 Cargo feature / 0 拷贝 / 产物新鲜度 / 运行态内存与 CPU 稳态体检与产品 ADR `0052`);
  - CLI 薄壳包 (`@iyowei/taut-cli`, `packages/taut-cli`, 命令 `taut`): [CLI 包文档入口](../packages/taut-cli/docs/README.md) (命令面、退出码与 `--json` / `--strict` / `--diff` 契约)。
- **`msh` (纯 Rust 3D 网格修复、流形体检、BVH 碰撞与逆向扫描计量 CLI, 纯 Rust 原生单二进制, 待首发 `publish = false`)**: 用户向用法见 [README](../packages/msh/README.zh-CN.md)。
- **`mech` (纯 Rust 机械公差蒙特卡洛、运动学、保持力与截面 FEA CLI, 纯 Rust 原生单二进制, 待首发 `publish = false`)**: 用户向用法见 [README](../packages/mech/README.zh-CN.md)。
- **`@iyowei/cli-updater` (仓内私有共享库)**: 为仓内全部 CLI 提供统一 `update` 自更新与 `uninstall` 卸载引擎 (跨一键脚本 / Homebrew / `bun` / `npm` / `pnpm` / `yarn` / `volta` 识别安装源并隔离执行更新或清理, 源码位于 `packages/cli-updater/`, 不对外发布; 见 [包级文档入口](../packages/cli-updater/docs/README.md) / [README](../packages/cli-updater/README.md))。
- **`@iyowei/cli-i18n` (仓内私有共享库)**: 为仓内全部 CLI 提供零依赖中英双语 (`zh` / `en`) 解析、操作系统真实 UI 语言探测 (`system` 默认跟随) 与各 CLI 独立偏好持久化 (`lang.json`, 源码位于 `packages/cli-i18n/`, 不对外发布; 见 [README](../packages/cli-i18n/README.md))。
- **`@iyowei/cli-tty` (仓内私有共享库)**: 零依赖终端显示列宽与折行、色彩能力探测与 ANSI SGR 样式、Braille 进度旋转器与流光渲染以及交互式 `readline` 确认会话 (`readline-session`) 统一原语库 (源码位于 `packages/cli-tty/`, 不对外发布; 见 [README](../packages/cli-tty/README.md))。
- **`snap` (跨平台原生截图与标注 CLI, Rust, `packages/snap`, `publish = false`)**: [产品文档入口](../packages/snap/docs/README.md) (含冻结全屏画布与多屏 DPI 架构、三端 PAL 后端策略、A/B 双层 Toolbar 插件协议、热待机与原生 SwiftUI/AppKit 壳、macOS `mmap` / 120Hz 增量性能稳态、纵深安全加固与产品 ADR `0043-0051` / `0053-0054`)。
- **`m3f` (纯 Rust 3MF / FDM 切片审计、物理求解与前置体检 CLI, Rust, `packages/m3f`, `publish = false`)**: [产品文档入口](../packages/m3f/docs/README.md) (含 34 大门禁家族、纯 Rust 3MF Core 1.3 + OPC + 流形校验、闭式 FDM 物理栈、Stage-2 Bambu Studio CLI 真切与回执校验、零遗漏核对清单与产品 ADR `0055`)。

## 仓库级决策 (ADR)

- [仓库级架构决策记录索引](adrs/README.md): 收录集合仓工程基建、双运行时、分发形态、双包结构、文档分层、跨 CLI 契约 ([ADR 0028](adrs/0028-cross-cli-contract-and-json-envelope.md))、一键安装 / Homebrew 分发 ([ADR 0029](adrs/0029-unified-installer-and-homebrew-distribution.md))、单文件内联与工具清单收敛 ([ADR 0030](adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md))、主包原生双语与 SIGINT 分流 ([ADR 0031](adrs/0031-native-library-locale-and-sigint-contract.md))、OS 平台拒装与 Windows 延迟自卸载 ([ADR 0032](adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md))、数据库工具无敏状态与凭据拆分 ([ADR 0041](adrs/0041-non-sensitive-db-state-and-split-credentials.md)) 及 Rust Workspace 平行赛道引入 ([ADR 0042](adrs/0042-rust-workspace-and-native-cli-ecosystem.md)) 等仓级重大决策。

## 仓库级设计 (治理与脚手架)

- [设计文档索引 (按推荐阅读顺序)](designs/README.md): 集合仓定位、包分类、依赖方向、文档分层、能力分档、脚手架机制、工具清单与启动器单源流水线、跨平台统一安装器、Homebrew Tap 分发管线、跨平台 CI 防线与技术债台账。

## 开发与协作

- [开发指南](development.md): 环境准备、常用命令、双运行时验证、发布链与提交钩子。
- [npm 发布与新包首发操作指南](releasing.md): 日常迭代发版、新包 `0.0.1-stage` 起步发布、Trusted Publisher 登记与排错手册。
- [贡献指南 (English)](../CONTRIBUTING.md) / [贡献指南 (中文)](../CONTRIBUTING.zh-CN.md) / [安全策略](../SECURITY.md)。
