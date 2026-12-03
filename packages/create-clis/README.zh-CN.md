# create-clis

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm](https://img.shields.io/npm/v/create-clis)](https://www.npmjs.com/package/create-clis)

[English](https://github.com/iyowei/clis/blob/main/packages/create-clis/README.md) | **中文**

从本仓骨架的泛化快照生成一个独立的新 clis 集合仓: 带能力档位与通用词汇, 开箱就是一条全绿的 CI。

## 要求

- **运行时**: bun (任意近期版本), 或 node 22.18.0 或更新 (版本下限见包的 `engines` 声明)。
- **免安装**: 生成器无需预先全局安装; 每次运行按需从 registry 解析包。
- **生成物是 bun 工程**: 运行生成器 bun / node 皆可, 但生成出来的项目由 bun 管理 (版本 pin 与依赖安装都走 bun); 默认收尾会执行 `bun install`, `--no-install` 可跳过。

## 使用

```shell
# npm: npm create 约定等价于 npm exec create-clis
npm create clis

# pnpm
pnpm create clis

# bun: bun create clis 即 bunx create-clis
bun create clis

# deno: deno create 遵循 npm 的 create- 约定 (npm:clis 解析为 create-clis)
deno create npm:clis

# 也可以直接跑包名
bunx create-clis
npx create-clis

# yarn Berry 没有 create 约定, dlx 是等价入口
yarn dlx create-clis

# 或一键脚本独立安装 (macOS / Linux, 无需预装 Node / Bun)
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/create-clis/install.sh \
  | sh
```

Windows PowerShell 一键独立安装 (无需预装 Node / Bun):

```powershell
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/packages/create-clis/install.ps1 `
  | iex
```

这些入口等价; 目标目录缺省是当前目录下以项目名命名的子目录:

```shell
# 交互问答: 位置参数是目标目录, 其余变量逐个提问
bunx create-clis my-tool

# 零交互: 全部取默认值
bunx create-clis my-tool --yes

# 经 npm create 调用时, 旗标写在 -- 后面 (这是 npm 生态的既有行为)
npm create clis -- my-tool --tier core
```

无旗标时逐项提问, 方括号内是默认值、回车采用, 答错会说明原因并重问; 给过旗标 (或位置参数) 的字段直接采用、不再提问; `--yes` 则全部取默认值, 全程零交互 (须由 `[dir]` 或 `--name` 提供目标名; 若 `git config user.name` 未配置或含空格 / 非 ASCII 字符, 还须显式提供可解析的合规 GitHub `--owner`)。

**目标目录**: 已存在且非空直接拒绝 (不做覆盖, 也没有 `--force` 逃生口; 覆盖的风险远大于那点便利); 已存在但为空的目录可用, 文件落进该目录。

失败时打印原因并以非零退出码结束; 写入开始后失败留下的半成品目录会如实指出并保留 (不悄悄清理, 可自行查看或删除)。

## 变量与旗标

五个变量, 与模板的泛化词汇表一一对应:

- **项目名**: 位置参数 (目标目录的 basename) 或 `--name`; 没有默认值, 校验 kebab-case (如 `my-tool`);
- **scope**: `--scope`; 默认不带 (裸包名), 带时以 `@` 开头 (如 `@me`);
- **bin 名**: `--bin`; 默认由项目名派生短形态 (三段及以上取「首段 + 其余段首字母」: `clean-build-cache` → `clean-bc`);
- **owner**: `--owner`; 默认取 git 全局 `user.name`;
- **仓库地址**: `--repo`; 默认 `https://github.com/<owner>/<name>`。

其余旗标:

- **`--tier <档>`**: `core` / `standard` / `full` 三选一, 默认 `standard`;
- **`--no-git`**: 跳过 `git init` (默认执行);
- **`--no-install`**: 跳过依赖安装 (默认执行);
- **`--yes`**: 全部取默认值, 零交互 (须提供 `[dir]` 或 `--name`, 且当 `git config user.name` 未配置或含空格 / 非 ASCII 时须传合规 `--owner`);
- **`--lang <system|en|zh>`**: 单次覆盖显示语言 (另支持环境变量 `CREATE_CLIS_LANG` / `CLIS_LANG`; 默认 `system` 自动跟随操作系统语言);
- **`--json`**: 以结构化 JSON 格式输出至 `stdout` 并将错误载荷输出至 `stderr` (生成脚手架时须配合 `--yes` 避免交互阻塞);
- **`-V`, `--version`**: 打印版本号;
- **`-h`, `--help`**: 打印帮助;
- **`create-clis lang [system|en|zh]`**: 查看或独立保存显示语言偏好 (`~/.config/create-clis/lang.json` / `%APPDATA%\create-clis\lang.json`);
- **`create-clis update [--check] [--pm <管理器>] [--registry <url>] [--force] [--verbose] [--json]`**: 一键脚本独立安装或全局安装 (bun / npm / pnpm / yarn / volta) 场景下自动识别安装来源并原地自更新; 经外部源码开发软链 (`~/.local/bin` / `bun link` / `npm link`) 运行时自动卸载软链并切换安装全局最新版 (`--check` 仅检查);
- **`create-clis uninstall [--dry-run] [--keep-config] [-y] [--pm <管理器>] [--verbose] [--json]`**: 自动识别安装来源 (Homebrew / 一键脚本 / bun / npm / pnpm / yarn / volta), 默认彻底卸载本体并清理 `~/.config/create-clis` (`--dry-run` 仅预览, `--keep-config` 保留语言等配置)。

经 `npm create` 调用时, 旗标要写在 `--` 后面 (`npm create clis -- --tier core`), 该首层 `--` 由 npm 按生态约定剥离; 生成器自身也支持 `--` 终止选项解析, 将其后的参数视作目标目录 (用于逃逸以 `-` 开头或名为 `update` / `uninstall` 的目录参数, 如 `create-clis -- update`)。各变量的取值在收集那一刻就校验 (项目名 kebab-case、bin 名命令行可用、scope / owner / 仓库地址形态), 不合法当场给原因。

## 档位

`--tier` 三选一, 默认 `standard`。三档是减法: `full` 是完整箱, `standard` 是 `full` 减增强档装备, `core` 是 `standard` 再减标准档装备。

- **core**: 双包工程骨架 (工具 + 库)、基础测试与发布闭环 (集合里每个仓库都默认全带的那一层);
- **standard** (默认): 在 `core` 之上加标准档治理装备: 依赖方向闸门 (`lint:deps` 及其单测) 与技术债登记册 (`docs/designs/tech-debt.md`);
- **full**: 再加增强档装备: 转写契约套件 (`scripts/conformance/`, 确定性验收器 + 变异自证 `lint:mutants` + 差分模糊测试 `fuzz` / `fuzz:diff`)、跨语言转写基建文档 (`docs/conformance/`) 与覆盖台账闸门 (`lint:coverage`)。`packages/<name>/docs/protocol/` 已预置最小 greet 示例契约、覆盖表、金样本语料、变异体与模糊测试目标, 与 `core` / `standard` 一样开箱 `bun run ci` 与 `bun run fuzz:diff` 全绿; 替换业务代码时同步更新该协议目录即可。

生成物恒为双包集合仓形态 (工具 + 库): 生成器不产出单包仓, 要单包的话生成后自行裁剪。档位只是生成那一刻的装箱单: 它不写进任何配置文件, 之后升降档是手工的按件增删 (裁剪规则见 [capability-tiers.md](https://github.com/iyowei/clis/blob/main/docs/designs/capability-tiers.md))。

## 生成物

模板是派生出来的, 不是维护出来的: 像依赖锁文件由包管理器生成而不是手抄, 模板由生成器的构建步骤从本仓直接产出; 仓库改了, 下次构建就带上, 不需要人工同步。构建还带一道零残留自检: 模板里不得再出现原项目词汇, 出现即构建失败。

生成物是一份独立的新集合仓, 从落成那一刻起就与本仓无持续关系 (生成即脱离): 生成器不提供对它的升级或同步, 模板之后的演进不回流进已生成的项目。它自带:

- **工程骨架**: workspaces / turbo / 根 tsconfig / 配置族 (oxlint / prettier / editorconfig / gitattributes / gitignorerc / nvmrc / bunfig) / 版本 pin;
- **提交与钩子链**: lefthook + `install-git-hooks` (机器上没有 lefthook 时降级) + `safe-install`;
- **闸门链单源**: `scripts/ci.ts` 是唯一一份步骤清单 (手动全链、pre-push、CI 与 Release 前置 `checks` 都从它走), `bun run ci` 一条命令跑完全套;
- **发布闭环**: semantic-release 自动发布, 凭据走 OIDC 可信发布 + environment 人工批准, 另有发布凭据预检与逐包发布自证;
- **文档体系**: docs 索引 / designs 最小单元组织 / ADR 模板 / CONTRIBUTING / SECURITY / 行为准则;
- **AI 协作文件**: AGENTS.md 与 `.vscode` 推荐配置;
- **两个示例包**: `<name>-cli` (CLI 薄壳) 与 `<name>` (库), 带一个 greet 最小示例, 整包替换成你自己的工具即可。

生成按固定顺序跑: 收集变量 → 复制快照 → 按档裁剪 → 代入词汇 → 格式化收口 (回到 prettier 稳定态, 也就是产物自己 `format-check` 闸门的前提) → 残留自检 → 收尾 (`git init` 与依赖安装, 默认都执行)。完成后打印 next steps: 进入目录、`bun run ci` 验证全绿、从 `docs/README.md` (文档总索引) 读起, 开始改造。

每个发布出去的版本都先自证过一遍: 拿它生成一个完整项目、装好依赖、把生成物的整套闸门链跑到全绿, 才允许发布。

## 遵循的社区最佳实践

`create-clis` 遵循以下六项 CLI 规范:

- **AI Agent 友好与确定性执行**: 支持 `--yes` 零交互生成、`--tier` / `--no-git` / `--no-install` 显式控制以及结构化 `--json` 输出与错误载荷, 拒绝覆盖已存在且非空的目录; 生成流程内置原仓词汇残留扫描与格式化自检, 失败保留现场并返回非零退出码。
- **[clig.dev](https://clig.dev)**: 交互提示与 `--yes` 自动化双通道并行、非 TTY 安全防挂死、`stdout`/`stderr` 分流与当场精准校验反馈。
- **POSIX & GNU 规范**: 标准 `-h` / `--help`、`-V` / `--version`、通过 `--` 终止选项解析 (`create-clis -- update`) 及 `kebab-case` 长选项 (`--no-git` / `--no-install`)。
- **[`NO_COLOR`](https://no-color.org)**: 尊重非空 `NO_COLOR`、`TERM=dumb` 与非 TTY 纯文本降级。
- **XDG Base Directory**: 语言偏好存于 `$XDG_CONFIG_HOME/create-clis/lang.json` (`~/.config/create-clis/lang.json` / `%APPDATA%\create-clis\lang.json`), 独立运行时隔离于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 默认输出简洁干净, 生成仓库默认践行 API 主包 + CLI 薄壳分离, 明确配置优先级 (`--lang` > `CREATE_CLIS_LANG` > `CLIS_LANG` > `lang.json` > 系统语言)。

## 开发

包脚本:

- `bun run build`: 一次产出两份东西: 模板资产 (`assets/template/`, 由骨架清单从本仓构建) 与可执行产物 (`dist/`, 含启动器对账用的清单);
- `bun run verify:release`: 发布前置校验: 干净检出、产物出自本提交、清单自洽、`dist/create-clis.js` 单文件 `512 KiB` 体积上限门禁、以及发行面包内文件与白名单相符;
- `bun run heavy-smoke`: 重量级冒烟: 对已校验的不可变包执行 `npm pack` 并在独立隔离目录以 `npm install --omit=dev` 装包, 通过装好的入口验收三场景: 场景 A 生成默认 `standard` 档完整项目并跑通其全套 `bun run ci`, 场景 B 生成带 `--scope` 的 `core` 档项目并校验裁剪结构与中性构建脚本, 场景 C 生成 `full` 档项目并跑通其全套 `bun run ci` 与 `bun run fuzz:diff`。

`prepublishOnly` 按序串起三者, 发布出去的版本因此自带一份证明: 它生成的项目是绿的。设计与契约文档 (生成器包设计 / 契约 / 档位 / 快照机制) 都在 [docs/designs/](https://github.com/iyowei/clis/tree/main/docs/designs) 下。

---

- 生成器包设计: [scaffold-package.md](https://github.com/iyowei/clis/blob/main/docs/designs/scaffold-package.md)
- 生成器契约: [scaffold-contract.md](https://github.com/iyowei/clis/blob/main/docs/designs/scaffold-contract.md)
