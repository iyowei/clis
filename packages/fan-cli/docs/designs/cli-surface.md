# `fan` CLI 命令面与输出契约

> 文档类型: CLI 薄壳包契约
> 所属包: `@iyowei/fan-cli` (见[CLI 包文档入口](../README.md))

## 1. 命令面

- `fan` / `fan status`: 读取并展示所有风扇的当前转速、目标转速、区间与模式 (`auto` / `manual`), 若硬件可读核心温度则在页眉展示; 页脚按已存预设展示摘要与生效积极散热曲线 (尚无持久化预设时直接展示当前默认或自定义曲线 `45°C->63°C`, 纯 `--fixed` 与纯 `max` 除外); 只要风扇处于旋转状态 (`Math.round(actualRpm) > 0`, 含 `0.0%` 最低起转或 `1.2%` 低速区间), 进度条至少点亮 `1` 格, 仅 `0 RPM` 静止态显示全暗 `0` 格。
- `fan set <speed>`: 设定全部风扇或 `--fan <index>` 指定风扇的转速下限 (支持绝对 RPM 如 `3000` / `3000rpm` 或百分比如 `60%`, 注: `0%` 映射最低起转 RPM), **默认持久化记住并作为保底下限** (低温稳守设定阈值, 芯片超过积极散热起始阈值时后台守护沿线性曲线加速至满速温度, 默认 `45°C -> 63°C`, 可经 `fan boost` 修改, 降温回落; 传 `--fixed` 则锁定恒定转速), 同时自动确保内置守护服务就绪 (接管无外接屏合盖/睡眠停转与开盖/重启恢复)。
- `fan max`: 将目标风扇切为手动模式并设为各自最大转速 (`maxRpm`), 默认自动记住并确保后台守护就绪。
- `fan min`: 将目标风扇设为各自最小起转下限 (`minRpm`, 保持最低转速运转而不会停转; 停转恢复请用 `fan auto`; 默认保底下限并随超阈值升温自动提速, 传 `--fixed` 锁定最低转速), 默认自动记住并确保后台守护就绪。
- `fan auto`: 将目标风扇设为自动温控并持久化写入 `auto`、同步后台守护: 低温空闲交还 macOS 原生自动温控 (可降至 `0 RPM` 停转; 按代际重置 `F{i}md` / `F{i}Md` + `Ftst` 或 `FS! `), 核心超过积极散热起始温度 (默认 `45°C -> 63°C` 满速偏积极, `fan boost` 可调) 时立即沿线性曲线积极提速散热, 降温至 `起始温度 - 3°C` 后释放回原生自动温控 (传 `--once` 仅本次交还 macOS 原生自动温控、不触发积极散热也不修改预设)。
- `fan boost [start [full]|start..full|default]`: 无参只读查看当前温区、散热曲线、可调范围、作用范围与已存预设 (免 `sudo`, 提示默认策略偏积极并给出 `fan boost 55 80` 调温和示例); 单传起始温度 (可调范围 `30–85°C`, 如 `50` / `50.5°C` / `50c`) 仅改 `boostTempC` 并保留既有满速温度 (若与当前满速间隔不足 `5°C` 则前置报错并提示双传命令), 双传或区间格式 (`55 80` / `55..80`, 满速温度可调范围 `35–95°C` 且间隔 `>= 5°C`) 同时写入 `state.json` `boostTempC` 与 `boostFullTempC`, 传入 `default` / `reset` 时同时移除两字段回落系统默认 `45°C -> 63°C`, 并在变更时自动同步守护、按当前核心温度即时重评估托管风扇。
- `fan apply`: 立即读取 `/Library/Application Support/iyowei-fan/state.json` 并应用至全部对应风扇。
- `fan persist [status|install|sync|uninstall]`: 查看、安装、按需幂等同步或卸载系统级 `LaunchDaemon` (`com.iyowei.fan`), 负责开机/唤醒恢复、合盖/睡眠自动停转与受控本地 Unix Socket IPC (`/Library/Application Support/iyowei-fan/fan.sock`, 守护就绪后日常调速免重复 `sudo`; `fan persist --help` 附带完整系统路径与卸载清理流程)。
- `fan lang [system|en|zh]`: 查看或独立持久化 `fan` 的显示语言偏好 (`~/.config/fan/lang.json`, 默认 `system` 自动探测 macOS 系统首选语言; 支持前置与后置 `--lang` 及 `--json`)。
- `fan update`: 委托 `@iyowei/cli-updater` 执行跨包管理器自更新 (支持 `--check`、`--force`、`--pm <bun|npm|pnpm|yarn|volta>`、`--registry <url>`、`--verbose` 及前置或后置 `--lang` / `--json` / `-h`; 真实升级完成后自动清理遗留源码软链, 且在 macOS 已装守护时自动按需同步原生 `LaunchDaemon` 守护 (`fan-helper`) 与 `plist`)。
- `fan uninstall`: 委托 `@iyowei/cli-updater` 通用自卸载引擎, 通过 `fan-cli` 自有声明式钩子默认彻底卸载 `com.iyowei.fan` 守护并恢复系统自动温控、清理 `/Library/Application Support/iyowei-fan`、卸载 CLI 本体 (Homebrew / 一键脚本 / 各包管理器) 与 `~/.config/fan`; 支持 `--dry-run`、`--keep-daemon`、`--keep-config`、`-y/--yes`、`--pm`、`--verbose`、`--lang`、`--json`。

