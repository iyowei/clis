# snap 双层 Toolbar 插件协议规范

> 文档类型: 产品级设计
> 适用对象: 本仓维护者、插件作者与 AI Agent
> 前置: [snap 产品文档入口](../README.md) / [系统架构与跨平台后端设计](snap-architecture.md)
> 关联决策: [ADR 0044](../adrs/0044-snap-two-tier-plugin-architecture.md) / [ADR 0045](../adrs/0045-snap-zero-load-presets-and-native-settings.md) / [ADR 0047](../adrs/0047-snap-sketch-sticker-annotations-and-loupe-v2.md) / [ADR 0048](../adrs/0048-snap-native-pin-scroll-ocr-and-lossless-formats.md) / [ADR 0049](../adrs/0049-snap-kernel-plugin-isolation-v6-closed-loop.md)

## 1. 设计哲学与分层边界

用户在截图框选后点击浮动 Toolbar 上的工具, 看起来交互入口一致, 但背后存在两类截然不同的性能与交互模型:

- **交互式画布编辑工具** (如**画箭头**、**马赛克**、矩形、荧光笔、序号标): 要求指针拖动过程保持 `60~120fps` 实时预览、与选区坐标紧密耦合、并纳入统一的 `Undo / Redo` 非破坏性历史栈;
- **一次性动作与后处理流水线** (如**本地 OCR**、**图床上传**、**圆角阴影美化**、**发送给多模态 AI**、**系统通知/钉图**): 触发一次即对已合成选区图像做异步加工或导出, 允许几十到几百毫秒执行耗时, 社区用户最常用 Python、Shell、Go 或 Node/Bun 编写几十行脚本完成。

强行用一种机制同时承载两类插件, 要么拖垮绘制帧率, 要么把插件门槛拉高到必须学 Rust。因此 `snap` 将插件体系严格拆分为 **A 层 (`CanvasToolPlugin`)** 与 **B 层 (`ActionPlugin`)**, 在浮动 Toolbar 上统一注册外观与快捷键, 但在运行时各自走最合理的隔离通道:

| 维度             | A 层: 画布交互工具插件 (`CanvasToolPlugin`)      | B 层: 动作与导出插件 (`ActionPlugin`)                        |
| ---------------- | ------------------------------------------------ | ------------------------------------------------------------ |
| **典型功能**     | 画箭头、马赛克、矩形/椭圆、画笔、序号气泡、文字  | OCR 识字、图床上传、自动美化、AI 问答、自定义保存脚本        |
| **运行时载体**   | 内置 Trait (零开销) + 第三方跨平台 WASM 沙箱模块 | 任意本地可执行文件 / 脚本 (外部进程通信)                     |
| **实时帧率要求** | `>= 60fps` 实时指针跟踪与矢量预览                | 单次触发 (毫秒~秒级异步完成, 显式超时守卫)                   |
| **数据交换媒介** | 内存指针状态 + 轻量声明式绘制原语 (`DrawList`)   | 选区合成 PNG (临时文件或 stdin) + 单行 JSON 信封             |
| **安全沙箱**     | 默认零文件系统、零网络、零环境变量访问           | 仅显式受控目录、禁用 shell 拼接 (`execFile`)、显式超时与限额 |

## 2. A 层: 画布交互工具插件 (`CanvasToolPlugin`)

### 2.1 核心接口与生命周期

所有画布交互工具 (无论是内核自带还是第三方 `.wasm` 扩展) 都面向同一套受控状态机契约运行:

```rust
pub enum ToolEvent {
    PointerDown { pos: CanvasLocalPt, modifiers: Modifiers },
    PointerMove { pos: CanvasLocalPt, modifiers: Modifiers },
    PointerUp { pos: CanvasLocalPt, modifiers: Modifiers },
    KeyDown { key: KeyCode, modifiers: Modifiers },
    Cancel,
}

pub enum ToolOutput {
    /// 拖拽预览中, 更新临时叠加图元 (不入历史栈)
    Preview(Vec<DrawPrimitive>),
    /// 单次操作完成, 提交为可 Undo/Redo 的不可变注解节点
    Commit(AnnotationOp),
    /// 中止当前拖拽预览
    Discard,
}
```

