# m3f 架构与模块分层设计

## 1. 定位与不可逾越的边界

`m3f` 是面向 3MF 与 FDM 增材制造的 100% 纯 Rust 确定性体检官与物理求解器 CLI, 遵循 [ADR 0042](../../../../docs/adrs/0042-rust-workspace-and-native-cli-ecosystem.md)、[ADR 0055](../adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)、[ADR 0056](../adrs/0056-headless-linux-slicer-container-backend.md) 与 [ADR 0057](../adrs/0057-bambu-dual-mode-print-dispatch.md).

核心硬边界:

1. **零 `unsafe` 与零外部运行时**: Crate 顶层启用 `#![forbid(unsafe_code)]`, 零 Python / Node / Bun 依赖, 零 C++ `lib3mf` 动态库依赖, 零第三方非系统动态库.
2. **三平台同等行为与意图**: macOS、Linux、Windows 上保持一致的退出码、JSON 信封、路径/换行处理、Bambu Studio CLI 探测规则与 `-j 1` / `-j 0` 逐字节一致输出.
3. **分层依赖与 Fail-Closed 纪律**:
   - 静态互操作、网格几何、全材料物理方程、34 大门禁静态集与 Track 2 通用预检 **零外部工具依赖**;
   - Stage-2 真切 G-code 与配置往返零替换通过可插拔 `SlicerBackend` (`Container` | `Native`) 调度真实官方 Bambu Studio 引擎 (macOS 默认优先 OrbStack `docker` 无头 Linux 容器 `m3f-bambu-slicer:latest`, `--network=none` + 独立临时只读输入目录挂载, 零弹窗/零 Dock 图标, 详见 [ADR 0056](../adrs/0056-headless-linux-slicer-container-backend.md)), 缺失时严格 fail-closed 报错 `SLICER_NOT_FOUND` 并输出对应 OS 安装指引.

## 2. 严格无环内部模块 DAG

`packages/m3f/src/` 采用单向分层依赖, 严禁反向导入:

```text
archive  (有界 ZIP/OPC/严格 XML 1.0/纯 Rust 3MF 1.3 + Production/网格提取)
   |
physics  (材料/品牌 TDS/热流变/桥接/首层流量/防积料/多变层高/悬垂冷却/翘曲倾覆/提速/层间结合/自适应风道与四风扇协同/本地温湿度/准备度账本)
   |
geometry (geom_common/geom2d/mesh_integrity/wall_bvh/seam_contour/mesh_topology/top_surface_pattern/bottom_ironing_pattern)
   |
cache_policy (有界缓存 TTL 与空间上限治理 / cache.json 原子读写 / 过期与 LRU-mtime 淘汰)
   |
gcode    (gcode_text/gcode_geom/hull_line/pa_window/Bambu CLI 并发切片调度/SHA-256 缓存/往返零替换/slice_audit 回执)
   |
rules    (stock_catalog/profiles/fix_actions/six_pillars/panoramic/bambu_audit/universal_preflight)
   |
builder  (STL/STEP/3MF 并行装载与去重/悬垂与物理参数自动综合/多盘排布/双端兼容 3MF Core 1.3 打包/落盘前严格互操作自检)
   |
lan      (纯 Rust rustls 隐式 TLS FTPS 990 + MQTTS 8883/AMS 实盘联锁/bambu-connect:// 移交/0o600 隔离凭据)
   |
cli + i18n (ui 视觉原语/双语目录 zh|en|system/80 列东亚对齐帮助/--json 信封/NO_COLOR/SIGINT=130/多文件并行批量调度/doctor/cache/lan/send/print/watch)
```

## 2.5 黑白辩证闭环: 生成 (`build`) 与审查 (`audit` / `interop`)

`m3f` 在单一二进制内形成「生成 (白) <-> 审查 (黑)」的对称工程闭环:

- **白 (分析与生成 `m3f build`)**: 并行装载 `.stl` 或现有 `.3mf` 网格, 对每个零件运行水密流形校验、悬垂面积扫描、热力学首层流量 (`ILF`)、安全速度、桥接、防积料、层间结合与翘曲/倾倒安全系数计算; 自动决策单件裙边 (`outer_only` 仅施于高长细比/高翘曲件) 与高件加速度上限, 自动避开切刀禁区排盘, 写出带确定性 UUID、固定 ZIP 时间戳与项目级隔离短预设的双端兼容 3MF;
- **黑 (严格自检与审计 `m3f interop` / `m3f audit`)**: `m3f build` 在原子落盘前直接对内存归档调用纯 Rust `audit_3mf_interop_bytes`, 任何流形缺陷或 3MF 规范违例均严格拒写 (fail-closed); 生成文件可立即交由 `m3f audit` 执行 34 大门禁静态或真实切片审计。

## 2.6 有界缓存治理 (`src/cache_policy.rs`)

