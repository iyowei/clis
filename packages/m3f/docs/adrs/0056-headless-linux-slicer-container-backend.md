# ADR 0056: Stage-2 无头切片后端选型: OrbStack 优先的官方 Linux 无头容器方案

- 状态: 已接受
- 日期: 2026-12-22
- 相关记录: [ADR 0042](../../../../docs/adrs/0042-rust-workspace-and-native-cli-ecosystem.md), [ADR 0055](0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)

## 1. 背景

`m3f` 按 [ADR 0055](0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md) 实行严格分层依赖:

- **Tier 1 (日常 90% 能力)**: `build` (`.step`/`.stl`/`.3mf`)、`interop`、34 大工程门禁静态集、闭式 FDM 物理求解 (`solve`) 与 Track 2 通用预检 100% 纯 Rust 原生执行, 零外部工具依赖;
- **Tier 2 (Stage-2 真实切片核验)**: `audit --with-cli`、`roundtrip` 与 `slice_audit.json` 回执签发需要真实运行 Bambu Studio 切片引擎以生成与实打 100% 一致的 G-code 与配置往返结果.

但在 macOS 桌面环境下, 直接调用宿主机桌面版 `/Applications/BambuStudio.app/Contents/MacOS/BambuStudio` 暴露出严重的交互与运维痛点:

1. 即使通过 CLI 参数调用, macOS 桌面应用仍会触发 WindowServer / Dock 图标注册、AppKit 状态恢复 (`NSQuitAlwaysKeepsWindows`) 乃至 `CrashReporter` "Reopen windows?" 弹窗骚扰;
2. 强迫用户或 CI 节点必须预先安装完整桌面版 `BambuStudio.app` 才能完成 Stage-2 核验与批量升级.

由此引发三个核心架构追问: (a) 能否直接复用 Bambu Studio 底层第三方开源库绕开 Bambu Studio? (b) 为什么不能直接裸跑官方 CLI 或社区 `bambu-cli`? (c) 能否自行从源码编译纯无头 `-DSLIC3R_GUI=OFF` 原生 C++ 二进制, 抑或采用无头 Linux 切片容器?

## 2. 备选方案分析与否决依据

### 2.1 直接调用底层第三方库或自研简化切片器 (否决)

- **第三方库并非切片器**: Bambu Studio 依赖的 Boost、Clipper2、CGAL、OpenVDB、OpenCASCADE (OCCT)、TBB、Eigen 等均属于底层几何/布尔/并行计算原语, 并不具备 FDM 切片语义;
- **真实切片核心无独立发布**: 真正承担 Arachne 变宽壁、树状支撑、桥接流变、Bambu 斜接缝 (scarf seam)、擦料塔、AMS 换料及 P2S 机型/项目短预设 JSON 继承的 ~40 万行 C++ 引擎 (`src/libslic3r/`) 深嵌在 `bambulab/BambuStudio` 仓库内, 并未作为独立第三方库发布到 Homebrew、vcpkg 或 crates.io;
- **红线约束**: 在几何原语上重造一套简化切片器必然与用户实际打印时的 Bambu Studio 真实 G-code 漂移, 违背「严禁以简化切片器替代真实切片核验」的工程红线.

### 2.2 直接裸跑官方 CLI 或社区 CLI 包装工具 (不可单独解决无头痛点)

- **官方 CLI 焊死在桌面可执行文件内**: Bambu Studio 虽提供官方命令行模式 (`bambulab/BambuStudio` Wiki: Command Line Usage: `--slice`、`--export-3mf`、`--export-slicedata`、`--load-settings`、`--load-filaments`、`--arrange`、`--orient`、`--info`、`--uptodate`), 但并未发行独立的轻量无头 CLI 包:
  - **macOS**: `/Applications/BambuStudio.app/Contents/MacOS/BambuStudio` 将 wxWidgets/Cocoa GUI 与 CLI 路径焊在同一二进制中, 启动即触碰 WindowServer 与 Dock;
  - **无头 Linux**: 官方 Linux AppImage 在无显示服务环境下会初始化 GLFW/X11 (典型日志 `glfwInit error 65544`), 历史流程往往需要 `xvfb-run` 提供虚拟帧缓冲, 或需在容器内配齐 GTK/EGL/X11 运行时依赖并隔离 `HOME`/`XDG_RUNTIME_DIR`.
- **社区 CLI 均非独立切片引擎**:
  - `Sunwood-ai-labs/bambu-cli`: 本质是对 Bambu Studio CLI 与 FTPS/MQTT 局域网传输的外层包装;
  - `danielyaa5/bambu-headless`: 在 macOS 上动态加载 `libbambu_networking.dylib` 实现云端下发与监控;
  - 两者均不包含独立切片核心, 无法替代真实切片引擎.

### 2.3 自行从源码交叉编译 `-DSLIC3R_GUI=OFF` 原生 C++ 二进制 (否决)

- 不同于上游 PrusaSlicer 长期维护的纯命令行目标 (`prusa-slicer-console`), Bambu Studio 历经多个版本将 `PresetBundle`、OpenGL/字体/网络插件以及 wxWidgets 回调与 CLI 路径深度耦合;
- 每当官方升级版本 (如 `02.09 -> 02.10`), 自建无头 C++ 分支都需重做补丁移植并维护 ~45 项重型 C++ 依赖树与 200–300 MB 跨平台编译产物, 长期维护成本极高且容易引入与官方发行版不一致的切片差异.

