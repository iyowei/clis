# 生成器契约 (Scaffold Contract)

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [生成器包](scaffold-package.md)与[模板快照机制](scaffold-template-snapshot.md); 档位见[能力分档](capability-tiers.md)

## 命令形态

```text
<runtime> create clis [dir] [flags]
```

- `npm create clis` / `pnpm create clis` / `bun create clis` / `bunx create-clis` 都可以 (create 约定的三种分发入口, 各自的官方文档都已核验);
- `dir` 默认是当前目录下以项目名命名的子目录; 目标目录已存在且非空就直接拒绝 (**不做覆盖**, 也没有 `--force` 逃生口: 覆盖已有目录的风险远大于那点便利)。

## 变量

生成器收集五个变量, 与快照词汇表一一对应:

| 变量     | 交互问答 / 旗标     | 默认值与校验                                         |
| -------- | ------------------- | ---------------------------------------------------- |
| 项目名   | 位置参数或 `--name` | 没有默认值; 校验 kebab-case 且目录可用               |
| scope    | `--scope`           | 默认不带 scope (裸包名)                              |
| bin 名   | `--bin`             | 默认由项目名派生 (`<name>` 的短形态); 校验命令行可用 |
| owner    | `--owner`           | 默认取 git 全局 `user.name`                          |
| 仓库地址 | `--repo`            | 默认 `https://github.com/<owner>/<name>`             |

## 档位

`--tier core|standard` (默认 `standard`)。各档含义与裁剪范围见[能力分档](capability-tiers.md)。

## 流程 (按先后顺序)

1. **收集**: 无旗标时交互问答 (readline 直问直答, 不依赖交互库, 与本仓初始化向导同风格); 有旗标时零交互; 两种方式都会先做合法性校验;
2. **复制与载体还原**: 取模板快照复制进目标目录, 并把随包的载体名 (`_gitignore` / `_npmrc`) 还原成真实名 (npm 面包机制按文件名剔除这两个真实名, 见[技术债登记](tech-debt.md) TD-05);
3. **按档裁剪**: 按档裁剪装备 (见[能力分档](capability-tiers.md));
4. **替换变量**: 把词汇表里列的每种形态都替换一遍;
5. **格式化收口**: 替换与裁剪会改变行宽与结构 (如单元素数组), 产物统一过一遍生成器内置的 `prettier` + `@trivago/prettier-plugin-sort-imports` 回到与 `.prettierrc` 对齐的稳定态 (既保障纯 Node `npx create-clis` 环境无需安装 Bun 也可收口, 又与生成物自身 `bun fmt --check` 零差异对齐, 见 [ADR 0020](../adrs/0020-bun-native-fmt-and-typecheck.md)); 此刻产物尚未安装依赖;
6. **自检**: 生成物再扫一遍, 确认变量零残留 (快照那边已经保证过模板干净, 这一步是替换完整性的第二道防线); 自检前置于收尾 (残留未清就不做 git init / 装依赖, 免坏产物被收尾动作固化);
7. **收尾**: 按旗标决定是否执行 `git init` (默认执行) 与依赖安装 (默认执行, `--no-install` 关闭);
8. **交付**: 打印 next steps (进入目录 → `bun run ci` 验证全绿 → 从生成物的 `docs/README.md` 文档总索引读起, 开始改造; 落点必须是生成物里实存的入口, 本仓的定位文档因不进模板而不可用)。

## 旗标汇总

`--name` `--scope` `--bin` `--owner` `--repo` `--tier` `--no-git` `--no-install` `--yes` (其余项取默认值、零交互; 需已通过位置参数 `[dir]` 或 `--name` 提供目标名, 且具备可从 git 全局 `user.name` 自动推导或经 `--owner` 显式传入的合规 GitHub owner)、`--lang <system|en|zh>` (单次覆盖显示语言, 另支持 `CREATE_CLIS_LANG` / `CLIS_LANG`)、`--json` (全局结构化 JSON 输出支持: 脚手架生成时须配合 `--yes` 避免交互阻塞, 成功向 stdout 输出 `{ ok: true, targetDir, tier, vocabulary, executed }`; `--version` / `--help` 与子命令均支持, 失败向 stderr 输出 `{ ok: false, error: { code, message } }` 并退非零) 与 `--version` / `-V`、`--help` / `-h`; 另提供三个子命令,

- `create-clis lang [system|en|zh] [--json]`: 独立持久化显示语言偏好至 `~/.config/create-clis/lang.json` / `%APPDATA%\create-clis\lang.json`, 默认 `system` 跟随操作系统语言;
- `create-clis update [--check] [--pm <管理器>] [--registry <url>] [--force] [--verbose] [--json]`: 支持全局安装场景自动识别安装器原地自更新 (同时接受 `--lang <system|en|zh>`);
- `create-clis uninstall [--dry-run] [--keep-config] [-y/--yes] [--pm <管理器>] [--verbose] [--json]`: 自动识别安装源彻底卸载 CLI 与配置目录 (非 TTY 或带 `--json` 执行须传 `-y` / `--yes`, 拒绝自卸载源码检出、`npx`/`bunx` 与本地项目依赖, 同时接受 `--lang <system|en|zh>`)。

经 `npm create` 调用时, 旗标要写在 `--` 后面 (`npm create clis -- --name x`), 这是 npm 生态的既有行为 (由包管理器吞掉第一道 `--`); 生成器自身同样支持 `--` 终止选项解析, 用于逃逸以 `-` 开头或与 `lang` / `update` / `uninstall` 同名的目标目录 (如 `create-clis -- update` 或 `create-clis -- uninstall`)。

## 失败处理与退出码

- `0`: 生成项目、帮助、版本或子命令执行成功;
- `1`: 参数无效 (`INVALID_ARGUMENT`)、目标目录非空拒绝 (`TARGET_REJECTED`, 尚未写入目录, 绝不谎报半成品) 或写入/收尾失败 (`SCAFFOLD_ERROR`, 已落盘半成品如实指出且不静默删除);
- `130`: 交互式提问被用户 `Ctrl+C` 或输入流 `EOF` 取消 (未生成任何文件; `--json` 下向 stderr 输出 `{ ok: false, error: { code: "CANCELLED", message } }`, 见 [ADR 0031](../adrs/0031-native-library-locale-and-sigint-contract.md))。
- 生成器自身崩溃: 与既有 CLI 包同款的崩溃诊断纪律 (stderr 打印诊断 + 非零退出码)。

## 修订记录

| 日期       | 修订                                                                                                           |
| ---------- | -------------------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 命令形态、五变量、档位、流程与失败处理                                                                   |
| 2026-10-01 | 流程补载体还原与格式化收口两步, 自检前置于收尾                                                                 |
| 2026-11-22 | 同步格式化收口与 `bun fmt --check` 对齐说明及 `update` 子命令契约                                              |
| 2026-12-03 | 旗标汇总补全 `uninstall` 子命令与全局 `--json` 输出支持, `--` 逃逸示例同步覆盖 `lang` / `update` / `uninstall` |
| 2026-12-04 | 档位收敛为 `--tier core\|standard`, 补齐 `--json` 成功载荷与退出码 `130` (`CANCELLED`) 契约                    |
