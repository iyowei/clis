# Apple Silicon macOS 性能实测档案 (Python + `lib3mf` vs 纯 Rust `m3f`)

> 文档类型: 性能实测与演进基线
> 适用对象: `m3f` 维护者、性能优化评审与 `solidware` 集成方
> 相关设计: [m3f 架构与模块分层设计](../designs/m3f-architecture.md) / [ADR 0055](../adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)

## 1. 背景与迁移脉络

在独立抽离为 `clis` 仓内纯 Rust 单二进制之前, 3MF 规范校验与 FDM 切片工程审计内嵌于硬件设计仓的 Python 工具链 (`hardware_kit.bambu_audit` + `fdm_physics` + `lib3mf` C++ 绑定), 在高频改模、CI 回归与全仓批量复审中暴露出四项结构性瓶颈:

1. **冷启动过重**: 每次 CLI 调用都需要启动 Python 解释器并加载科学计算与 `lib3mf` 绑定, 仅 `--version` 耗时即达 `1,191 ms`;
2. **内存占用高且峰值陡峭**: 单份中等 3MF (`bicycle-fork-bracket`, 1.4 MB) 峰值 RSS 高达 `456.6 MB`, 百万三角面复杂多件装配体 (`jet-blower-mods`, 17.8 MB, 130 万面) 峰值 RSS 达 `1,626.1 MB`;
3. **跨平台原生依赖脆弱**: `lib3mf` C++ 动态库在不同操作系统和 Python 版本下打包成本高, 且流形检查与 XML 解析受制于 Python GIL 难以吃满现代多核 CPU;
4. **串行与多进程启动开销**: 批量审计 16 份生产 `.bambu.3mf` 时, 旧工具链在热进程下仍需 `37.57 s`, 阻碍快速迭代与自动化门禁。

本档案完整记录两阶段实测里程碑:

- **里程碑 A (抽离初版 `decb725b`)**: 完成 100% 纯 Rust (`#![forbid(unsafe_code)]`, 零 Python / 零 `lib3mf`) 等价迁移, 经 16 份真实生产 3MF 全字段对撞验证 (0 失配), 首次实现冷启 360× 提速与单超大包 100× 提速;
- **里程碑 B (多核深挖 + 单进程批量并行 + 纯 Rust 生成闭环)**: 在初版基础上补齐静态门禁树 `rayon::join` 并行、曲面拓扑 `par_iter`、网格边排序 `par_sort_unstable`、G-code 文本与几何分析双轨并行、多文件单进程批量并行 (`m3f audit <files...>` / `m3f interop <files...>`) 以及分析驱动的纯 Rust 3MF 生成器 (`m3f build`), 将全仓 16 份生产 3MF 端到端批量审计进一步压缩至 **`757.5 ms`** (`49.6×` 快于原热进程 Python)。

## 2. 测试环境与样本说明

### 2.1 硬件与工具链

| 项目         | 规格                                                                                                          |
| ------------ | ------------------------------------------------------------------------------------------------------------- |
| 处理器       | Apple M5 Max, 18 逻辑核心 (6 性能核 + 12 能效核)                                                              |
| 内存         | 36 GB 统一内存                                                                                                |
| 操作系统     | macOS 27.2.1 (`arm64`)                                                                                        |
| Rust 工具链  | `rustc 1.100.0` (`edition = "2024"`, `release` 配置: `lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`) |
| 二进制纯净度 | 单架构 `arm64` Mach-O (`Non-fat`), `otool -L` 仅链接 macOS 系统库 (`0` 第三方 dylib)                          |

### 2.2 真实生产样本集

全部测试均基于硬件设计仓的 **10 个生产硬件包、16 份真实 `.bambu.3mf` 归档** (涵盖小件支架、电池盒、Gridfinity 螺钉盒多套盘件、电动转盘、手机支架重型金属变体以及 130 万三角面的喷气吹风机多盘改装件):

- **代表中件 (`bicycle-fork-bracket.bambu.3mf`)**: ZIP 体积 `1.4 MB` (含快照/配置), 网格 `30,144` 顶点 / `60,300` 三角面;
- **代表超大件 (`jet-blower-mods.bambu.3mf`)**: ZIP 体积 `17.8 MB`, 超过 `1,300,000` 三角面、多盘多对象装配体;
- **全仓批量样本 (16 份归档)**: 覆盖全部 10 个生产包的全部交付 `.bambu.3mf`。

### 2.3 计时与内存采集口径