所有本地切片缓存默认受双重有界约束 (`7d` 有效期 + `512 MB` 空间上限), 彻底杜绝缓存目录随长期使用无限膨胀:

- **零心智负担配置**: 用户可通过 `m3f cache ttl 14d` (支持 `30m`/`12h`/`7d`/`2w`/`7天`/`12小时`/`never`/`default`)、`m3f cache max-size 1GB`、`M3F_CACHE_TTL` 环境变量或单次 `--cache-ttl` 参数调整, 优先级为 `--cache-ttl > M3F_CACHE_TTL > cache.json > 默认 7d`;
- **自动失效与淘汰**: 读缓存时按 `cached_at_unix` (兼容回退文件 `mtime`) 判定过期并立即删除, 写缓存时按轻量节流周期触发过期与最旧优先 (oldest-first) 空间裁剪, 同时提供 `m3f cache` / `m3f cache clean [--expired-only]` 一键体检与清理.

## 2.7 双模式零 Bambu Studio 打印直发 (`src/lan/`, [ADR 0057](../adrs/0057-bambu-dual-mode-print-dispatch.md))

在「建模/3MF → 体检 → 无头切片」基础上补齐最后一环打印下发, 全程无需打开桌面版 Bambu Studio:

- **`--mode lan` (默认, 100% 纯 Rust)**: 复用内置 `rustls` 实现 FTPS 990 (会话复用 + 反 SSRF 忽略 `PASV` 外网 IP + 可选 SHA-256 证书固定) 与 MQTTS 8883 (`pushall` + `project_file`), 落盘凭据隔离至 `0o600` `~/.config/m3f/lan_printer.json` 且全路径脱敏; 发印前默认强执 `m3f audit` 联锁与实盘 AMS 材质/颜色核对 (需打印机开启 `LAN Only` + `Developer Mode`);
- **`--mode connect`**: 面向保留 Bambu Cloud / Bambu Handy 手机端监控的用户, 在完成 `m3f audit` 与无头切片产出持久化 `.gcode.3mf` 后, 通过 `bambu-connect://import-file` 轻量移交 (`--dry-run`/`--json`/非 TTY/`M3F_NO_OPEN=1` 绝不拉起 GUI).

## 3. 纯 Rust 3MF 互操作校验器设计 (替代 C++ `lib3mf`)

为满足零非系统动态库红线并彻底消除 `lib3mf` 外部二进制依赖, `src/archive/` 内置纯 Rust 严格校验引擎:

- **ZIP 安全层**: 基于纯 Rust `flate2` (`zlib-rs`) 与 `crc32fast`, 单遍校验局部文件头、中央目录、CRC-32、ZIP Bomb 解压上限 (默认 120 MiB 互操作上限 / 512 MiB 硬上限) 与压缩比异常.
- **严格 XML 1.0 与反 XXE**: 在解析前拦截 `<!DOCTYPE` 与 `<!ENTITY`, 使用 `quick-xml` 严格校核标签配对、命名空间前缀与非法属性名 (如 `BambuStudio:3mfVersion`).
- **OPC 闭环**: 校验 `_rels/.rels` 与全部 `.rels` 目标存在且非空, 校验 `[Content_Types].xml` `Default` / `Override` 对全部归档成员全覆盖.
- **3MF Core 1.3 + Production Extension**: 校验 `unit="millimeter"`, `requiredextensions="p"`, `xmlns:p`, 36 位 RFC 4122 `p:UUID`, 禁止外部组件二级嵌套, 禁止 `<item>` 非标准 `printable` 属性, 校验 12 元素仿射变换矩阵正行列式 (`det > 1e-6`), 校验所有网格顶点数/面数 (`>= 4`), 索引越界、零退化面、流形性与一致法向 (`IsManifoldAndOriented`), 并计算每个 build item 变换后世界包围盒.

## 4. 并发确定性与跨平台契约

- **确定性并行 (`-j/--jobs`)**: `0` 表示自动并发, `1` 表示串行; 全部按盘/按对象并行结果在收集前按 `(plate_id, object_id, rule_code)` 确定性排序, 保证 `-j 1` 与 `-j 0` 输出逐字节一致.
- **跨平台路径与配置目录**: 统一处理 Windows 反斜杠与 POSIX 路径分隔符, 配置文件与缓存遵循 `M3F_CACHE_DIR` / `XDG_CONFIG_HOME` / `APPDATA` / `HOME`, 所有文本解析容忍 `\r\n` 与 `\n`.
- **离线熔断与零网络单测**: 实时天气查询默认通过纯 Rust `rustls` (`ring` + `webpki-roots`) 请求 Open-Meteo, 当命中 `--offline`、`M3F_OFFLINE=1` 或测试环境熔断时严格不发网络请求并按缓存/标态优雅回退.
