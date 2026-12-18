/**
 * VHS `.tape` 文件解析、高清参数重写与免 `.tape` 命令列表脚本生成器。
 */
import { ReelError, loc } from './errors.ts';
import type { ParsedTapeInfo, ReelLocale, ResolvedLayout } from './types.ts';

const STRIPPED_SETTINGS: ReadonlySet<string> = new Set([
  'width',
  'height',
  'padding',
  'margin',
  'marginfill',
  'borderradius',
  'windowbar',
  'windowbarsize',
  'fontsize',
  'framerate',
  'theme',
  'shell',
  'fontfamily',
  'typingspeed',
  'cursorblink',
]);

function unquoteTapeValue(raw: string): string {
  const trimmed = raw.trim();
  if (
    (trimmed.startsWith('"') && trimmed.endsWith('"')) ||
    (trimmed.startsWith("'") && trimmed.endsWith("'"))
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

/** 将普通字符串安全编码为 VHS 指令字面量 (优先单引号/双引号/反引号避开嵌套冲突) */
export function quoteTapeString(value: string): string {
  if (/[\r\n\0]/.test(value)) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      'Tape string value must not contain newlines or NUL bytes',
    );
  }
  // VHS 词法器不支持引号内的反斜杠转义 (\"), 因此必须选择值中未出现的分隔符;
  // 三者同时出现时无法用单个 VHS 字面量无损表示, fail-closed 拒绝以免引号逃逸注入额外指令。
  for (const delimiter of ['"', "'", '`'] as const) {
    if (!value.includes(delimiter)) {
      return `${delimiter}${value}${delimiter}`;
    }
  }
  throw new ReelError(
    'INVALID_ARGUMENT',
    'Tape string value must not contain all three VHS quote characters (" , \' , `)',
  );
}

/** 将字符串编码为 POSIX shell ANSI-C 字面量 ($'...'): 全部字节以 \xHH 表示, 杜绝 $()/反引号/引号注入 */
function shellAnsiCString(value: string): string {
  const bytes = Buffer.from(value, 'utf8');
  let encoded = "$'";
  for (const byte of bytes) {
    encoded += `\\x${byte.toString(16).padStart(2, '0')}`;
  }
  return `${encoded}'`;
}

/** 解析现有 `.tape` 内容, 提取设置项、原 Output 与核心动作流 */
export function parseTapeContent(
  rawContent: string,
  locale?: ReelLocale,
): ParsedTapeInfo {
  const lines = rawContent.replace(/\r\n?/g, '\n').split('\n');
  let theme: string | undefined;
  let shell: string | undefined;
  let fontFamily: string | undefined;
  let fontSize: number | undefined;
  let backdropColor: string | undefined;
  let typingSpeed: string | undefined;
  let cursorBlink: boolean | undefined;
  const originalOutputs: string[] = [];
  const bodyLines: string[] = [];

  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;

    const outMatch = /^Output\s+(.+)$/i.exec(trimmed);
    if (outMatch) {
      originalOutputs.push(unquoteTapeValue(outMatch[1]!));
      continue;
    }

    const setMatch = /^Set\s+([A-Za-z][A-Za-z0-9]*)\s+(.+)$/i.exec(trimmed);
    if (setMatch) {
      const key = setMatch[1]!.toLowerCase();
      const val = unquoteTapeValue(setMatch[2]!);
      if (key === 'theme') theme = val;
      else if (key === 'shell') shell = val;
      else if (key === 'fontfamily') fontFamily = val;
      else if (key === 'marginfill') backdropColor = val;
      else if (key === 'typingspeed') typingSpeed = val;
      else if (key === 'cursorblink')
        cursorBlink = val.toLowerCase() === 'true';
      else if (key === 'fontsize') {
        const parsed = Number.parseInt(val, 10);
        if (Number.isInteger(parsed)) fontSize = parsed;
      }
      if (STRIPPED_SETTINGS.has(key)) continue;
    }

    bodyLines.push(line);
  }

  if (bodyLines.length === 0) {
    throw new ReelError(
      'TAPE_PARSE_ERROR',
      loc(
        locale,
        '输入 .tape 文件未包含任何可执行的录制指令 (如 Type / Enter / Sleep)',
        'Input .tape file contains no executable recording instructions (such as Type, Enter, or Sleep)',
      ),
    );
  }

  return {
    ...(theme !== undefined ? { theme } : {}),
    ...(shell !== undefined ? { shell } : {}),
    ...(fontFamily !== undefined ? { fontFamily } : {}),
    ...(fontSize !== undefined ? { fontSize } : {}),
    ...(backdropColor !== undefined ? { backdropColor } : {}),
    ...(typingSpeed !== undefined ? { typingSpeed } : {}),
    ...(cursorBlink !== undefined ? { cursorBlink } : {}),
    originalOutputs,
    bodyLines,
  };
}

