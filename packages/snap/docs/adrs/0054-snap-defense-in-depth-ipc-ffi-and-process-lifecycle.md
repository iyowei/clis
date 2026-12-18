# ADR 0054: `snap` 纵深安全、IPC/FS 隔离、有界 I/O 与长活子进程防僵尸契约

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 安全, 稳定性, FFI, IPC, 进程治理]
> **影响范围**: packages/snap

---

## 上下文与问题 (Context & Problem)

随着 `snap` 演进为包含本地 Unix Domain Socket 热待机 (`snap _warm`)、文件队列后台无损导出 (`snap _export-queue`)、Swift/ObjC/C-FFI 跨语言边界、临时文件移交 (`_pin` / 剪贴板 / 外部插件) 以及独立拉起多类子窗口 (`settings` / `history` / `_pin` / `_scroll`) 的原生系统工具, 仅靠功能单测已不足以守住系统级安全与长期运行稳定性。

在连续 17 轮红队/安全/稳定性收敛审计中, 我们逐一排查并清零了 **`24` 项真实风险 (`2 P0 + 4 P1 + 18 P2`, 最终达成连续 6 轮零缺陷收敛)**, 涵盖四类系统级攻击面与崩溃面:

1. **FFI 与 `unsafe` 边界崩溃面**: Rust panic 跨越 `extern "C"` 边界触发未定义行为 (UB)、`unsafe` 编解码/Vision/Emoji 入口隐含依赖调用方校验缓冲尺寸、后台线程调用 ObjC API 缺少 `@autoreleasepool` 导致对象泄漏、以及 `mmap` 页对齐算术溢出风险;
2. **共享 `/tmp` 与本地 IPC 提权/符号链接攻击面**: 同机多用户或恶意进程可在 `$TMPDIR` 预埋符号链接诱使 `chmod`/`write` 篡改任意文件, 或伪造非同 UID 客户端向热待机 Socket 投递请求, 或通过越界路径触发 `_pin` 误删用户文件;
3. **无界读取与恶意参数 DoS 面**: 外部插件管道、配置/历史/spool 文件或内部子命令 (`_pin`/`_scroll`) 遭遇超大流、`NaN`/`Inf` 或畸形尺寸时可能引发 OOM 崩溃或除零 panic; 安装脚本若静默跳过校验和或信任 `tar` 内符号链接亦存在供应链风险;
4. **长活进程僵尸子进程堆积面**: `_warm` / `settings` / `history` / `_export-queue` 等长活父进程在后台派生子进程后若不回收退出状态, 会持续残留 `<defunct>` 僵尸进程。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 在主进程全局设置 `SIGCHLD = SIG_IGN` 自动丢弃所有子进程退出状态]**

放弃理由: 会破坏 `src/config.rs` 外部插件执行器及其他需要同步调用 `child.wait()` / `child.wait_with_output()` 获取真实退出码的路径 (在 POSIX 下导致 `ECHILD` 错误或丢失退出状态)。必须按派生点定向回收, 不得污染全局信号表。

**[方案 B: 先 `exists`/`stat` 检查再 `chmod` 或先 `chmod` 再验证 `symlink_metadata`]**

放弃理由: 存在经典 TOCTOU 竞争窗口。攻击者可在检查与写入之间将目标替换为符号链接, 使 `chmod(0o700)` 或覆盖写作用在受害者的其他路径上; 必须严格坚持先 `symlink_metadata` + UID 校验、再 `chmod`, 并用 `O_NOFOLLOW` + `create_new(true)` + `0o600` 原子创建文件。

**[方案 C: `run_pin_window` 退出时无条件 `fs::remove_file(path)` 清理传入文件]**

放弃理由: 若用户或恶意调用方将普通图片路径传入内部 `_pin` 命令, 无条件删除会直接毁坏用户原图; 必须经 `is_internal_pin_handoff_file` 严格限定仅清理位于规范 `temp_dir()` 下且具备 `snap-pin-` 前缀的非符号链接常规移交文件。

**[方案 D: `packages/snap/scripts/install-snap.sh` 在缺失 `.sha256` 文件时静默告警放行]**

放弃理由: 静默降级等同于关闭完整性校验, 在网络劫持或镜像损坏场景下失去防线; 必须强制校验 `.sha256` 并结合参数正则白名单与解压后非符号链接常规文件校验。

## 决策与理由 (Decision & Why)

正式确立覆盖全仓 `packages/snap` 的**四大纵深防御工程契约**, 任何新功能与重构不得回退:

1. **FFI 与 `unsafe` 边界自包含守卫**:
   - **4/4 `extern "C"` 回调全量 `catch_unwind(AssertUnwindSafe(...))`**: 覆盖 `settings_macos.rs`、`export_queue.rs` 等全部 C-FFI 入口, 确保任何 Rust panic 均在语言边界内安全截断, 零跨 ABI UB;
   - **自包含长度与边界校验**: `encode_avif_preset` (`src/export.rs`)、`perform_vision_text_observations` (`src/ocr.rs`) 与 `rasterize_emoji_pixmap` (`src/render/emoji.rs`) 在进入 `unsafe` 前独立校验非零尺寸、乘法溢出与像素缓冲下界, 不信任调用方前置假设;
   - **线程级内存与算术安全**: 后台线程入口 (`copy_image_to_clipboard_macos`、`rasterize_emoji_pixmap`) 显式包裹 `objc2::rc::autoreleasepool`; `MmapU32Buffer` / `MmapU8Buffer` (`src/render/metal.rs`) 统一经 `checked_next_multiple_of` 防页对齐溢出。
