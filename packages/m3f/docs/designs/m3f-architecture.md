# m3f 架构与模块分层设计

## 1. 定位与不可逾越的边界

`m3f` 是面向 3MF 与 FDM 增材制造的 100% 纯 Rust 确定性体检官与物理求解器 CLI, 遵循 [ADR 0042](../../../../docs/adrs/0042-rust-workspace-and-native-cli-ecosystem.md) 与 [ADR 0055](../adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md).

核心硬边界:

1. **零 `unsafe` 与零外部运行时**: Crate 顶层启用 `#![forbid(unsafe_code)]`, 零 Python / Node / Bun 依赖, 零 C++ `lib3mf` 动态库依赖, 零第三方非系统动态库.
2. **三平台同等行为与意图**: macOS、Linux、Windows 上保持一致的退出码、JSON 信封、路径/换行处理、Bambu Studio CLI 探测规则与 `-j 1` / `-j 0` 逐字节一致输出.
3. **分层依赖与 Fail-Closed 纪律**:
   - 静态互操作、网格几何、全材料物理方程、34 大门禁静态集与 Track 2 通用预检 **零外部工具依赖**;
   - Stage-2 真切 G-code 与配置往返零替换依赖 Bambu Studio CLI, 缺失时严格 fail-closed 报错 `SLICER_NOT_FOUND` 并输出对应 OS 安装指引.

## 2. 严格无环内部模块 DAG

`packages/m3f/src/` 采用单向分层依赖, 严禁反向导入:

```text
archive  (有界 ZIP/OPC/严格 XML 1.0/纯 Rust 3MF 1.3 + Production/网格提取)
   |
physics  (材料/品牌 TDS/热流变/桥接/首层流量/防积料/多变层高/悬垂冷却/翘曲倾覆/提速/层间结合/本地温湿度/准备度账本)
   |
geometry (geom_common/geom2d/mesh_integrity/wall_bvh/seam_contour/mesh_topology/top_surface_pattern/bottom_ironing_pattern)
   |
gcode    (gcode_text/gcode_geom/hull_line/pa_window/Bambu CLI 并发切片调度/SHA-256 缓存/往返零替换/slice_audit 回执)
   |
rules    (stock_catalog/profiles/fix_actions/six_pillars/panoramic/bambu_audit/universal_preflight)
   |
cli + i18n (参数解析/双语目录 zh|en|system/80 列东亚对齐帮助/--json 信封/NO_COLOR/SIGINT=130/doctor)
```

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
