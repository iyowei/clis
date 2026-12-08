/**
 * 包内置模板资产定位与点号载体文件名还原, 供 `generate.ts` / `emit-*.ts` 及 `redd-cli` 调用。
 * 向上逐级 (最多 8 层) 查找同时含 `package.json` 与模板锚点 (`assets/template` 或 `template`) 的包根,
 * 兼容源码态、API 产物态、CLI 打包态与 npm 装包态; 通过 `ASSET_CARRIERS` 避免点号模板文件被包管理器剔除。
 */
import { randomBytes } from 'node:crypto';
import {
  closeSync,
  existsSync,
  openSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import {
  basename,
  dirname,
  isAbsolute,
  join,
  relative,
  resolve,
} from 'node:path';
import { fileURLToPath } from 'node:url';

import { type ReddLocale, loc } from './locale.ts';
import { assertSafeStateFile } from './state.ts';
import { ConfigError } from './types.ts';

/**
 * 真实模板文件名 -> 发行资产载体文件名映射 (单源定义, 构建与生成两端共用):
 * 防止 npm / yarn / pnpm / bun 打包或解包时剔除 .helmignore / .env.tmpl / .env.secrets.tmpl。
 */
export const ASSET_CARRIERS: Readonly<Record<string, string>> = {
  '.env.tmpl': 'env.tmpl',
  '.env.secrets.tmpl': 'env.secrets.tmpl',
  '.helmignore': '_helmignore',
};

const MAX_PACKAGE_ASCENT = 8;

const hasBuiltTemplateAnchor = (dir: string): boolean =>
  existsSync(join(dir, 'assets/manifest.json')) &&
  existsSync(join(dir, 'assets/template/podman/podman-compose.yml.tmpl')) &&
  existsSync(join(dir, 'assets/template/helm/Chart.yaml'));

const hasSourceTemplateAnchor = (dir: string): boolean =>
  existsSync(join(dir, 'template/podman/podman-compose.yml.tmpl')) &&
  existsSync(join(dir, 'template/helm/Chart.yaml'));

const hasTemplateDir = (dir: string): boolean =>
  hasBuiltTemplateAnchor(dir) || hasSourceTemplateAnchor(dir);

/**
 * 从 `moduleUrl` 所在目录向上逐级 (最多 8 层) 查找包根目录:
 * 优先命中同时含 `package.json` 与模板锚点 (`assets/template` 或 `template`) 的目录,
 * 否则回退到最近的 `package.json` 所在目录或上一级目录。
 */
export const resolvePackageRoot = (
  moduleUrl: string = import.meta.url,
): string => {
  const startDir = dirname(fileURLToPath(moduleUrl));
  let cur = startDir;
  let nearestPkgDir: string | null = null;

  for (let depth = 0; depth < MAX_PACKAGE_ASCENT; depth += 1) {
    if (existsSync(join(cur, 'package.json'))) {
      if (nearestPkgDir === null) nearestPkgDir = cur;
      if (hasTemplateDir(cur)) return cur;
    }
    const parent = dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }

  return nearestPkgDir ?? resolve(startDir, '..');
};

/**
 * 解析模板根目录 (优先级: `overrideDir` > 环境变量 `REDD_TEMPLATE_DIR` > 构建资产 `assets/template` > 源码 `template`)。
 */
export const resolveTemplateRoot = (
  overrideDir?: string,
  moduleUrl: string = import.meta.url,
  locale?: ReddLocale,
): string => {
  const trimmedOverride = overrideDir?.trim();
  if (trimmedOverride) return resolve(trimmedOverride);
  const envDir = process.env.REDD_TEMPLATE_DIR?.trim();
  if (envDir) return resolve(envDir);

  const pkgRoot = resolvePackageRoot(moduleUrl);
  const builtAssetsDir = join(pkgRoot, 'assets/template');
  if (hasBuiltTemplateAnchor(pkgRoot)) {
    return builtAssetsDir;
  }
  const sourceTemplateDir = join(pkgRoot, 'template');
  if (hasSourceTemplateAnchor(pkgRoot)) {
    return sourceTemplateDir;
  }
  throw new Error(
    loc(
      locale,
      `找不到 redd 模板资产目录 (已检查 ${builtAssetsDir}), 请重新安装 @iyowei/redd 或执行 bun run build`,
      `Template assets directory not found (checked ${builtAssetsDir}); reinstall @iyowei/redd or run 'bun run build'`,
    ),
  );
};

const WIN32_DRIVE_PREFIX_RE = /^[A-Za-z]:/;

const parseSafeTemplateSegments = (
  realFileName: string,
  locale?: ReddLocale,
): string[] => {
  if (
    realFileName.trim() === '' ||
    realFileName.includes('\0') ||
    realFileName.startsWith('/') ||
    realFileName.startsWith('\\') ||
    WIN32_DRIVE_PREFIX_RE.test(realFileName)
  ) {
    throw new ConfigError(
      loc(
        locale,
        `非法模板文件名 (禁止空路径、绝对路径、盘符前缀或 NUL 字节): ${realFileName}`,
        `Invalid template file name (must not be empty, absolute, drive-prefixed, or contain NUL): ${realFileName}`,
      ),
    );
  }
  const segments = realFileName.split(/[/\\]+/);
  if (
    segments.some((seg) => seg === '' || seg === '.' || seg === '..') ||
    segments.length === 0
  ) {
    throw new ConfigError(
      loc(
        locale,
        `非法模板文件名 (禁止路径穿越或空段): ${realFileName}`,
        `Invalid template file name (path traversal or empty segment is forbidden): ${realFileName}`,
      ),
    );
  }
  return segments;
};

const assertContainedInDir = (
  subDir: string,
  candidatePath: string,
  realFileName: string,
  locale?: ReddLocale,
): string => {
  const baseAbs = resolve(subDir);
  const targetAbs = resolve(candidatePath);
  const rel = relative(baseAbs, targetAbs);
  if (
    rel === '' ||
    rel === '..' ||
    rel.startsWith('../') ||
    rel.startsWith('..\\') ||
    isAbsolute(rel)
  ) {
    throw new ConfigError(
      loc(
        locale,
        `模板路径逃逸出模板目录: ${realFileName}`,
        `Template path escapes template directory: ${realFileName}`,
      ),
    );
  }
  return candidatePath;
};

/**
 * 解析模板目录中的物理文件路径: 优先匹配无点载体文件名 (`assets/template/`), 回退匹配原始文件名 (`template/`)。
 * 入参校验拦截空路径、绝对路径、盘符前缀 (`C:`)、NUL 字节、空段与 `.`/`..` 路径穿越, 并确认解析结果未逃逸 `subDir` (违规均抛 `ConfigError`)。
 */
export const resolveTemplateFilePath = (
  subDir: string,
  realFileName: string,
  locale?: ReddLocale,
): string => {
  const segments = parseSafeTemplateSegments(realFileName, locale);
  const lastIdx = segments.length - 1;
  const carrierName = ASSET_CARRIERS[segments[lastIdx]!];
  if (carrierName) {
    const carrierSegments = [...segments.slice(0, lastIdx), carrierName];
    const carrierPath = assertContainedInDir(
      subDir,
      join(subDir, ...carrierSegments),
      realFileName,
      locale,
    );
    if (existsSync(carrierPath)) return carrierPath;
  }
  return assertContainedInDir(
    subDir,
    join(subDir, ...segments),
    realFileName,
    locale,
  );
};

/**
 * 以 UTF-8 读取模板文件内容; 经 `resolveTemplateFilePath` 完成载体文件名还原,
 * 并拦截空路径、绝对路径、盘符前缀、NUL 字节、空段与路径穿越 (违规抛 `ConfigError`)。
 */
export const readTemplateFile = (
  subDir: string,
  realFileName: string,
  locale?: ReddLocale,
): string =>
  readFileSync(resolveTemplateFilePath(subDir, realFileName, locale), 'utf8');

/**
 * 安全复制模板文件到 `targetPath`:
 * - 目标侧先经 `assertSafeStateFile` 守卫目标路径与祖先链, 拦截符号链接与非常规文件 (违规抛 `ConfigError`);
 * - 源侧经 `resolveTemplateFilePath` 拦截路径穿越、空段、NUL 与盘符前缀 (违规抛 `ConfigError`);
 * - 写盘采用同目录唯一临时文件 + `wx` 排他创建 (`0o644`) + `renameSync` 原子替换, 失败自动清理临时文件。
 */
export const copyTemplateFile = (
  subDir: string,
  realFileName: string,
  targetPath: string,
  locale?: ReddLocale,
): void => {
  assertSafeStateFile(targetPath, locale);
  const content = readFileSync(
    resolveTemplateFilePath(subDir, realFileName, locale),
  );
  const dir = dirname(targetPath);
  const tmpPath = join(
    dir,
    `.${basename(targetPath)}.${String(process.pid)}.${randomBytes(6).toString('hex')}.tmp`,
  );
  let fd: number | null = null;
  try {
    fd = openSync(tmpPath, 'wx', 0o644);
    writeFileSync(fd, content);
    closeSync(fd);
    fd = null;
    renameSync(tmpPath, targetPath);
  } catch (err) {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch {
        // ignore close failure
      }
    }
    rmSync(tmpPath, { force: true });
    throw err;
  }
};

/**
 * 从 `moduleUrl` 所在目录向上查找最近的 `package.json` (最多 8 层) 并返回其 `version` 字符串;
 * 未找到、字段缺失或 JSON 损坏时安全回退 `'0.1.0'`。
 */
export const readPackageVersion = (
  moduleUrl: string = import.meta.url,
): string => {
  const startDir = dirname(fileURLToPath(moduleUrl));
  let cur = startDir;
  for (let depth = 0; depth < MAX_PACKAGE_ASCENT; depth += 1) {
    const pkgPath = join(cur, 'package.json');
    if (existsSync(pkgPath)) {
      try {
        const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
          version?: unknown;
        };
        if (
          typeof parsed.version === 'string' &&
          parsed.version.trim() !== ''
        ) {
          return parsed.version.trim();
        }
      } catch {
        // 损坏的 package.json 回退默认版本
      }
      return '0.1.0';
    }
    const parent = dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  return '0.1.0';
};
