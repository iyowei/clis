/**
 * `sweep init` 输入解析与路径/目录锚点前置校验原语 (中英双语)。
 */
import { join, posix, resolve, win32 } from 'node:path';

import { type Locale, resolveSafeHomeDir, t } from '@iyowei/cli-i18n';
import {
  POSIX_STYLE,
  type PresetsMap,
  WIN32_STYLE,
  createDefaultPresets,
  isFilesystemRootBody,
  isPresetName,
} from '@iyowei/sweep';

import { sanitizeLine } from './render.ts';

const WHITESPACE = /\s/;

function expandHome(token: string, home: string): string {
  if (home.trim() === '') return token;
  if (token === '~') return home;
  if (token.startsWith('~/') || token.startsWith('~\\'))
    return join(home, token.slice(2));
  return token;
}

/** 找出在缺少有效家目录时无法展开的 `~` 路径项 (阻断退化为 process.cwd()) */
export function findUnexpandableTildeTokens(
  answer: string,
  home: string,
): string[] {
  if (home.trim() !== '') return [];
  return splitAnswer(answer).filter(
    (token) =>
      token === '~' || token.startsWith('~/') || token.startsWith('~\\'),
  );
}

export function splitAnswer(answer: string): string[] {
  const items: string[] = [];
  let current = '';
  let openQuote: string | null = null;

  for (let index = 0; index < answer.length; index += 1) {
    const char = answer[index]!;
    if (openQuote !== null) {
      if (char === openQuote) {
        openQuote = null;
        continue;
      }
      current += char;
      continue;
    }
    if (char === '"' || char === "'") {
      if (answer.indexOf(char, index + 1) !== -1) {
        openQuote = char;
        continue;
      }
      current += char;
      continue;
    }
    if (char === ',' || char === '，' || WHITESPACE.test(char)) {
      if (current.length > 0) items.push(current);
      current = '';
      continue;
    }
    current += char;
  }

  if (current.length > 0) items.push(current);
  return items;
}

export function parsePathList(
  answer: string | null,
  fallback: string[],
  home: string = resolveSafeHomeDir(),
): string[] {
  if (answer === null) return [...fallback];
  const items = [
    ...new Set(
      splitAnswer(answer).map((token) => resolve(expandHome(token, home))),
    ),
  ];
  return items.length > 0 ? items : [...fallback];
}

export function parseNameList(
  answer: string | null,
  fallback: string[],
): string[] {
  if (answer === null) return [...fallback];
  const items = splitAnswer(answer);
  return items.length > 0 ? items : [...fallback];
}

export function parsePresetList(
  answer: string | null,
  fallback: PresetsMap = createDefaultPresets(),
): { ok: true; presets: PresetsMap } | { ok: false; invalid: string[] } {
  if (answer === null) return { ok: true, presets: { ...fallback } };
  const items = splitAnswer(answer).map((item) => item.toLowerCase());
  if (items.length === 0) return { ok: true, presets: { ...fallback } };

  const invalid: string[] = [];
  const presets: PresetsMap = {};
  for (const item of items) {
    if (!isPresetName(item)) {
      invalid.push(item);
      continue;
    }
    presets[item] = {};
  }
  if (invalid.length > 0) return { ok: false, invalid };
  return { ok: true, presets };
}

/** 判定给定路径拼写是否为 Win32 盘符相对路径 (如 `C:` / `C:foo`, 非盘根绝对路径) */
export function isWinDriveRelativeRoot(rawRoot: string): boolean {
  return /^[A-Za-z]:(?![/\\])/.test(rawRoot.trim());
}

/** 判定给定路径拼写是否为任意平台的文件系统根目录 (如 /、C:\、C:\ 、\、\\srv\share\、\\?\UNC\srv\share\ 或 C:/C:foo 盘符相对根) */
export function isAnyFilesystemRoot(
  rawRoot: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  const trimmed = rawRoot.trim();
  if (trimmed === '') return false;
  if (isWinDriveRelativeRoot(trimmed)) return true;
  const isWinShape =
    /^(?:[A-Za-z]:[/\\]|\\|[\\/]{2,}[?.][\\/])/.test(trimmed) ||
    (platform === 'win32' && trimmed.startsWith('//'));
  return isFilesystemRootBody(trimmed, isWinShape ? WIN32_STYLE : POSIX_STYLE);
}

