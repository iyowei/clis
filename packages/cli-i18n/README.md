# `@iyowei/cli-i18n`

> 仓内共享私有库 (`"private": true`, `"clisRole": "shared-lib"`), 零第三方运行时依赖, 为 `clis` 集合内全部 CLI 工具提供统一的操作系统语言探测、按工具独立持久化的语言偏好 (`system | en | zh`)、`lang` 子命令、`--lang` 旗标解析与中英混排终端列宽计算。

## 核心设计

1. **按工具独立持久化 (默认 `system`)**:
   - 每个 CLI 工具独立维护自己的语言偏好文件: POSIX 为 `~/.config/<tool>/lang.json`, Windows 为 `%APPDATA%\<tool>\lang.json`;
   - 默认值为 `"system"`, 互不干扰; 当某个工具显式设为 `"en"` 时, 即使宿主机操作系统语言为中文, 该工具也固定以英文展示。
2. **四层确定性优先级**:
   - `--lang <system|en|zh>` (单次命令行旗标) > `<TOOL>_LANG` (工具专属环境变量, 如 `FAN_LANG` / `WAKE_LANG` / `SWEEP_LANG` / `CODD_LANG` / `CREATE_CLIS_LANG`) > `CLIS_LANG` (全集合环境变量兜底) > `lang.json` 落盘配置 (缺省 `"system"`)。
3. **原生操作系统界面语言识别 (`system`)**:
   - **macOS**: 由 `src/bplist.ts` 直接零子进程解析 `~/Library/Preferences/.GlobalPreferences.plist` (`bplist00` 二进制格式与 XML 双格式) 中的 `AppleLanguages` / `AppleLocale`, 避免被终端常见的默认 `LANG=en_US.UTF-8` 误判; 仅当 plist 不可读且允许子进程时回退 `/usr/bin/defaults read -g AppleLanguages`;
   - **Windows**: 读取注册表 `HKCU\Control Panel\Desktop\PreferredUILanguages` / `MuiCached\MachinePreferredUILanguages` / `International\LocaleName`, 依次回退环境变量与 `Intl`;
   - **Linux**: 按 `LC_ALL` > `LC_MESSAGES` > `LANG` > `LANGUAGE` 读取, 遇 `C` / `C.UTF-8` / `POSIX` 时回退读取 `/etc/locale.conf` 或 `/etc/default/locale`。
4. **测试宿主确定性隔离 (`test-preload.ts`)**:
   - 仓根 `bunfig.toml` 在 `[test]` 阶段预加载 `packages/cli-i18n/test-preload.ts`, 在用例未显式覆写时将 `CLIS_TEST_OS_LOCALE` 固定为 `zh-CN` 并记录真实宿主机 `HOME` 到 `CLIS_TEST_REAL_HOME`, 防止开发者本机的 `~/.config/<tool>/lang.json` 或 macOS 界面语言污染未隔离 `HOME` 的直接 `bun test` 单测调用 (显式传入临时 `HOME` / `homedir` 或覆写 `CLIS_TEST_OS_LOCALE` 的用例照常生效)。

## 公开导出 (`src/index.ts`)

顶层入口共暴露 29 项导出 (19 个值 + 10 个类型; `detectSystemLocale`、`classifyLocaleTag`、`readPersistedLang`、`defaultToolLangEnvVar`、`HELP_RULE_WIDTH`、`paintHelp` 等内部辅助函数留在对应子模块内, 不从顶层 barrel 泄漏):

- **语言解析、入口判定与偏好写入 (`src/detect.ts` / `src/resolve.ts` / `src/safe-fs.ts`)**:
  - `parseLangPreference`、`resolveCliLocale`、`stripLangArgs`、`t`、`resolveSafeHomeDir`、`resolveLangConfigPath`、`writePersistedLang`、`isCliEntry`;
  - 帮助排版与列宽辅助: `alignHelpRow`、`computeHelpDescColumn`、`displayWidth`、`padEndDisplay`、`padStartDisplay`。
- **`lang` 子命令 (`src/lang-command.ts`)**:
  - `runLangCommand`、`formatLangHelp`。
- **帮助视觉原语 (`src/help-primitives.ts`)**:
  - `HELP_BAR_BLOCK`、`HELP_RULE`、`createHelpStyles`、`formatExitAndDocsSection` (单源统一全仓 CLI 帮助页标题徽标、76 列分割线、配色与「退出码 / 文档」尾段)。
- **类型导出 (`src/types.ts` 等)**:
  - `Locale`、`LangPreference`、`LangSource`、`DetectedSystemLocale`、`DetectSystemLocaleOptions`、`ResolveLocaleOptions`、`ResolvedLocale`、`StripLangResult`、`LangCommandOptions`、`HelpStyles`。