2. **本地 IPC 与文件系统强隔离**:
   - **目录与文件权限铁律**: 所有私有运行态目录与临时文件 (`config.rs`、`export_queue.rs`、`overlay.rs`、`pal/macos.rs`、`pin_macos.rs`、`warm.rs`) 严格执行 `0o700`/`0o600`, 且**必须先以 `symlink_metadata` 校验 `!is_symlink() && is_dir() && uid == geteuid()` 再执行 `set_permissions(0o700)`**; 文件写入强制 `OpenOptions::new().write(true).create_new(true)` + `O_NOFOLLOW` + `0o600`;
   - **同 UID Socket 鉴权与规范目录约束**: `warm.rs` 在 Unix Socket 接入侧通过 `libc::getpeereid` 拒绝一切非当前 `euid` 连接; `export_queue.rs` 对 spool / 缩略图执行规范路径边界收敛、孤儿 spool 清理与缺失缩略图优雅降级; `pin.rs` 通过 `is_internal_pin_handoff_file` 限定仅删除规范临时目录下的内部移交文件。
3. **全路径有界 I/O 与输入防注入校验**:
   - **4/4 `BufReader` 管道设硬上限**: 全部 IPC / 插件 / 子进程流读取分别限定在 `16 KiB` / `1 KiB` / `64 KiB` 上限 (`take(...)`), 消除无换行符恶意流引发的内存耗尽;
   - **文件读取上限**: 配置/清单/历史/语言文件统一走 `read_bounded_utf8_file` (`2 MiB` 上限, `src/config.rs` / `src/i18n.rs`), spool 与 pin 像素移交文件设定 `256 MiB` 硬顶;
   - **CLI 与安装脚本边界**: `_pin` / `_scroll` 参数经 `parse_finite_f64` 与 `parse_bounded_dim` (`w/h in (0, 32_768]`, `scale in (0, 16]`, `src/cli.rs`) 拦截 `NaN`/`Inf`/越界尺寸; `packages/snap/scripts/install-snap.sh` 实施 `--version`/`--repo` 严格正则白名单、强制 `.sha256` 校验与 `tar` 解压后非符号链接常规二进制校验。
4. **长活进程定向子进程回收 (`reap_detached_child`)**:
   - 为全部 **7 处**来自 `_warm`、`settings`、`history` 与 `_export-queue` 等长活父进程的后台派生子进程统一接入轻量 `reap_detached_child` 回收线程, 在不触碰全局 `SIGCHLD`、不影响同步 `child.wait()` 的前提下, 确保任意短命或异常退出的派生子进程 100% 零 `<defunct>` 僵尸残留。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **系统级风险清零并可回归锁死**: 17 轮审计累计闭环 `2 P0 + 4 P1 + 18 P2` 缺陷, 且每一项安全/稳定性不变量均沉淀为自动化单测或静态门禁, 防止后续演进回退;
- **长活进程长期零僵尸、零句柄泄漏**: `_warm` 与 `_export-queue` 可在日常高频使用中稳定驻留至 TTL 结束而零 `<defunct>` 残留与零临时目录污染;
- **跨平台安全语义一致**: Unix 专属权限与 `O_NOFOLLOW` / `getpeereid` 约束通过 `#[cfg(unix)]` 严格隔离, Windows 构建与单测保持 100% 洁净通过。

**代价与风险**

- **每次临时文件/配置读取需复用既有私有原语**: 维护者新增 I/O 或 IPC 入口时不得退回裸 `fs::write` / `fs::read_to_string` / `BufReader::read_line`, 必须复用 `ensure_private_dir`、`write_private_atomic`、`read_bounded_utf8_file` 与 `reap_detached_child`;
- **安装脚本不再兼容缺失 `.sha256` 的手工非标发布包**: 属于刻意收紧的安全基线, 与 `packages/snap/scripts/package-macos.sh` 强制生成 `.sha256` 与 `SHA256SUMS` 完全配套。

## 验证方式与关联引用 (Validation & References)

- 5 大防御边界、源码符号锚点与回归测试矩阵见 [性能、内存稳态与安全加固设计 §3](../designs/performance-and-stability-hardening.md);
- 关联决策: [ADR 0050](0050-snap-warm-standby-export-queue-and-native-ui.md) / [ADR 0051](0051-snap-rust-core-native-shell-and-c-abi-boundary.md) / [ADR 0053](0053-snap-mmap-pixel-buffers-and-incremental-120hz-pipeline.md) / [ADR 0052 (`taut`)](../../../taut/docs/adrs/0052-taut-third-party-first-checkup-cli.md);
- 自动化校验: `bun scripts/lint-rust.ts --check` (`162/162` Rust 单测全绿, 含 `encode_avif_preset_rejects_zero_short_and_overflow_buffers`、`reap_detached_child_reaps_short_lived_process_without_zombie`、`is_internal_pin_handoff_file` 与有界读取/越界尺寸单测)、`packages/snap/scripts/verify-release.sh` 全绿、以及 `taut` 3 包 (`packages/snap`、`packages/taut`、`packages/taut-cli`) `0` findings 通过。
