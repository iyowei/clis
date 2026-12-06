# ADR 0026: `@iyowei/fan` 采用纯 C Universal Mach-O 原生助手取代 `/usr/bin/python3`

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-03
> **决策者**: 沈委
> **标签**: [架构, 安全, 分发]
> **影响范围**: [packages/fan, packages/fan-cli]

## 上下文与问题 (Context & Problem)

`@iyowei/fan` 早期通过调用 macOS `/usr/bin/python3` 与 `ctypes` 访问 `IOKit` (`AppleSMC` / `IOPMrootDomain` / `IOHIDEventSystemClient`) 及托管常驻 `LaunchDaemon` (`fan-daemon.py`)。该方案在开发机上可用, 但在普通用户真机上暴露三项结构性问题:

1. **全新 macOS 缺少真实 Python 3**: macOS 12.3+ 移除系统内置 Python, `/usr/bin/python3` 仅是未装 Xcode Command Line Tools (CLT) 时的占位桩, 首次运行 `fan` 会弹窗引导下载数百 MB 的 CLT;
2. **冷启动与常驻开销**: 每次只读状态或 IPC 通信都须冷启动 Python 解释器加载 `ctypes`, 且常驻 root 守护占用 Python 进程内存与解释器攻击面;
3. **双运行时与零依赖约束**: `@iyowei/fan` 与 `@iyowei/fan-cli` 承诺同时支持 Bun 与 Node.js (`>= 22.18.0`) 且零第三方 npm 运行时依赖, 不能退回仅限 Bun 的 `bun:ffi` 或引入 `node-gyp` / N-API 重型编译链。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 B: 仅在 Bun 下走 `bun:ffi` + Node 回退 `/usr/bin/python3`]**

放弃理由: 违反 [ADR 0006](../../../../docs/adrs/0006-dual-runtime-bun-first.md) 的双运行时行为一致纪律, 维护两套 IOKit 绑定与两套守护实现, 且 Node 用户仍被 Xcode CLT 拦门。

**[方案 C: 使用 `node-addon-api` + `prebuildify` 分发 N-API 原生扩展]**

放弃理由: 引入第三方运行时加载器依赖, 且 `LaunchDaemon` 仍需独立系统进程承载 `CFRunLoop` 电源监听与本地 Unix Domain Socket 服务端, N-API 无法独立运行于 `launchd` 下。

**[方案 D: 在 CI `release.yml` 临时编译并改写根工作流]**

放弃理由: `create-clis` 将 `.github/workflows/{ci,release}.yml` 纳入脚手架模板快照并禁止泄露特定业务包词条; 改为在包内签入 C 源码与确定性 Universal Mach-O 产物并辅以跨平台 SHA-256 防漂移校验, 可保持根工作流与脚手架零侵入。

## 决策与理由 (Decision & Why)

1. **纯 C11 Universal Mach-O 助手 (`fan-helper`, `arm64 + x86_64`)**:
   - 在 `packages/fan/native/` 以零第三方依赖 C11 实现 6 个内聚模块 (`json_mini`、`smc`、`state_fs`、`thermal`、`ipc`、`daemon`) 与 `main.c`, 仅链接 macOS 系统 `IOKit.framework`、`CoreFoundation.framework` 与 `libpthread`;
   - 经 `packages/fan/scripts/build-native.ts` 以 `-std=c11 -O2 -Wall -Wextra -Werror -mmacosx-version-min=12.0 -arch arm64 -arch x86_64` 编译并 `strip -x`, 产出 Universal 二进制 `packages/fan/native/bin/fan-helper` (初版约 220 KB, 最新实测见文末演进注记), 同目录记录源码与产物 SHA-256 清单 `fan-helper.meta.json`;
   - `packages/fan/scripts/build.ts` 与 `packages/fan-cli/scripts/sync-assets.ts` 在构建期跨平台校验 SHA-256 一致性 (防修改 C 源码漏重编) 并拷贝至各自 `assets/bin/fan-helper` (`0755`) 随 npm tarball 离线分发; 运行期由 `resolveNativeHelperPath()` 按 `import.meta.url` 向上解析 (不读不受信任环境变量, 封闭 `sudo` 边界)。