关键设计约束:

1. **宿主掌握最终像素与历史栈**: 插件不直接操作底层屏幕像素缓冲, 仅返回轻量 `DrawPrimitive` 列表; `AnnotationHistory` 统一管理每次 `Commit` 产出的 `AnnotationOp`, 原生支持 `Cmd/Ctrl+Z` 撤销与 `Shift+Cmd/Ctrl+Z` 重做;
2. **只读原图采样上下文**: 诸如马赛克、高斯模糊或取色器类工具, 宿主通过只读接口 `ReadOnlyCanvasSource` 暴露冻结原始帧的矩形像素块切片采样, 插件无法篡改原始帧缓冲。

### 2.2 宿主绘制原语 (`DrawPrimitive`)

宿主 2D 矢量与合成引擎 (`tiny-skia` + `render/sketch.rs` 锚点确定性手绘引擎 + `render/emoji.rs`) 负责抗锯齿绘制与导出 PNG 最终合成, 面向插件提供稳定收敛的原语集合:

- 基础几何与贴纸标注: `Arrow` (含 `ArrowStyle::{Single, Double, Line}` 起终点、线宽、6 色贴纸调色盘与纯白模切描边/阴影)、`ShapeAnnotate` (`AnnotateShapeKind::{Rect, Ellipse}`, 支持 `filled: bool` 空心/实心贴纸切换)、`MarkerStroke` (支持 `MarkerStyle::{Highlight, Wave, Underline}` 荧光高亮带 / 波浪下划线 / 手绘下划线, 含 `snapped: bool` 与 `Shift` 正交直线锁定)、`StepCounter` (`1..999` 自动递增序号步骤气泡)、`TextSticker` (13 语种 IME 实时输入, 支持 `TextStyle::{Badge, Sticker}` 默认圆角实色标签底板 + 自动反色文字与柔暗投影, 可选白边贴纸描边)、`CalloutSticker` (`StickerKind::{Exclamation, Question, Check, Cross, Star}` 徽章与 360° 指向标) 与 `EmojiSticker` (全量 9 大类 Unicode 彩色 Emoji 选择器, macOS 经 `AppleColorEmoji` 分桶光栅缓存);
- 遮挡、聚焦与图像美化: `PixelateRect` / `PixelateStroke` (马赛克矩形框与自由涂抹轨迹 + `block_px` 块大小)、`SpotlightHighlight` (选区内原图亮度与外部可控压暗, `show_outline` 默认关闭; 开启描边后支持 `HIGHLIGHT_OUTLINE_PALETTE` 描边色与 `2~6pt` 抗锯齿粗细控制)、`MagnifierLoupe` (独立 `center` 与采样锚点 `sample_center`, 支持 `zoom` 与 `border_px` 调节) 以及 `BackdropConfig` (导出阶段 3-pass 自身图像虚化、6 组 Apple 质感渐变与 3 组纯色背衬)。

### 2.3 18 项内置插件、预设零加载与激活规约

为满足「单快捷键拉起最小最高效截图器、未启用插件绝不实例化」的极客诉求, 全部 18 项内置功能 (`ALL_BUILTIN_PLUGINS`) 在运行时由 `LoadedPlugins` (`Option<Plugin>`) 严格按当前预设或 `--plugins` / `--no-plugins` 按需懒装载:

- `minimal` (`plugins = []`, 隐藏悬停设置胶囊): 仅保留基础框选与 `[Save | Cancel | Copy]` (零压缩标准直出), 全部 18 项插件实例为 `None` 且不分配历史栈;
- `mosaic` (`plugins = ["builtin.mosaic"]`): 仅实例化马赛克与对应场景历史栈;
- `full` (`FULL_PRESET_PLUGINS`, 17 项): 启用除 `builtin.crosshair` 外的全部 17 项核心创作与流转插件 (`legacy_full_preset_migrates_idempotently_to_include_v6_plugins` 自动为未定制的旧版 `full` 预设增量迁移; **`builtin.crosshair` 默认不开启**, 需在预设或 `--plugins` 中显式激活).

