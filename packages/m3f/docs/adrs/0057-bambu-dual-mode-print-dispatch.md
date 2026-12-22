# ADR 0057: 双模式零 Bambu Studio 打印直发 (`--mode lan` 纯 Rust 直连与 `--mode connect` 轻量移交)

- 状态: 已接受
- 日期: 2026-12-22
- 相关记录: [ADR 0041](../../../../docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md), [ADR 0042](../../../../docs/adrs/0042-rust-workspace-and-native-cli-ecosystem.md), [ADR 0055](0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md), [ADR 0056](0056-headless-linux-slicer-container-backend.md)

## 1. 背景

在 [ADR 0055](0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md) 与 [ADR 0056](0056-headless-linux-slicer-container-backend.md) 落地后, `m3f` 已实现「建模/3MF → 体检 → 无头切片」全程零桌面弹窗与零 `BambuStudio.app` 依赖. 若最后一步「发往打印机开打」仍需手动打开桌面版 Bambu Studio 导入并点击打印, 整个闭环仍会被迫拉起完整 GUI.

同时, 实际用户分为两类互斥的网络部署形态:

1. **局域网直连用户 (LAN Only + Developer Mode)**: 希望终端一条命令将 `.step`/`.bambu.3mf`/`.gcode.3mf` 审计、无头切片并直接发给 Bambu 打印机 (如 P2S) 开打, 并在终端实时观察喷嘴/热床/AMS/进度遥测, 全程零云端、零外部运行时;
2. **保留云端与 Bambu Handy 手机端用户**: 不愿开启 LAN Only 模式 (因为开启后会断开 Bambu Cloud 与手机端 Bambu Handy 远程监控), 但同样不想打开笨重的桌面版 Bambu Studio, 仅希望将已完成体检与无头切片的 `.gcode.3mf` 直接移交官方轻量签名通道发往打印机.

## 2. 备选方案分析

### 2.1 动态加载 Bambu 闭源网络插件 `libbambu_networking.dylib` (否决)

- 社区工具 (如 `bambu-headless`) 通过 `dlopen` 挂载 Bambu Studio 内置闭源动态库绕过云端签名协议;
- 该路线直接破坏 `m3f` 的 `#![forbid(unsafe_code)]` 与「0 第三方非系统动态库」铁律 ([ADR 0055](0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)), 且强依赖宿主机安装特定版本的桌面版 Bambu Studio 并随时可能因 ABI 变更崩溃.

### 2.2 仅支持 LAN Only 单一路径 (不够完备)

- 仅实现 LAN 直连虽能满足自动化产线与内网场景, 但会迫使保留 Bambu Cloud / Bambu Handy 手机监控的日常用户仍需打开 Bambu Studio 导入 `.gcode.3mf`.

## 3. 决策

在 `m3f` 中实现 **双模式并存的零 Bambu Studio 打印直发闭环 (`--mode lan` 与 `--mode connect`)**, 并提供 `m3f lan`、`m3f send`、`m3f print` 与 `m3f watch` 四个纯 Rust 子命令 (`src/lan/`):

### 3.1 `--mode lan` (默认): 100% 纯 Rust 局域网直连 (FTPS 990 + MQTTS 8883)

1. **零新增依赖、零 `unsafe`、零非系统动态库**:
   - 复用 `m3f` 既有 `rustls` + `ring` + `serde_json` + `sha2` 栈, 在 `src/lan/{tls,ftps,mqtts,dispatch,mod}.rs` 中纯 Rust 实现隐式 TLS FTPS (端口 `990`) 与 MQTT 3.1.1 over TLS (端口 `8883`), 保持 `#![forbid(unsafe_code)]` 且未引入任何新第三方 crate 或动态库;
   - **FTPS 安全硬化 (`src/lan/ftps.rs`)**: 支持打印机自签名证书校验与可选 SHA-256 指纹固定 (`cert_sha256` / `M3F_PRINTER_CERT_SHA256`), 配置 32 槽位 TLS 会话复用缓存满足打印机 `vsftpd` `require_ssl_reuse=YES` 要求, 并强制忽略 `PASV` 响应中的远端 IP (始终连回已验证的打印机 IP + `PASV` 端口) 以杜绝 FTP bounce / SSRF 攻击.
   - **MQTTS 遥测与下发 (`src/lan/mqtts.rs`)**: 自动连接 `bblp` / `access_code`, 订阅 `device/<serial>/report`, 发送 `pushing.pushall` 读取实时温度、任务状态与 AMS 全部料盘 (`ams.ams[].tray[]` + `vt_tray`), 下发 `print.project_file` (`ftp:///<remote_name>`, `plate_N.gcode`, `ams_mapping`, `bed_levelling`, `flow_cali`, `timelapse`, `use_ams`).