2. **协议与存量守护零停机无损迁移**:
   - 保持 `state.json` (`v1`) 与本地 Unix Domain Socket IPC (`v=1`, `root:admin 0660`, `getpeereid` 双向验真, 16 KiB 限额, 2.0s 防 Slowloris 截止时间) 线协议 100% 向后兼容;
   - `LaunchDaemon` 路径升级为 `/Library/Application Support/iyowei-fan/fan-helper` (`0555`, `root:wheel`), plist 直接以 `[fan-helper, 'daemon', '--state', ..., '--socket', ...]` 启动;
   - `getPersistDaemonStatus()` 兼容识别旧版 `fan-daemon.py` 安装态, `ensurePersistDaemon()` 在检测到二进制/plist 不一致或存在遗留 `fan-daemon.py` 时自动触发 `install-daemon` 原子部署 `fan-helper`、清理 `fan-daemon.py` 并重载 `com.iyowei.fan` (`action: 'updated'`);
   - 存量用户执行 `fan update` 时, 旧版 CLI 的 `syncInstalledDaemonAfterUpdate` 拉起刚装好的新版 `fan persist sync --json` 自动完成切换; 即便用户走 `brew upgrade` / `npm i -g` 或跳过当次 `sudo`, 新版 C IPC 客户端仍可直连运行中的旧守护, 下次持久化调速或 `fan persist sync` 自动收口。
3. **测试与质量门禁**:
   - 跨平台 (Linux / Windows / macOS) 均校验 `verifyNativeHelperIntegrity()` 与 TS 传输/状态/守护/IPC 契约;
   - macOS 上以 `-DFAN_TEST_BUILD -Wall -Wextra -Werror` 编译独立测试驱动 `native/tests/test_harness.c` (生产二进制零测试桩), 完整回归 5 代 SMC 协议矩阵 (M5 `F*md` / M1-M2 `F*Md` / M3-M4 `Ftst` / Intel `FS! ` + `fpe2` / 无风扇 Air)、电源状态机 (USB-C FullWake / DarkWake / 合盖 / SIGTERM)、`floor` 与持久化 `auto` 线性积极散热温控闭环 (含 `Tf06` 免疫、可配置 `boostTempC` / `boostFullTempC`、3°C 滞回释放与 4 次失温 fail-safe) 及 28 类 IPC 对抗攻击 (`ipc-security.test.ts` 17 类 + `ipc-boost.test.ts` 11 类) 与 EPIPE 场景。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **彻底移除 Python 与 Xcode CLT 门槛**: 全新开箱的 Apple Silicon / Intel Mac 安装 `fan` 后零额外弹窗立即可用;
- **性能与体积双优**: `fan status` 跳过 Python 冷启动耗时显著下降, 初版迁移后 `@iyowei/fan` JS 产物由约 130 KB 缩减至约 52 KB, 原生双架构助手仅约 220 KB (后续演进后的最新实测见文末注记);
- **双运行时与分发通道零侵入**: Bun / Node、`npm` / `bun` / Homebrew / `install.sh` / `fan update` 全部透明兼容, `create-clis` 脚手架与根 CI/Release 工作流零污染。

**代价与风险**

- **修改 C 源码需在 macOS 重编**: 改动 `packages/fan/native/*.{c,h}` 后必须在 macOS 运行 `bun packages/fan/scripts/build-native.ts` 刷新二进制与 `fan-helper.meta.json`, 否则任意平台构建与测试立即在 `verifyNativeHelperIntegrity()` 亮红灯阻断漂移;
- **仓库包含预编译 Universal 二进制 (初版约 220 KB, 最新见文末注记)**: 通过 `fan-helper.meta.json` 源码/产物双摘要与 macOS CI 即时 `-Werror` 编译验真, 保证可审计、可复现。

## 验证方式与关联引用 (Validation & References)