## 2. 选项

- `--fan <index>`: 仅作用于指定编号的风扇 (`status` / `set` / `max` / `min` / `auto`)。
- `--fixed`: 仅用于 `set` / `min`, 将转速锁死在指定值而不随芯片升温自动提速 (默认不传时作为保底下限)。
- `--once`, `--no-save`: 仅用于 `set` / `max` / `min` / `auto`, 仅本次生效, 不写入持久化文件也不触发积极散热 (手动指令临时固定转速, `auto` 临时交还 macOS 原生自动温控)。
- `--json`: 全局输出结构化 JSON (`status`/`apply` 与写操作 `set`/`max`/`min`/`auto`/`boost <range|default>` 输出 `FanStatusReport` (`hotspotTempC` / `persisted`, 其中 `set`/`max`/`min`/`auto`/`boost <range|default>` 另附 `didPersist` 及可选 `daemonAction` / `daemonMigratedFromLegacy`), 无参 `boost --json` 输出 `{ boostTempC, defaultBoostTempC, isDefault, minTempC, maxTempC, fullTempC, defaultFullTempC, minFullTempC, maxFullTempC, minSpanC, autoReleaseTempC, hotspotTempC?, persisted, fans, warnings }`, `persist` 输出 `PersistDaemonStatus` (`running` / `socketPath` / `ipcReady` / `state` / 可选 `stateError`, 其中 `persist sync --json` 额外附带 `action: "installed" | "updated" | "unchanged"`), `lang`/`update`/`uninstall`/`-V`/`--help` 返回 `{ ok: true, ... }` 且 `update --json` 在触发守护同步时附加 `daemonSync: { attempted, ok, action?, warning? }`, `-w` 输出带 `timestamp` 的 NDJSON 流, 失败统一向 `stderr` 输出 `{ ok: false, error: { code, message, hint? } }`)。
- `-w, --watch [sec]`: 仅用于 `status`, 按指定秒数 (支持 `0.1–3600` 秒如 `1` 或 `1s`, 默认 `1`) 持续刷新输出 (交互 TTY 原地重绘状态面板并在 `< 1s` 间隔展示十分之一秒, `Ctrl+C` 退出时移除实时底栏定格洁净末帧并恢复光标; 非 TTY 或 `TERM=dumb` 降级为单行流式采样, 配合 `--json` 输出逐行 NDJSON)。
- `--lang <system|en|zh>`: 单次覆盖显示语言 (支持在 `lang` / `update` / `uninstall` 前置或后置传递; 优先级: `--lang` > `FAN_LANG` > `CLIS_LANG` > `~/.config/fan/lang.json` > 系统语言)。
- `--`: 标准 POSIX 选项结束符, 其后 token 按位置参数解析。
- `-V, --version` / `-h, --help`: 输出版本号、全局总帮助或全部子命令专项帮助 (`fan <子命令> --help`)。

## 3. 退出码与渲染降级

- 退出码 `0`: 正常完成 (含 `--version`、`--help`、`boost`、`persist`、`apply`、`lang`、`update`、`uninstall`、正常读写控制, 以及 `status -w` 实时监控收到 `SIGINT` / `SIGPIPE` / 管道关闭正常停流、实时转速爬升追踪收到 `SIGINT` 跳过等待, 见 [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md); 交互 TTY 下 `status -w` 另在 `SIGTERM` / `SIGHUP` / 进程退出前尽力恢复隐藏光标并保留原信号终止语义)。
- 退出码 `1`: 参数校验失败、平台不支持、SMC/守护操作异常或 `sudo` 提权失败。
- 当 `NO_COLOR` 为非空串、`TERM=dumb` 或输出流非 TTY 时, 自动关闭 ANSI 着色 (`liveSettle` 实时转速爬升追踪同步关闭); 仅当 `TERM=dumb` 或输出流非 TTY 时, `status -w` 原地重绘才会降级为无 ANSI 单行流式输出 (交互 TTY 下设 `NO_COLOR` 仍保留无色原地重绘)。
