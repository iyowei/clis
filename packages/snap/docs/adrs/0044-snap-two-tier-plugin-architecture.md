# ADR 0044: `snap` Toolbar 插件拆分为 A 层画布交互接口与 B 层外部 CLI 动作协议

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 插件, 架构, 安全]
> **影响范围**: [packages/snap]

---

## 上下文与问题 (Context & Problem)

`snap` 希望让 Toolbar 的功能模块以「插件化」方式组织和扩展: 既包括高频基础标注功能 (**画箭头**、**马赛克**), 也包括社区或个人按需定制的后处理扩展 (本地 OCR、自动美化、图床上传、发给 AI 解析等)。

如果试图用单一插件接口强行通吃这两类需求, 会立刻遇到无法回避的矛盾: 画箭头和马赛克需要在屏幕冻结画布上跟随光标以 `60~120fps` 实时拖拽预览并接入 `Undo/Redo`; 而写一个截图 OCR 或图床上传扩展的开发者往往只想用 20 行 Python / Shell / Go 脚本读取图片并把结果塞回剪贴板, 不可能为了一个脚本去学 Rust 图形渲染接口。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 对全部插件一律走外部子进程 / stdin-stdout IPC]**

放弃理由: 拖拽画箭头或涂抹马赛克时每移动几个像素就要重绘预览, 跨进程启动或高频 IPC 序列化图像帧必然引入掉帧卡顿, 且外部进程难以与宿主的不可变 `AnnotationOp` 撤销历史栈和冻结原图局部像素采样无缝耦合。

**[方案 B: 加载原生动态链接库 (`.dylib` / `.dll` / `.so`)]**

放弃理由: Rust 没有稳定跨编译器版本的 ABI, 第三方插件必须与宿主使用完全一致的 `rustc` 版本和三端目标分别编译分发, 安装和维护极易因 ABI 不匹配直接崩溃 (`segfault`), 同时赋予动态库与宿主同等的任意内存/系统调用权限, 安全隔离无从谈起。

**[方案 C: 在轻量 CLI 中内嵌 JavaScript / V8 / QuickJS 运行时兼顾交互与脚本]**

放弃理由: 内嵌 JS 引擎仍须在画布绘制侧暴露大量原生绑定才能跑顺矢量与马赛克采样, 反而把二进制体积与内存基线推高, 且限制了外部动作插件使用系统现有 Python / Shell / Rust / Go 工具的自由度。

## 决策与理由 (Decision & Why)

采用**双层正交插件架构**, 两者在浮动 Toolbar 上统一注册位置、分组与快捷键, 在底层按延迟与隔离诉求各走最优通道:

1. **A 层: 画布交互工具插件 (`CanvasToolPlugin`, 内置 Trait + 第三方 WASM DrawList)**:
   - 核心与第三方高交互画布工具共享同一套 `CanvasToolPlugin` 契约 (`PointerDown` / `PointerMove` / `PointerUp` / `KeyDown` -> `Preview(Vec<DrawPrimitive>)` / `Commit(AnnotationOp)` / `Discard`);
   - 宿主拥有底层冻结原图只读切片采样、`tiny-skia` 矢量抗锯齿绘制、最终图像合成与 `Undo/Redo` 历史栈的唯一控制权, 插件只产出轻量声明式 `DrawPrimitive` (如 `Arrow`、`PixelateRegion`、`Rect` 等);
   - 首批内置工具 (`builtin.arrow` 与 `builtin.mosaic`) 即以此接口作为验证标杆落地; Phase 3 通过纯内存沙箱 `.wasm` 开放第三方跨三端画布工具扩展 (默认零文件系统、零网络权限)。
2. **B 层: 动作与后处理插件 (`ActionPlugin`, 外部 CLI JSON 协议)**:
   - 面向 OCR、图床、圆角美化、AI 分析等一次性后处理动作, 任何语言编写的本地可执行文件配一份 `plugin.toml` 放进用户插件目录 (`$XDG_CONFIG_HOME/snap/plugins/<id>/` 或 `%APPDATA%\snap\plugins\<id>\`) 即可自动出现在 Toolbar 上;
   - 宿主将已合成标注的选区 PNG 写入受控临时文件, 不经 shell 拼接 (`Command::new`) 直接拉起插件进程, 通过 `stdin` 传上下文、读取 `stdout` 单行标准 JSON 信封 (`{ ok: true, clipboard?: ..., notify?: ... }`), 统一代为写入系统剪贴板与推送反馈;
   - 全程强制软链边界守卫、显式超时 (`timeoutMs`)、输出字节限额与禁绝隐式远程拉取。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **画布跟手度与撤销一致性拉满**: 核心内置箭头/马赛克与未来第三方画布扩展同源走 `DrawPrimitive` + `AnnotationOp`, 天生具备不卡顿预览与无损撤销/重做能力;
- **社区后处理生态零门槛**: 编写 OCR、图床或 AI 插件无需了解任何 Rust 与 GUI 知识, 一份 `plugin.toml` + 任意可执行脚本即插即用;
- **安全边界清晰**: A 层 WASM 模块运行在无系统权限的纯内存沙箱, B 层外部脚本隔离在用户显式配置目录且经受控传参执行。

**代价与限制**

- **需要维护两套插件清单 Schema 与宿主适配器**: 通过统一在 `plugin.toml` 中以 `kind = "canvas" | "action"` 区分并在 `snap plugin list` / `snap plugin inspect` 统一审计, 将管理面收口成同一入口;
- **A 层 WASM 工具受限于宿主公开的 `DrawPrimitive` 集合**: 第三方画布工具无法直接写自定义像素着色器, 后续按需以向后兼容方式稳步扩充受控原语集。

## 验证方式与关联引用 (Validation & References)

**后续阶段核验口径**

1. Phase 2 验证: `builtin.arrow` 与 `builtin.mosaic` 完整通过 `CanvasToolPlugin` 契约挂载到 Toolbar 并接入 `Undo/Redo` 与剪贴板导出;
2. Phase 3 验证: 外部 B 层 CLI 示例插件 (如本地脚本) 与 A 层示例 `.wasm` 插件通过 `snap plugin list` 校验、快捷键仲裁与超时/错误回退测试。

**关联引用**

- 协议全文与字段定义: [双层 Toolbar 插件协议规范](../designs/plugin-protocol.md)
- 产品架构设计: [系统架构与跨平台后端设计](../designs/snap-architecture.md)
- 同产品配套 ADR: [ADR 0043: 冻结全屏画布与双运行模式](0043-snap-frozen-overlay-and-dual-mode.md)