- `@iyowei/fan` 产品设计见 [API 面与 SMC 传输契约](../designs/fan-api.md), 入口见 [fan 文档索引](../README.md);
- 双运行时纪律见 [ADR 0006](../../../../docs/adrs/0006-dual-runtime-bun-first.md), 仓级 ADR 总索引见 [docs/adrs/README.md](../../../../docs/adrs/README.md);
- `packages/fan/scripts/build-native.ts`、`packages/fan/src/native-helper.ts`、`packages/fan/src/smc-apple.test.ts`、`packages/fan/src/daemon.test.ts`、`packages/fan/src/daemon-thermal.test.ts`、`packages/fan/src/thermal.test.ts`、`packages/fan/src/ipc-security.test.ts`、`packages/fan/src/ipc-boost.test.ts` 完整覆盖编译、完整性、积极散热与真机回归。

## 演进注记 (2026-12-04 ~ 2026-12-06)

- **签名、静态分析与加固**: `build-native.ts` 在 `strip -x` 后追加双架构 ad-hoc `codesign --force --sign -` 与 `codesign --verify --strict`; 原生 C 源码接入 `bun run lint:c` (`clang --analyze`) 与 `bun run format-check:c` (`clang-format`), CI 闸门 `lint:c` (`scripts/ci.ts`) 经 `lint-native-c.ts --check` 合并核验两者 (见 [ADR 0030](../../../../docs/adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md)), 同步修复 IPC 套接字 NUL 字节注入、信号处理器异步安全 (`self-pipe` 唤醒 `CFRunLoop`) 与 `thermal.c` / `daemon.c` 十六进制风扇键索引 (`F%X*`, 与 `smc.c` 对齐支持 `> 9` 槽位)。
- **零停机升级与线性退避重试**: `ensurePersistDaemon()` 在需提权升级前经 `onBeforeElevate` 提前告知用户; `cmd_install_daemon` 先 `launchctl bootout` 并轮询 `launchctl print` 等待旧进程退场, 再写新 plist 并以 `launchctl enable` + 最多 6 次**线性退避** (`0.2 * (attempt + 1)` 秒, `state_fs.c`) 重试 `launchctl bootstrap` (应对错误码 5 瞬态 EIO), 失败自动回滚并重新拉起旧 plist, 仅成功后才删除旧版 `fan-daemon.py`; 预同步失败时若既有 IPC 守护仍可用, 则放行当次写入并在面板底部给出 `DAEMON_SYNC_FAILED` 温和提示 (无可用 IPC 时若遇 `PERMISSION_DENIED` 则在改硬件前直接抛错, 其余错误则在直连写硬件并落盘后抛 `FanError`)。
- **ASan/UBSan 溯源验真与最新实测体积**: macOS 测试改用 `-fsanitize=address,undefined -fno-omit-frame-pointer` 编译 `test_harness.c`, 并另行全量编译含 `main.c` 在内的生产源码运行 `self-test` 溯源验真。2026-12-06 收敛持久化 `auto` / `floor` 线性积极散热曲线 (默认 `45°C -> 63°C`) 并支持可配置双阈值 `boostTempC` / `boostFullTempC` 后, 实测当前 `@iyowei/fan` `dist/index.js` 为 `99,807` 字节 (`97.5 KiB` / `99.8 KB`, 含原生双语与温控模块), ad-hoc 签名后的 Universal `fan-helper` 体积为 `292,048` 字节 (`285.2 KiB`)。
- **刻意不做的安全剧场与演进边界**:
  - 不在同目录 JS 中硬编码 `fan-helper` SHA-256 来冒充防同 UID 本地提权 (同 UID 攻击者若能改 `assets/bin/fan-helper`, 同样能改同目录 `dist/cli.js` 删掉校验); 当前维持 ad-hoc 验签 + CI 全量重编溯源验真, 后续若面向高信任外部用户大规模分发再引入 Apple Developer ID 签名与公证;
  - `ipc.c` 服务端维持单连接顺序 `accept` + 2.0s 截止时间循环, 刻意不提前引入 `kqueue`/`poll` 复杂度, 触发重审阈值登记于 [技术债登记](../../../../docs/designs/tech-debt.md) `TD-10`。
- **平台发版与拒装**: `@iyowei/fan` 与 `@iyowei/fan-cli` 随后声明 `"os": ["darwin"]` 并纳入 `smoke:install` 反向拒装验真, 见 [ADR 0032](../../../../docs/adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md)。
