/**
 * `@iyowei/reel` 公开类型契约与常量定义。
 */

export type ReelLocale = 'zh' | 'en';

export type ReelFormat = 'mp4' | 'webm' | 'gif';

export type ResolutionPreset = '720p' | '1080p' | '1440p' | '4k';

export type WindowChrome = 'macos' | 'none';

export type EncoderPreset = 'ultrafast' | 'fast' | 'medium' | 'slow' | 'slower';

export type DemoLocaleSetting = 'system' | 'zh' | 'en';

export type ReelErrorCode =
  | 'INVALID_ARGUMENT'
  | 'INPUT_NOT_FOUND'
  | 'MISSING_DEPENDENCY'
  | 'TAPE_PARSE_ERROR'
  | 'OUTPUT_EXISTS'
  | 'VHS_FAILED'
  | 'FFMPEG_FAILED'
  | 'NO_FRAMES';

export interface RgbColor {
  readonly r: number;
  readonly g: number;
  readonly b: number;
}

export interface BuiltinThemeInfo {
  readonly name: string;
  readonly vhsTheme: string;
  readonly windowBg: string;
  readonly backdropBg: string;
}

export interface ResolutionSpec {
  readonly label: string;
  readonly width: number;
  readonly height: number;
}

export interface ResolvedLayout {
  readonly canvasWidth: number;
  readonly canvasHeight: number;
  readonly winWidth: number;
  readonly winHeight: number;
  readonly winLeft: number;
  readonly winTop: number;
  readonly padding: number;
  readonly barHeight: number;
  readonly borderRadius: number;
  readonly contentLeft: number;
  readonly contentTop: number;
  readonly contentWidth: number;
  readonly contentHeight: number;
  readonly fontSize: number;
  readonly chrome: WindowChrome;
  readonly shadow: boolean;
}

export interface ParsedTapeInfo {
  readonly theme?: string;
  readonly shell?: string;
  readonly fontFamily?: string;
  readonly fontSize?: number;
  readonly backdropColor?: string;
  readonly typingSpeed?: string;
  readonly cursorBlink?: boolean;
  readonly originalOutputs: readonly string[];
  readonly bodyLines: readonly string[];
}

export interface RenderReelOptions {
  /** 已有 VHS `.tape` 文件路径 (与 `commands` 二选一) */
  readonly tapeFile?: string;
  /** 免写 `.tape` 直接录制的命令列表 (与 `tapeFile` 二选一) */
  readonly commands?: readonly string[];
  /** `--cmd` 模式下的隐藏预置命令 (在 `Hide` 块中执行, 如环境变量或 alias) */
  readonly setup?: readonly string[];
  /** `--cmd` 模式下的隐藏收尾清理命令 */
  readonly teardown?: readonly string[];
  /** `--cmd` 模式下的终端提示符 (默认 zsh `❯ `) */
  readonly prompt?: string;
  /** `--cmd` 模式下每条命令执行后的停顿时长 (如 `'2.2s'`, 默认 `'2.2s'`) */
  readonly sleep?: string;
  /** `--cmd` 模式下最后一条命令执行后的停顿时长 (默认 `'2.6s'`) */
  readonly endSleep?: string;
  /** 输出文件路径列表 (支持 `.mp4` / `.webm` / `.gif`; `tapeFile` 模式下省略则默认输出同名 `.mp4`) */
  readonly outputs?: readonly string[];
  /** 输出分辨率预设 (`720p` | `1080p` | `1440p` | `4k`) 或 `WxH` (默认 `'1080p'`) */
  readonly resolution?: string;
  /** 目标帧率 (`10..60`, 默认 `30`) */
  readonly fps?: number;
  /** 窗口外框模式 (`'macos'` 居中浮窗 | `'none'` 无框全屏, 默认 `'macos'`) */
  readonly chrome?: WindowChrome;
  /** 是否在 macOS 浮窗下方渲染柔和投影与 1px 高光描边 (默认 `true`) */
  readonly shadow?: boolean;
  /** 终端配色主题 (优先覆写 `.tape` 中的 `Set Theme`, 默认 `'TokyoNight'`) */
  readonly theme?: string;
  /** 舞台背景色十六进制 (`#RRGGBB`, 默认按主题推导如 `'#0f111a'`) */
  readonly backdropColor?: string;
  /** 终端字体族 (覆写 `.tape` 中的 `Set FontFamily`) */
  readonly fontFamily?: string;
  /** 终端字号 px (省略则按目标画布分辨率自适应, 1080p 默认 `33`) */
  readonly fontSize?: number;
  /** 终端 Shell (覆写 `.tape` 中的 `Set Shell`) */
  readonly shell?: string;
  /** 敲字速度 (如 `'50ms'`) */
  readonly typingSpeed?: string;
  /** 是否允许光标闪烁 (默认 `false`) */
  readonly cursorBlink?: boolean;
  /** H.264 / VP9 CRF 质量参数 (`0..35`, 默认 `14`, 越小越清晰) */
  readonly crf?: number;
  /** libx264 编码速度预设 (默认 `'slow'`) */
  readonly preset?: EncoderPreset;
  /** 向录屏子进程透传的额外环境变量 */
  readonly env?: Readonly<Record<string, string>>;
  /** 为被录制命令设置的语言环境 (`'system'` | `'zh'` | `'en'`) */
  readonly demoLocale?: DemoLocaleSetting;
  /** 是否允许覆盖已存在的输出文件 (默认 `true`) */
  readonly overwrite?: boolean;
  /** 仅返回录制计划与生成的 `.tape` 内容, 不调用外部进程、不写磁盘 */
  readonly dryRun?: boolean;
  /** 调试用: 保留临时帧目录 */
  readonly keepTemp?: boolean;
  /** 执行工作目录 (默认 `process.cwd()`) */
  readonly cwd?: string;
  /** 错误与诊断消息语言 (默认 `'zh'`) */
  readonly locale?: ReelLocale;
}