## 3. 决策

采用 **「OrbStack (`docker`) 优先 + 官方 Linux Bambu Studio 发行包无头容器」** 作为 `m3f` 的首选 Stage-2 切片后端 (`SlicerBackend::Container`), 并完整保留 `SlicerBackend::Native` 作为可选回退与 Linux/Windows 原生路径:

1. **零维护复用官方未修改二进制 (`packages/m3f/docker/Dockerfile.headless-slicer`)**:
   - 直接从 Bambu Lab 官方 Release 拉取对应版本 Linux AppImage (`02.09.02.65`, 可随版本更新仅替换版本号与镜像 tag), 解包进 Ubuntu 24.04 最小运行时镜像 (~412 MB), 100% 保证与官方 Bambu Studio 实打 G-code 逐项等价且零 C++ 分支维护;
   - 容器内入口脚本 `/usr/local/bin/bambu-headless` 隔离临时 `HOME` / `XDG_*` 目录直接运行 `bambu-studio` CLI (在 `02.09.02.65` 上无需额外 `xvfb-run` 进程开销; 如未来版本强依赖 X11, 仅需在入口脚本前置 `xvfb-run` 即可平滑适配), `m3f` 的告警过滤层仅豁免已知无害的无头 GLFW/Wayland 初始化日志.
2. **macOS 零弹窗、零 Dock 图标与 OrbStack 优先**:
   - 容器在隔离 Linux VM 内执行, 彻底不碰 macOS AppKit / WindowServer / `cfprefsd` / `CrashReporter`, 真正做到零桌面弹窗、零焦点抢占、零 Dock 图标闪现, 且无需在宿主机安装 `BambuStudio.app`;
   - 运行时自动探测顺序优先 `docker` (优先当前有效 `DOCKER_HOST`, 并自动发现 `~/.orbstack/run/docker.sock`、Docker Desktop、Colima), 仅在未就绪时才退回 `podman` / `nerdctl`, 避免侵占开发者用于日常业务服务容器的 Podman 环境;
   - 支持环境变量显式覆盖: `M3F_SLICER_BACKEND=auto|container|native`、`M3F_SLICER_IMAGE`、`M3F_CONTAINER_RUNTIME`、`M3F_SLICER_TIMEOUT_SECS`.
3. **沙箱安全、目录挂载与跨架构并发收敛**:
   - 每次切片以 `--rm --network=none --name m3f-slice-<pid>-<seq>` 启动, 超时后强制执行 `rm -f` 清理孤儿容器;
   - 将待切 `.3mf` 复制至独立临时目录并以目录只读挂载 (`-v <in_dir>:/in:ro -v <out_dir>:/out:rw`), 规避 macOS VirtioFS 单文件绑定挂载在原子重命名后的陈旧 inode 竞态, 同时避免暴露仓库同级文件;
   - 当在 Apple Silicon macOS 上跨架构 (`--platform linux/amd64`, 经 OrbStack Rosetta 2 转译) 并发切片时, `-j 0` 自动并发上限收敛至 2 容器且默认单盘超时放宽至 360 s (防止高密度多盘作业在 VM 内引发 `libslic3r` TBB 线程过载与 OOM `rc=137` / 误判超时), 同时保持 `-j 1` 与 `-j 0` 结果逐字节一致;
   - `m3f doctor [--json]` 仅通过轻量 `image inspect --format "{{json .}}"` 读取 OCI 标签获取版本号与镜像 ID (零容器拉起开销), 缓存键精确绑定 `container=<image>|<image_id>`.
4. **严格保持双层解耦与 Fail-Closed**:
   - 日常 90% 的 `m3f` 命令 (`build`/`interop`/静态 `audit`/`solve`/`receipt verify`) 继续 100% 纯 Rust 零容器、零 Bambu Studio 依赖;
   - 仅当显式调用 Stage-2 (`audit --with-cli` / `roundtrip`) 时才按 `auto` 策略路由至无头容器 (macOS 默认优先容器, 容器缺失时平滑回退原生 CLI; 两者均不可用时严格报错 `SLICER_NOT_FOUND`, 退出码 `4`, 绝不静默降级).

## 4. 后果

- **正面**:
  - 彻底根治 macOS 下批量 3MF 同步与 Stage-2 审计的桌面弹窗/Dock 闪现问题, 无需宿主机安装桌面版 `BambuStudio.app`;
  - 官方未修改二进制保证 100% G-code 一致性与零 C++ 补丁维护成本, 版本升级仅需调整 `BAMBU_VERSION` 重新构建镜像;
  - `m3f` 本体保持 100% 纯 Rust、`#![forbid(unsafe_code)]` 与 0 第三方非系统动态库.
- **代价与演进空间**:
  - 在 Apple Silicon macOS 上, 因 Bambu Lab 官方目前仅发布 `linux/amd64` AppImage, 容器通过 OrbStack 内置 Rosetta 2 转译执行, 对超高密度多百孔单盘 (如 484 孔、~40 万三角面) 单盘耗时约为原生 ARM64 桌面版的 2–3 倍;
  - 若未来 Bambu Lab 官方发布 `linux/arm64` AppImage 或 Linux 原生发行包, `m3f` 的 `parse_container_image_inspect_json` 已自动按镜像架构省略 `--platform linux/amd64`, 替换基础包即可无痛获得全速原生 ARM64 无头容器性能.