/** 校验 VHS 时长字符串 (如 `50ms`, `2.2s`, `1500ms`) */
export function validateTapeDuration(
  raw: string,
  flagName: string,
  locale?: ReelLocale,
): string {
  const trimmed = raw.trim();
  if (!/^\d+(?:\.\d+)?(?:ms|s|m)$/.test(trimmed)) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `非法时长 ${flagName}="${raw}": 须为类似 50ms / 2.2s 的格式`,
        `Invalid duration ${flagName}="${raw}": expected format such as 50ms or 2.2s`,
      ),
    );
  }
  return trimmed;
}

/** 生成用于录出无损 PNG 帧目录的最终 VHS `.tape` 文本 */
export function buildVhsFramesTape(opts: {
  readonly framesDir: string;
  readonly layout: ResolvedLayout;
  readonly fps: number;
  readonly shell: string;
  readonly fontFamily: string;
  readonly theme: string;
  readonly typingSpeed: string;
  readonly cursorBlink: boolean;
  readonly bodyLines: readonly string[];
}): string {
  // VHS 目录输出必须以斜杠结尾, Windows 下也统一正斜杠避免转义坑
  const normalizedDir = opts.framesDir
    .replaceAll('\\', '/')
    .replace(/\/+$/, '');
  const headerLines = [
    `Output ${quoteTapeString(`${normalizedDir}/`)}`,
    '',
    `Set Shell ${quoteTapeString(opts.shell)}`,
    `Set FontFamily ${quoteTapeString(opts.fontFamily)}`,
    `Set FontSize ${String(opts.layout.fontSize)}`,
    `Set Width ${String(opts.layout.winWidth)}`,
    `Set Height ${String(opts.layout.winHeight)}`,
    `Set Padding ${String(opts.layout.padding)}`,
    'Set Margin 0',
    ...(opts.layout.chrome === 'macos'
      ? [
          `Set BorderRadius ${String(opts.layout.borderRadius)}`,
          'Set WindowBar Colorful',
          `Set WindowBarSize ${String(opts.layout.barHeight)}`,
        ]
      : ['Set BorderRadius 0']),
    `Set Theme ${quoteTapeString(opts.theme)}`,
    `Set Framerate ${String(opts.fps)}`,
    `Set TypingSpeed ${opts.typingSpeed}`,
    `Set CursorBlink ${opts.cursorBlink ? 'true' : 'false'}`,
    '',
  ];

  return `${[...headerLines, ...opts.bodyLines].join('\n')}\n`;
}

/** 为 `--cmd` 免 `.tape` 模式生成动作指令体 */
export function buildCommandsBodyLines(opts: {
  readonly commands: readonly string[];
  readonly setup?: readonly string[];
  readonly teardown?: readonly string[];
  readonly shell: string;
  readonly prompt?: string;
  readonly sleep: string;
  readonly endSleep: string;
  readonly locale?: ReelLocale;
}): string[] {
  if (opts.commands.length === 0) {
    throw new ReelError(
      'INVALID_ARGUMENT',
      loc(
        opts.locale,
        '请至少指定一条 --cmd 命令或提供一个 .tape 文件',
        'Provide at least one --cmd command or a .tape file path',
      ),
    );
  }
  const lines: string[] = [];
  const promptText = opts.prompt ?? '❯ ';
  const shellLower = opts.shell.trim().toLowerCase();

  lines.push('Hide');
  for (const cmd of opts.setup ?? []) {
    if (!cmd.trim()) continue;
    lines.push(`Type ${quoteTapeString(cmd)}`);
    lines.push('Enter');
  }

  if (shellLower === 'zsh') {
    const zshPrompt = opts.prompt !== undefined ? opts.prompt : '%F{cyan}❯%f ';
    lines.push(
      `Type ${quoteTapeString(`unsetopt prompt_subst 2>/dev/null && PROMPT=${shellAnsiCString(zshPrompt)} && clear`)}`,
    );
    lines.push('Enter');
  } else if (shellLower === 'bash') {
    lines.push(
      `Type ${quoteTapeString(`shopt -u promptvars 2>/dev/null && PS1=${shellAnsiCString(promptText)} && clear`)}`,
    );
    lines.push('Enter');
  } else {
    lines.push('Type "clear"');
    lines.push('Enter');
  }
  lines.push('Sleep 300ms');
  lines.push('Show');
  lines.push('');
  lines.push('Sleep 150ms');

  for (let i = 0; i < opts.commands.length; i += 1) {
    const cmd = opts.commands[i]!;
    const isLast = i === opts.commands.length - 1;
    lines.push(`Type ${quoteTapeString(cmd)}`);
    lines.push('Enter');
    lines.push(`Sleep ${isLast ? opts.endSleep : opts.sleep}`);
    if (!isLast) lines.push('');
  }

  const cleanTeardown = (opts.teardown ?? []).filter((s) => s.trim() !== '');
  if (cleanTeardown.length > 0) {
    lines.push('');
    lines.push('Hide');
    for (const cmd of cleanTeardown) {
      lines.push(`Type ${quoteTapeString(cmd)}`);
      lines.push('Enter');
    }
  }

  return lines;
}