export interface ExecOptions {
  readonly cwd: string;
  readonly env?: NodeJS.ProcessEnv;
  readonly timeoutMs?: number;
}

export interface ExecResult {
  readonly status: number | null;
  readonly stdout: string;
  readonly stderr: string;
  readonly error?: string;
}

export interface ReelDeps {
  readonly resolveBin?: (name: string) => string | null;
  readonly exec?: (
    binPath: string,
    args: readonly string[],
    opts: ExecOptions,
  ) => ExecResult;
  readonly now?: () => number;
  readonly platform?: NodeJS.Platform;
  readonly env?: NodeJS.ProcessEnv;
}

export interface ToolCheckEntry {
  readonly name: 'vhs' | 'ffmpeg' | 'ffprobe';
  readonly required: boolean;
  readonly found: boolean;
  readonly path: string | null;
  readonly version: string | null;
}

export interface ReelDoctorReport {
  readonly ok: boolean;
  readonly platform: NodeJS.Platform;
  readonly tools: {
    readonly vhs: ToolCheckEntry;
    readonly ffmpeg: ToolCheckEntry;
    readonly ffprobe: ToolCheckEntry;
  };
  readonly missingRequired: readonly ('vhs' | 'ffmpeg')[];
  readonly hints: readonly string[];
}

export interface OutputTargetPlan {
  readonly path: string;
  readonly format: ReelFormat;
}

export interface ReelPlan {
  readonly mode: 'tape' | 'commands';
  readonly sourceTapeFile: string | null;
  readonly layout: ResolvedLayout;
  readonly fps: number;
  readonly theme: string;
  readonly backdropColor: string;
  readonly fontFamily: string;
  readonly shell: string;
  readonly crf: number;
  readonly preset: EncoderPreset;
  readonly demoLocale: DemoLocaleSetting;
  readonly injectedEnvKeys: readonly string[];
  readonly outputs: readonly OutputTargetPlan[];
  readonly tapeContent: string;
}

export interface OutputArtifactInfo {
  readonly path: string;
  readonly format: ReelFormat;
  readonly sizeBytes: number;
  readonly width: number;
  readonly height: number;
  readonly fps: number;
  readonly durationSec: number | null;
  readonly codec: string | null;
  readonly pixFmt: string | null;
}

export interface RenderReelResult {
  readonly dryRun: boolean;
  readonly plan: ReelPlan;
  readonly frameCount: number;
  readonly elapsedMs: number;
  readonly tempDir: string | null;
  readonly artifacts: readonly OutputArtifactInfo[];
}