2. **硬安全联锁 (Fail-Closed)**:
   - **审计联锁**: 默认拒发未通过 `m3f audit` 静态体检 (及显式要求时的 Stage-2 体检) 的 3MF, 抛出明确错误码 `AUDIT_INTERLOCK_BLOCKED`; 仅在用户显式传 `--skip-audit` (仅限已人工验签的 `.gcode.3mf`) 时跳过;
   - **实盘 AMS 材质与颜色联锁**: 在下发 `project_file` 前实时拉取打印机 AMS / 外挂料盘 (`vt_tray`) 状态并与待打 3MF 期望耗材类型 (含 `<object>` 与 `<part>` 级挤出机映射) 交叉核对 (材质精确匹配优先 + 最接近 RGB 槽位按 0 基项目槽位索引生成 `ams_mapping`, 未用槽位填 `-1`); 若打印机处于 `RUNNING`/`PREPARE` (`PRINTER_BUSY`) 或任一所需材质未就位且未显式传入 `--ams-mapping` / `--force-ams`, 则严格阻断下发 (`AMS_MISMATCH_BLOCKED`), 防止错料或顶撞在打任务;
   - **长耗时切片防断连**: 完成前置 AMS 校核后立即优雅断开首条 MQTTS 探测连接, 待无头切片与 FTPS 990 上传完成后再建新 MQTTS 连接下发 `project_file`, 彻底规避 Rosetta 无头切片超过 Mosquitto `1.5 × keep_alive` (45 s) 超时断连问题;
   - **`--dry-run` 预演**: 完整校验输入、审计与构建 `project_file` 载荷但不触碰打印机网络或启动打印.
3. **凭据隔离与脱敏 (对齐 [ADR 0041](../../../../docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md))**:
   - 打印机凭据独立存放于 `~/.config/m3f/lan_printer.json` (与无敏 `hardware.json` 物理拆分), Unix 下强制 `0o600` 权限落盘, 支持环境变量覆盖 (`M3F_PRINTER_IP`、`M3F_PRINTER_SERIAL`、`M3F_PRINTER_ACCESS_CODE`、`M3F_PRINTER_CERT_SHA256`、`M3F_PRINTER_FTPS_PORT`、`M3F_PRINTER_MQTTS_PORT`);
   - `m3f lan show`、`m3f doctor` 与全部 `--json` 输出严格脱敏, 绝不打印明文 `access_code`.
   - 清晰注明前置条件: `--mode lan` 需打印机在机端开启 `LAN Only` 与 `Developer Mode` (否则固件将拒收局域网 MQTTS 控制指令).

### 3.2 `--mode connect`: 官方轻量协议移交 (`bambu-connect://import-file`)

1. 当用户希望保留 Bambu Cloud 与手机端 Bambu Handy 时, `m3f print <file.3mf> --mode connect` 依次完成:
   - `m3f audit` 安全联锁校验;
   - 若输入为未切片 `.bambu.3mf`, 通过 [ADR 0056](0056-headless-linux-slicer-container-backend.md) 无头容器生成持久化 `.gcode.3mf` (默认落盘至缓存目录 `connect/` 或 `-o` / `--output` 指定路径, 避免临时文件被提前回收);
   - 构造官方 URL Scheme: `bambu-connect://import-file?path=<url-encoded-abs-path>&name=<url-encoded-name>&version=1.0.0`.
2. **无头与自动化安全契约**:
   - 仅在交互终端且非 `--dry-run`、非 `--json`、未设置 `M3F_NO_OPEN=1` 时调用 OS URL 打开器 (`open` / `xdg-open` / `cmd /C start`) 移交至 Bambu Connect;
   - 在 `--dry-run`、`--json`、非 TTY 或 CI 环境下仅确定性输出该 URI 与 `.gcode.3mf` 绝对路径, 绝不拉起任何 GUI 进程.

### 3.3 验证策略

- 在 `packages/m3f/tests/lan_loopback_dispatch.rs` 中内置本地回环自签名 TLS Mock FTPS (含伪造外网 PASV IP 反 SSRF 校验与 `cert_sha256` 失配拒连校验) 与 Mock MQTTS (`pushall` + `project_file` + AMS 失配联锁) 端到端集成测试, CI 零真机依赖即可完整回归协议、TLS 会话复用与安全联锁.

## 4. 后果

- **正面**:
  - 彻底打通「建模/3MF → 体检 → 无头切片 → 直接发给打印机开打」全链路, 全程无需打开桌面版 Bambu Studio;
  - 同时兼容内网纯本地自动化 (`--mode lan`, 零云端、零外部依赖) 与保留 Bambu Cloud / Handy 手机监控 (`--mode connect`, 零闭源 dylib);
  - 严格维持 `#![forbid(unsafe_code)]`、0 新增 crate、0 第三方动态库与凭据物理拆分脱敏边界.
- **代价与限制**:
  - `--mode lan` 依赖打印机开启 `LAN Only` + `Developer Mode`, 且本地回环测试不替代对特定固件版本的实机首打验证;
  - `--mode connect` 需宿主机安装轻量版 Bambu Connect 桌面工具以响应 `bambu-connect://` 协议并完成云端签名下发.