- 耗时采用 `time.perf_counter()` 端到端进程墙钟时间 (包含进程创建、ZIP 解压、XML 解析、流形与物理门禁计算以及 JSON 序列化输出), 先热身 1~2 轮再取 5~15 次运行中位数;
- 峰值内存 (Peak RSS) 采用 macOS 原生 `/usr/bin/time -l` 报告的 `maximum resident set size`;
- 每次对比均核验 `-j 0` (自动多核) 与 `-j 1` (严格串行) 的 JSON 输出逐字节完全一致。

## 3. 里程碑 A: 抽离初版 vs 原 Python + `lib3mf`

基线对比提交: `decb725b` (纯 Rust `m3f` v1 与原 Python + `lib3mf` 全仓 16 份归档同机实测):

| 工作负载                                              | 原 Python + `lib3mf`                      | 纯 Rust `m3f` v1 (`-j 0`) | 纯 Rust `m3f` v1 (`-j 1`) | 加速比 / 内存降幅                                         |
| ----------------------------------------------------- | ----------------------------------------- | ------------------------- | ------------------------- | --------------------------------------------------------- |
| CLI 冷启动 (`--version`)                              | `1,191.3 ms`                              | `3.28 ms`                 | -                         | **362.9× 提速**                                           |
| 单件静态审计 (`bicycle-fork-bracket`, 1.4 MB)         | `1,377.8 ms` 冷启 (`170.9 ms` 热进程)     | `37.4 ms`                 | `50.6 ms`                 | **36.8× 冷启提速** (`4.6×` 胜过热进程)                    |
| 超大件静态审计 (`jet-blower-mods`, 17.8 MB, 130 万面) | `18,412.2 ms` 冷启 (`17,339.1 ms` 热进程) | `169.0 ms`                | `1,080.0 ms`              | **108.9× 冷启提速** (`102.6×` 热进程, **6.39×** 多核扩展) |
| 全仓 16 份生产 3MF 批量复审 (16 次独立进程)           | `37,570.3 ms` 热进程                      | `1,496.4 ms`              | `7,075.2 ms`              | **25.1× 提速** (**4.73×** 多核扩展)                       |
| 峰值 RSS (`bicycle-fork-bracket` / `jet-blower-mods`) | `456.6 MB` / `1,626.1 MB`                 | `45.3 MB` / `656.5 MB`    | -                         | **峰值内存降低 10.1× / 2.5×**                             |

## 4. 里程碑 B: 多核深挖、单进程批量并行与 `m3f build` 实测

在里程碑 A 基础上, 本次深度优化重点消除两处剩余串行瓶颈并新增纯 Rust 生成闭环:

1. **包内多核细粒度并行**:
   - 网格流形边排序切换 `par_sort_unstable` (`>= 16,384` 边) 与顶点矩阵变换 `par_iter`;
   - 静态体检中 5 条独立只读审计分支 (`six_pillars`、`bottom_surface_pattern`、`ironing`、`panoramic`、`gui_slot_resolution`) 通过嵌套 `rayon::join` 并发执行;
   - 底面纹理与熨烫载体按对象 `par_iter` 扫描;
   - G-code 文本核心扫描与几何轨迹分析 (`analyze_gcode_geometry`)、PA 窗口与船体线分析并行执行;
   - 切片缓存键计算对 `3D/Objects/*.model` 并行解压与 SHA-256 哈希。
2. **多文件单进程批量并行 (`m3f audit <files...>` / `m3f interop <files...>`)**:
   - 允许一次性传入多个 `.3mf` 路径, 在单进程内用 Rayon 工作窃取线程池跨文件并行调度, 既省去重复进程启动, 又把小文件的短任务塞满 18 核空隙, 结果严格按输入参数顺序确定性归并。
3. **纯 Rust 建模分析与双端 3MF 生成 (`m3f build`)**:
   - 并行加载/去重网格、并行扫描悬垂面与物理求解 (首层流量、安全速度、桥接、防积料、层间焊合、翘曲/倾倒安全系数)、并行生成 3MF XML 块与 DEFLATE 压缩流, 落盘前自动执行 Shapr3D + Bambu Studio 严格互操作自检。

同机 (Apple M5 Max, 18 核) 实时复测结果如下:

| 工作负载                                                       | `-j 1` (串行) | `-j 0` (自动多核)         | 多核加速比 | 对比原 Python + `lib3mf`                | 峰值 RSS (`-j 0` / `-j 1`) |
| -------------------------------------------------------------- | ------------- | ------------------------- | ---------- | --------------------------------------- | -------------------------- |
| CLI 冷启动 (`--version`)                                       | -             | `3.49 ms` (min `3.04 ms`) | -          | **341.3× 提速**                         | `< 5 MB`                   |
| 单件静态审计 (`bicycle-fork-bracket`)                          | `53.3 ms`     | `37.6 ms`                 | `1.42×`    | **36.6× 冷启**                          | `46.2 MB` / `43.0 MB`      |
| 超大件静态审计 (`jet-blower-mods`, 130 万面)                   | `1,130.2 ms`  | `167.2 ms`                | **6.76×**  | **110.1× 冷启 / 103.7× 热进程**         | `673.5 MB` / `414.1 MB`    |
| 16 份全仓审计 (16 次独立进程循环)                              | `7,369.0 ms`  | `1,494.0 ms`              | **4.93×**  | **25.1× 提速**                          | 单进程峰值                 |
| **16 份全仓审计 (新: 单进程多文件并行 `m3f audit`)**           | `7,161.4 ms`  | **`757.5 ms`**            | **9.45×**  | **49.6× 提速** (较 16 进程再快 `1.97×`) | `2,156.0 MB` / `881.2 MB`  |
| **16 份全仓互操作 (`m3f interop` 单进程批量)**                 | `3,778.6 ms`  | **`345.4 ms`**            | **10.94×** | 纯 Rust 零 `lib3mf`                     | `895.0 MB` / `463.7 MB`    |
| **新: `m3f build` 生成+自检 (`bicycle-fork-bracket`, 6 万面)** | `98.5 ms`     | **`77.6 ms`**             | `1.27×`    | 含物理推导 + 打包 + 互操作自检          | `34.4 MB` / `30.6 MB`      |
| **新: `m3f build` 生成+自检 (`jet-blower-mods`, 130 万面)**    | `2,051.8 ms`  | **`635.3 ms`**            | **3.23×**  | 130 万面全量分析 + 重打包 + 自检        | `469.6 MB` / `369.0 MB`    |

### 关键观察与工程权衡

- **单进程批量并行的边际红利最大**: 单个中小型 3MF 归档内部可并行粒度有限 (`1.4×` 左右), 但全仓 16 份归档一次性交给 `m3f audit <16 files>` 后, Rayon 在 18 核间动态窃取大件 (`jet-blower-mods`) 与 15 份中小件任务, 将多核扩展比拉升到 **`9.45×`** (互操作批量 **`10.94×`**), 全仓静态复审进入亚秒级 (**`0.76 s`**);
- **时间与空间的清醒权衡**: 单进程 16 文件全并发时多份百万面网格同时驻留内存, 峰值 RSS 升至 `2.16 GB` (36 GB 机器占比 `< 6%`); 在低内存容器或 CI 节点上可通过 `-j 4` 或 `-j 2` 线性折中峰值内存与吞吐, 且 JSON 结果保持逐字节一致;
- **确定性零妥协**: 所有并行集合均采用有序 `collect::<Vec<_>>()` 或 `BTreeMap` 归并, `m3f build` 使用固定 DOS ZIP 时间戳与输入驱动的确定性 RFC 4122 UUID, 确保 `-j 0` 与 `-j 1` 以及重复生成产物均逐字节完全一致。

## 5. 可复现基准命令

在任意已安装 `m3f` 的 macOS / Linux 机器上, 将 `<MODELS_DIR>` 替换为存放 `.bambu.3mf` 文件的目录即可复现上述全部指标:

```shell
# 1. 编译发布版单二进制并验证架构纯净度
cargo build --release -p m3f
bash packages/m3f/scripts/verify-release.sh

# 2. 单文件多核 vs 串行对比 (含峰值 RSS)
/usr/bin/time -l ./target/release/m3f audit "<MODELS_DIR>/sample.bambu.3mf" \
  --track production --offline -j 0 --json > /tmp/out-j0.json
/usr/bin/time -l ./target/release/m3f audit "<MODELS_DIR>/sample.bambu.3mf" \
  --track production --offline -j 1 --json > /tmp/out-j1.json
diff -u /tmp/out-j0.json /tmp/out-j1.json

# 3. 多文件单进程并行批量审计与规范互通核查
./target/release/m3f audit "<MODELS_DIR>"/*.bambu.3mf --track production --offline -j 0 --json > /dev/null
./target/release/m3f interop "<MODELS_DIR>"/*.bambu.3mf -j 0 --json > /dev/null

# 4. 分析建模 + 生成双端 3MF + 严格互操作自检
./target/release/m3f build "<MODELS_DIR>/sample.stl" -o /tmp/rebuilt.bambu.3mf --offline -j 0 --json
```