export interface RootCheckResult {
  missing: string[];
  notDir: string[];
  symlinked: { root: string; link: string }[];
  fsRoots: string[];
}

export async function checkRoots(
  roots: readonly string[],
  deps: {
    rootExists?: (path: string) => Promise<boolean>;
    rootIsDirectory: (path: string) => Promise<boolean>;
    firstSymlinkOnRoot: (root: string) => Promise<string | null>;
    platform?: NodeJS.Platform;
  },
): Promise<RootCheckResult> {
  const missing: string[] = [];
  const notDir: string[] = [];
  const symlinked: { root: string; link: string }[] = [];
  const fsRoots: string[] = [];

  for (const root of roots) {
    if (isAnyFilesystemRoot(root, deps.platform)) {
      fsRoots.push(root);
      continue;
    }
    if (deps.rootExists !== undefined && !(await deps.rootExists(root))) {
      missing.push(root);
      continue;
    }
    const link = await deps.firstSymlinkOnRoot(root);
    if (link !== null) {
      symlinked.push({ root, link });
      continue;
    }
    if (!(await deps.rootIsDirectory(root))) {
      if (deps.rootExists !== undefined) notDir.push(root);
      else missing.push(root);
    }
  }
  return { missing, notDir, symlinked, fsRoots };
}

/** 将扫描根校验失败结果格式化为中英双语错误行列表 */
export function formatRootCheckErrors(
  res: RootCheckResult,
  locale: Locale,
): string[] {
  const lines: string[] = [];
  for (const path of res.fsRoots) {
    lines.push(
      t(
        locale,
        `不能使用文件系统根目录作为扫描根: ${sanitizeLine(path)}`,
        `Cannot use filesystem root directory as scan root: ${sanitizeLine(path)}`,
      ),
    );
  }
  for (const path of res.missing) {
    lines.push(
      t(
        locale,
        `根不存在: ${sanitizeLine(path)}`,
        `Root does not exist: ${sanitizeLine(path)}`,
      ),
    );
  }
  for (const path of res.notDir) {
    lines.push(
      t(
        locale,
        `根不是目录: ${sanitizeLine(path)}`,
        `Root is not a directory: ${sanitizeLine(path)}`,
      ),
    );
  }
  for (const item of res.symlinked) {
    lines.push(
      t(
        locale,
        `根锚点链上有符号链接: ${sanitizeLine(item.link)} (根: ${sanitizeLine(item.root)}); 删除侧要求真实路径, 请改写为不含符号链接的形态`,
        `Root contains symlink on anchor chain: ${sanitizeLine(item.link)} (root: ${sanitizeLine(item.root)}); use a real directory path`,
      ),
    );
  }
  return lines;
}

/** 判定配置路径是否为非法目录/点段写法 (尾斜杠或末段 `.` / `..`, 严格按目标平台分隔符解析) */
export function hasInvalidConfigLeaf(
  rawPath: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  const trimmed = rawPath.trim();
  const trailingSep = platform === 'win32' ? /[\\/]$/ : /\/$/;
  const dotLeaf = platform === 'win32' ? /(?:^|[\\/])\.\.?$/ : /(?:^|\/)\.\.?$/;
  return trimmed === '' || trailingSep.test(trimmed) || dotLeaf.test(trimmed);
}

/** 折叠配置目标路径 (仅在原始未折叠软链锚点校验通过后调用, 严格按目标平台分隔符语义处理) */
export function collapseConfigPath(
  rawPath: string,
  platform: NodeJS.Platform = process.platform,
): string {
  const trimmed = rawPath.trim();
  if (trimmed === '') return trimmed;
  if (platform === 'win32') {
    if (win32.isAbsolute(trimmed)) return win32.normalize(trimmed);
    return process.platform === 'win32'
      ? win32.resolve(trimmed)
      : win32.normalize(trimmed);
  }
  if (trimmed.startsWith('/')) return posix.normalize(trimmed);
  return resolve(trimmed);
}