各内置插件规约如下:

1. **`builtin.crosshair` (全屏像素级十字准星, 默认关闭)**:
   - 仅当预设或显式参数启用时才实例化 `CrosshairPlugin` 并绘制贯穿屏幕的青蓝准星参考线, 零激活预设完全跳过其绘制循环.
2. **`builtin.arrow` (Skitch 贴纸风箭头 / 直线, 默认快捷键 `A`)**:
   - 采用 `anchor_seed` 确定性有机曲率 + 柔暗抬升阴影 + 圆润纯白模切描边 + 6 色调色盘 (含深色高对比碳黑 `#1C1C20`);
   - 次级属性条以纯矢量图标切换单箭头 (`Single`)、双向箭头 (`Double`) 与直线 (`Line`), `S / M / L` 几何圆点与 `Free` 滚轮无级调节粗细; 按 `Shift` 吸附 `45°`, 拖拽 `< 3px` 丢弃 (`Discard`).
3. **`builtin.shape` (手绘贴纸矩形与椭圆框, 默认快捷键 `B`)**:
   - 支持 `AnnotateShapeKind::{Rect, Ellipse}` 纯图标切换、6 色白边贴纸描边与粗细档位, 纳入 `SceneHistory` 支持失焦选中、拖拽角/边手柄缩放与变换.
4. **`builtin.text` (13 语种 IME 文字标注, 默认快捷键 `T`)**:
   - 支持 `TextStyle::{Badge, Sticker}` 双模式: 默认 `Badge` (炭黑圆角实色底板, 约高 30% 圆角、多层柔和扩散投影、无白边描边, 色板控制底板填充色并按亮度自动反白/反炭黑半粗文字); 可选 `Sticker` (模切纯白描边 + 柔暗抬升阴影 + 彩色字);
   - 次级属性条、选中元素旁浮现的衍生形态条 (`ElementVariantHit::TextStyle`, 支持 `Cmd+Z` 撤销) 与非编辑态 `Tab` 键均可切换模式 (打字编辑态通过工具栏切换实时生效、不失焦), 同步支持 13 语种原生输入法 (`WindowEvent::Ime` 实时 Preedit + 候选框避让 + CoreText RTL 渲染)、`Cmd+V` 粘贴、字号点选与含底板内边距对齐的手柄缩放.
5. **`builtin.sticker` (Skitch 徽章贴纸, 默认快捷键 `K`)**:
   - 专注 `StickerKind::{Exclamation, Question, Check, Cross, Star}` 五枚纯矢量贴纸徽章与 6 色调制, 独立于 Emoji 选择器.
6. **`builtin.emoji` (全量 Unicode 彩色 Emoji 选择器, 默认快捷键 `E`)**:
   - 通过独立浮动 `8x6` 分页选择弹窗展示全部 9 大类官方 Unicode 彩色表情 (`emojis` crate), 支持顶部中英文搜索栏 (含 IME)、分类图标栏与滚轮浏览; macOS 经 `AppleColorEmoji` 分桶缓存高质量光栅输出.
7. **`builtin.mosaic` (马赛克, 默认快捷键 `M`)**:
   - 次级条采用纯图标切换 `Rect` / `Brush` (`Tab`) 与 3 档几何方格大小图标及 `Free` 滚轮无级调节; 对冻结原图下采样确保导出不可逆.
8. **`builtin.highlight` (聚光高亮, 默认快捷键 `H`)**:
   - 在选区内局部框选聚光高亮区域 (`SpotlightHighlight`), 次级条全部采用纯图标切换圆角/直角/描边 (`highlight_outline` 默认 `false`) 与明暗对比度 (`HIGHLIGHT_DIM_PRESETS`); 开启描边后二级条与元素衍生条动态展开 `HIGHLIGHT_OUTLINE_PALETTE` (白 + 6 色含 `#489D6E`) 描边色板与 `2~6pt` (`[2.0, 3.0, 4.5]`) 有界抗锯齿粗细控制 (支持 `Alt` + 滚轮调节).
9. **`builtin.loupe` (双锚点局部聚光放大镜, 默认快捷键 `Z`)**:
   - 次级条以纯图标切换 `LoupeDragMode::Lens` 与 `LoupeDragMode::Content` (保持镜框静止、仅平移内部 `sample_center` 观察 1px 细节边缘), 支持调节倍率 (`1.5x / 2.2x / 3.2x`)、边框粗细与 4 向手柄缩放半径.
10. **`builtin.pin` (零常驻无闪圆角置顶贴图, 默认快捷键 `P`)**:
    - 通过 `SNAPRGB2` 零压缩原始像素直传与真轮廓透明窗 (`NSFloatingWindowLevel = 3`) 投射真实轮廓投影; 悬停呈现顶部独立关闭 `×`、缩放胶囊与透明度切换, 底部提供 `Copy` 按钮 (复制后不消失); 经 `$TMPDIR/snap-pins-<uid>/<pid>` 注册支持 `Esc` 关闭全部在屏 Pin 浮窗.
11. **`builtin.marker` (智能文字吸附荧光马克笔, 默认快捷键 `D`)**:
    - 保持内核/插件严格隔离: 仅当 `builtin.marker` 已激活且用户切入该工具、并开启次级工具条末端的 `[A + 色带]` (`ToolbarHit::MarkerTextSnap`, 默认开启) 时, 才通过 `Arc<Vec<u32>>` 零拷贝在后台线程运行 100% 本地离线 `detect_text_lines_from_argb_crop` (`macOS` 走原生 RGB `VNRecognizeTextRequest` 精准模式 + 显式语种标签 + 16px 边缘补白/小图 2x 上采样/`>2560px` RGB 面积均值下采样 + 置信度过滤 + 宽加权 `merge_same_line_boxes` 与跨行同字号队列高度归一化 `normalize_line_heights`, 非 `macOS` 走灰度对比度投影回退), 16ms 轮询同步并按 `(mon_idx, PhysicalRect)` 缓存, 选区变化自动失效;
    - 智能吸附模式下无文字区严格不触发任何预览、圆点或提交 (空区显示默认指针 `CursorIcon::Default`, 仅悬停检测到的文本行时切换为 I-Beam `CursorIcon::Text` 并以最小脏矩形 `compute_annotation_dirty_rect` + `CursorMoved` 视觉脏检绘制与提交条 1:1 等高的预览胶囊); 单击文本行高亮整行, 横向拖拽按起始字沿行吸附词组, 从空白边距静默起笔划入文字时自动中途补吸附 (`try_acquire_line_at`), 纵向跨多行拖拽按同栏规则合成为单次 `AnnotationOp` 原子提交 (一键撤销/重做); 按住 `Option` 或关闭 `[A]` 吸附开关可切换自由手绘并配合 `Shift` 绘制水平/垂直荧光直线 (自由模式 `< 3px` 微拖亦丢弃), 支持滚轮无级调节自由笔宽.
12. **`builtin.counter` (自动递增序号贴纸, 默认快捷键 `N`)**:
    - 每次点击在画布自动放置 `1..999` 手绘序号徽章并自动加 `1`; 支持鼠标滚轮、`+/-` 与数字键即时修改下一个序号.
13. **`builtin.backdrop` (截图背景美化, 默认快捷键 `W`)**:
    - 次级条提供无背景 (`None`)、3-pass 自身图像高斯虚化 (`SelfBlur`)、6 组 Apple 质感渐变与 3 组纯色背衬, 以及自适应圆角和内外边距配置.
14. **`builtin.aspect` (浮动纵横比与尺寸编辑胶囊, 独立 HUD 无独立快捷键 `-`)**:
    - 仅启用时在选区周边展示浮动 `W x H | 互换 | 比例 ▾` 胶囊与 14 项纵横比预设, 支持内联数字编辑、一键宽高互换与锁定比例选区拖拽缩放.