export interface TargetWritableOptions {
  configPath: string;
  configIsDirectory?: (path: string) => Promise<boolean>;
  firstSymlinkOnTarget: (target: string) => Promise<string | null>;
  firstNonDirAncestor?: (target: string) => Promise<string | null>;
  reportError: (line: string) => void;
  locale: Locale;
  configIsNonRegular?: (path: string) => Promise<boolean>;
  platform?: NodeJS.Platform;
}

export async function checkTargetWritable(
  options: TargetWritableOptions,
): Promise<boolean> {
  const {
    configPath,
    configIsDirectory,
    firstSymlinkOnTarget,
    firstNonDirAncestor,
    reportError,
    locale,
    configIsNonRegular,
    platform = process.platform,
  } = options;
  const trimmed = configPath.trim();
  if (trimmed === '') {
    reportError(
      t(
        locale,
        '无法解析默认配置文件路径 (缺少有效绝对家目录); 请通过 --config <file> 或 SWEEP_CONFIG 指定路径',
        'Unable to resolve default configuration path (no valid absolute home directory); pass --config <file> or set SWEEP_CONFIG',
      ),
    );
    return false;
  }
  if (hasInvalidConfigLeaf(trimmed, platform)) {
    reportError(
      t(
        locale,
        `配置路径不能以斜杠或 . / .. 目录段结尾: ${sanitizeLine(configPath)}`,
        `Config path cannot end with a slash or '.' / '..' segment: ${sanitizeLine(configPath)}`,
      ),
    );
    return false;
  }
  const link = await firstSymlinkOnTarget(trimmed);
  if (link !== null) {
    reportError(
      t(
        locale,
        `配置路径锚点链上有符号链接: ${sanitizeLine(link)} (配置: ${sanitizeLine(configPath)}); 写入会跟随符号链接改写其目标, 请改写为不含符号链接的真实路径`,
        `Config path contains a symlink on its anchor chain: ${sanitizeLine(link)} (config: ${sanitizeLine(configPath)}); use a real path`,
      ),
    );
    return false;
  }
  if (firstNonDirAncestor !== undefined) {
    const badAnc = await firstNonDirAncestor(trimmed);
    if (badAnc !== null) {
      reportError(
        t(
          locale,
          `配置路径祖先不是目录, 无法写入: ${sanitizeLine(badAnc)} (配置: ${sanitizeLine(configPath)})`,
          `Config path ancestor is not a directory: ${sanitizeLine(badAnc)} (config: ${sanitizeLine(configPath)})`,
        ),
      );
      return false;
    }
  }
  const effectivePath = collapseConfigPath(trimmed, platform);
  if (effectivePath !== trimmed) {
    const collapsedLink = await firstSymlinkOnTarget(effectivePath);
    if (collapsedLink !== null) {
      reportError(
        t(
          locale,
          `配置路径锚点链上有符号链接: ${sanitizeLine(collapsedLink)} (配置: ${sanitizeLine(configPath)}); 写入会跟随符号链接改写其目标, 请改写为不含符号链接的真实路径`,
          `Config path contains a symlink on its anchor chain: ${sanitizeLine(collapsedLink)} (config: ${sanitizeLine(configPath)}); use a real path`,
        ),
      );
      return false;
    }
  }
  if (
    configIsDirectory !== undefined &&
    (await configIsDirectory(effectivePath))
  ) {
    reportError(
      t(
        locale,
        `配置路径是既有目录, 无法写入文件: ${sanitizeLine(configPath)}; 请用 --config 指定文件路径或先移走该目录`,
        `Config path is an existing directory: ${sanitizeLine(configPath)}; pass --config <file> or move the directory`,
      ),
    );
    return false;
  }
  if (
    configIsNonRegular !== undefined &&
    (await configIsNonRegular(effectivePath))
  ) {
    reportError(
      t(
        locale,
        `配置路径不是普通文件, 无法写入: ${sanitizeLine(configPath)}`,
        `Config path must be a regular file: ${sanitizeLine(configPath)}`,
      ),
    );
    return false;
  }
  return true;
}