15. **`builtin.pixel_snap` (图标/主体边缘贴边吸附, 默认快捷键 `F`)**:
    - 基于选区边缘像素透明度与对比度自动向内收紧边界框 (`compute_tight_content_bounds`), 让图标与孤立界面组件截图精准贴合 1px 轮廓.
16. **`builtin.ocr` (100% 本地离线 OCR 取字, 默认快捷键 `O`)**:
    - macOS 调用原生 `Vision.framework` (`VNRecognizeTextRequest`), 严禁联网传输截图, 按阅读顺序提取多语种文本并直接复制进剪贴板.
17. **`builtin.scroll` (滚动长截屏拼接, 默认快捷键 `L`)**:
    - 启动主动检查「屏幕录制」与「辅助功能」权限, 缺权时弹出毛玻璃主动引导横幅并直达系统隐私设置; 支持自动/手动滚动去固定顶底栏长图拼接.
18. **`builtin.optimize` (数学无损压缩保存插件, 默认快捷键 `Shift+S`, 短别名 `optimize`)**:
    - 实现 `ExportOptimizePlugin` 契约并将 `oxipng` 及多策略 `rayon::join` 压缩 (PNG/WebP/AVIF, `Balanced`/`Max`) 严格隔离在 `src/plugin/optimize.rs`; 未启用该插件时 (`minimal` / `--no-plugins` / 未纳入当前预设) 工具栏不显示 `SaveOptimized` 按钮、快捷键与无头/快速/Pin/Scroll 导出均自动回退至内核零压缩标准编码 (`src/export.rs::encode_standard_image`).

### 2.4 第三方 WASM 沙箱扩展模型 (Phase 3)

外部画布工具插件由 `plugin.toml` + `tool.wasm` 组成:

- 通过标准 Wasmtime/轻量 WASM 运行时实例加载 (按需懒加载, 仅当目录存在 A 层 WASM 插件时初始化引擎);
- 严格采用纯函数状态机 + 线性内存传递事件与 `DrawPrimitive` 序列化帧, **不挂载任何 WASI 文件系统目录与网络套接字**;
- 一份 `.wasm` 插件产物原生跨 macOS、Windows 与 Linux 三端通用, 开发者无需维护三端交叉编译。

## 3. B 层: 动作与后处理插件 (`ActionPlugin`)

### 3.1 插件发现目录与 `plugin.json` 清单 (兼容旧版 `plugin.toml` 迁移提示)

`snap` 按确定性优先级扫描用户受控配置目录中满足规范的 `<plugin-id>/plugin.json`:

- **macOS / Linux**: `$XDG_CONFIG_HOME/snap/plugins/` (未设置时回退 `~/.config/snap/plugins/`);
- **Windows**: `%APPDATA%\snap\plugins\`;
- 可选环境变量覆盖: `SNAP_PLUGIN_DIR` (仅限显式指定路径, `snap doctor` / `snap plugin list` 展示实际来源与校验结果; 对尚停留在旧版 `plugin.toml` 的目录会标注 `migrate-to-plugin.json`).

标准开放社区 B 层动作插件清单示例 (`plugin.json`):

```json
{
  "id": "community.local-ocr",
  "version": "0.1.0",
  "tier": "action",
  "shortcut": "O",
  "name": {
    "zh-CN": "本地 OCR",
    "en": "Local OCR",
    "ja": "ローカル OCR"
  },
  "command": "./run-ocr",
  "args": [],
  "timeoutMs": 10000
}
```

### 3.2 调用与返回协议 (确定性 JSON 信封)

当用户在已启用该插件的预设下点击 Toolbar 按钮时:

1. **宿主合成与传参**: 宿主将当前选区与全部 `AnnotationOp` 经内核快速 PNG 编码 (`encode_fast_png` / macOS `ImageIO`) 写入临时文件 (`0o600` + `O_NOFOLLOW`), 以参数数组直接派生 `command` (严禁经 shell 拼接命令), 并向标准输入 (`stdin`) 写入单行 JSON 请求:
   ```json
   {
     "protocolVersion": 1,
     "pluginId": "community.local-ocr",
     "imagePath": "/path/to/snap-tmp/selection.png",
     "width": 1280,
     "height": 720,
     "locale": "zh-CN"
   }
   ```
2. **插件响应格式 (`stdout`)**: 插件执行完毕退出 `0` 后向 `stdout` 输出单行 JSON 响应:
   ```json
   {
     "ok": true,
     "copyText": "识别出的文本内容",
     "message": "已识别 42 个字符并复制到剪贴板"
   }
   ```
   若动作失败则返回非零退出码或输出 `{ "ok": false, "message": "..." }`, 宿主返回结构化错误码 `PLUGIN_FAILED`.
3. **支持的宿主动作字段**:
   - `copyText`: 宿主自动将识别结果写入系统文本剪贴板;
   - `message`: 宿主在命令行/结果摘要中反馈插件执行状态。

### 3.3 安全红线 (不可妥协)

- **软链逃逸拦截**: 扫描插件目录与解析 `exec.entrypoint` 时校验符号链接不能逃出插件自身目录边界;
- **绝不隐式联网或远程下载**: `snap` 核心永远只发现并加载用户本地已安装插件, 不在截图热路径发网络请求;
- **无 shell 直接派生与目录边界锁定**: 全部外部进程启动经 `validate_external_plugin_entrypoint` 双重校验规范路径严格落于自身插件目录边界之内, 禁止裸命令名从 `cwd`/`PATH` 查找与跨目录穿越;
- **超时与并发输出限额**: 单次 B 层动作执行强制施加超时 (`timeoutMs`, 上限受控如 `60_000ms`), 并以独立读取线程并发截断排空 `stdout` (`1 MiB`) 与 `stderr` (`64 KiB`), 防止 64KB 管道死锁、插件死循环或撑爆内存;
- **全量可审计**: `snap plugin list --json` 与 `snap plugin inspect <id> --json` 列出插件绝对路径、清单合法性、权限状态与最近校验错误。

## 4. Toolbar 布局、快捷键与冲突降级

浮动 Toolbar 在选定与持续使用画布工具全过程中始终保持可见 (不再于拖拽绘制时闪烁隐退), 始终位于选区底边外侧 (空间不足时自动翻转至选区顶边外侧或内底边缘, 确保永不超出当前显示器可视边界), 按钮按四个稳定分组排列:

1. **`draw` (绘制与编辑工具组)**: `builtin.arrow` (`A`)、`builtin.shape` (`B`)、`builtin.marker` (`D`)、`builtin.counter` (`N`)、`builtin.text` (`T`)、`builtin.sticker` (`K`)、`builtin.emoji` (`E`) (按当前 preset 启用裁剪);
2. **`redact` 与 `select` (脱敏、聚焦与选区控制组)**: `builtin.mosaic` (`M`)、`builtin.highlight` (`H`)、`builtin.loupe` (`Z`)、`builtin.backdrop` (`W`)、`builtin.pixel_snap` (`F`)、`Select` (`V`)、`Shape` (`G`); (启用 `builtin.aspect` 时选区附近同时挂载 `W x H | 互换 | 比例 ▾` 浮动胶囊)
3. **`history` (历史栈组, 仅启用任意画布工具时显示)**: `Undo` (`Cmd/Ctrl+Z`)、`Redo` (`Shift+Cmd/Ctrl+Z`);
4. **`core` (收口与动作组)**: `builtin.ocr` (`O` 本地离线识别)、`builtin.scroll` (`L` 滚动截长图)、`builtin.pin` (`P` 真轮廓透明置顶贴图)、已启用的 B 层外部动作插件、`Save` (`S` / `Shift+Enter`, 内核零压缩快速保存)、`builtin.optimize` (`SaveOptimized`, 仅在启用 `builtin.optimize` 时挂载, `Shift+S` 无损压缩保存 / `Option+点击` 无损压缩复制)、`Cancel` (`Esc`)、`Copy` (`Enter` / `Cmd/Ctrl+C`, 内核零压缩秒传剪贴板); 所有导出动作在编码前立即调用 `hide_macos_overlay_window` 撤销全屏叠加遮罩。

**快捷键冲突仲裁规则**:

- `core` 核心收口键 (`Esc` / `Enter` / `Cmd/Ctrl+C` / `Cmd/Ctrl+Z` / `S`) 与内置工具 (`A` / `M`) 拥有最高优先级, 外部插件不可抢占;
- 多个外部插件声明同一 `shortcut` 时, 按 `id` 字典序先加载者保留快捷键, 后加载者降级为「仅鼠标点击可用」, 并在 `snap plugin list` 与 `snap doctor` 输出结构化告警提示。

## 5. 修订记录

| 日期       | 修订                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-18 | 初稿: 确立 A 层画布交互插件 (`CanvasToolPlugin` / WASM DrawList, 含箭头与马赛克首版规约) 与 B 层外部 CLI 动作插件协议、安全红线及 Toolbar 布局契约 (对应 [ADR 0044](../adrs/0044-snap-two-tier-plugin-architecture.md))                                                                                                                                                                                                                                                                                                                                                                     |
| 2026-12-18 | V2 演进: 补充预设驱动按需激活 (`minimal`/`mosaic`/`full`)、Skitch 贴纸箭头、滚轮 `Free` 无级调节、3-tier 聚光 `builtin.loupe` (`Z`)、`builtin.pin` (`P`) 与 `plugin.json` 开放协议                                                                                                                                                                                                                                                                                                                                                                                                          |
| 2026-12-18 | V3 演进: 新增 `builtin.highlight` (`H`, `DrawPrimitive::SpotlightHighlight`) 聚光高亮插件 (框内原亮度、框外可控压暗), 并集成至 `full` 预设、偏好设置网格与命令模式多选场景图 `SceneHistory`                                                                                                                                                                                                                                                                                                                                                                                                 |
| 2026-12-18 | V4 演进: 对齐 10 项内置插件 (`LoadedPlugins` 零加载 + `builtin.crosshair` 默认关闭), 拆分为独立 `builtin.sticker` (`K`) 与全量 Unicode Emoji 选择器 `builtin.emoji` (`E`), 补全手绘双向箭头/直线、`builtin.shape` (`B`)、`builtin.text` (`T`, 13 语种 IME + CoreText RTL)、纯矢量图标次级工具条、绘图过程持续显示 Toolbar、标注缩放手柄与悬停即时手形/Resize 光标、双锚点放大镜 `LoupeDragMode::Content` 及 `highlight_outline` 默认关闭 (对应 [ADR 0045](../adrs/0045-snap-zero-load-presets-and-native-settings.md)–[0047](../adrs/0047-snap-sketch-sticker-annotations-and-loupe-v2.md)) |
| 2026-12-18 | V5 演进: 扩展至 12 项内置插件, 新增本地离线 Apple Vision OCR `builtin.ocr` (`O`) 与滚动截长图 `builtin.scroll` (`L`), `builtin.sticker` 新增 Skitch 360° 指向贴纸, `builtin.highlight` 次级条升级为纯图标+连续圆角滑块并移除设置中的独立轮廓开关 (对应 [ADR 0048](../adrs/0048-snap-native-pin-scroll-ocr-and-lossless-formats.md))                                                                                                                                                                                                                                                         |
| 2026-12-18 | V6 演进: 扩充至 18 项内置插件并加固零加载边界, 新增 `builtin.marker` (`D`, 含 100% 本地离线智能文本行识别与多行原子吸附)、`builtin.counter` (`N`)、`builtin.backdrop` (`W`)、`builtin.aspect`、`builtin.pixel_snap` (`F`) 与独立无损压缩导出插件 `builtin.optimize` (`Shift+S`, `ExportOptimizePlugin`, 未启用时隐藏 `SaveOptimized` 并回退内核标准编码), `ShapeAnnotate` 增加实心模式, 在编码前即刻隐藏叠加窗, 完备 Pin 悬停控制/`Esc` 全关与滚动长截屏主动权限引导 (对应 [ADR 0049](../adrs/0049-snap-kernel-plugin-isolation-v6-closed-loop.md))                                         |
