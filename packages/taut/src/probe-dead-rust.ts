/**
 * Rust Cargo.toml 静态冗余 feature 与 default-features 膨胀体检 (供 `dead` 维度探针调用)。
 */
import { join } from 'node:path';

import { safeReadText, walkProjectFiles } from './detect.ts';
import { msg } from './types.ts';
import type { TautFinding, TautLocale } from './types.ts';

const SYMBOL_FEATURE_CRATE_RE =
  /^(?:objc2-[a-z0-9-]+|windows|windows-sys|windows-core)$/;

const MULTI_CODEC_IMAGE_CRATES = new Set(['image']);

const IMAGE_CODEC_PATTERNS: ReadonlyArray<readonly [string, RegExp]> = [
  ['png', /\b(?:ImageFormat::Png|PngEncoder|PngDecoder|\.png\b)/i],
  ['jpeg', /\b(?:ImageFormat::Jpeg|JpegEncoder|JpegDecoder|\.jpe?g\b)/i],
  ['webp', /\b(?:ImageFormat::WebP|WebPEncoder|WebPDecoder|\.webp\b)/i],
  ['gif', /\b(?:ImageFormat::Gif|GifEncoder|GifDecoder|\.gif\b)/i],
  ['bmp', /\b(?:ImageFormat::Bmp|BmpEncoder|BmpDecoder|\.bmp\b)/i],
  ['tiff', /\b(?:ImageFormat::Tiff|TiffEncoder|TiffDecoder|\.tiff?\b)/i],
  ['avif', /\b(?:ImageFormat::Avif|AvifEncoder|AvifDecoder|\.avif\b)/i],
  ['ico', /\b(?:ImageFormat::Ico|IcoEncoder|IcoDecoder|\.ico\b)/i],
];

function hasTomlIgnore(
  lines: readonly string[],
  lineIdx: number,
  rule: string,
): boolean {
  const check = (line: string | undefined): boolean => {
    if (!line) return false;
    const match = /#\s*taut-ignore(?:\s*:\s*([a-z0-9/_, -]+))?/i.exec(line);
    if (!match) return false;
    const listed = match[1]?.trim();
    if (!listed) return true;
    return listed.split(/[,\s]+/).some((tok) => tok === rule || tok === '*');
  };
  return check(lines[lineIdx]) || check(lines[lineIdx - 1]);
}

function isSymbolFeatureName(feature: string): boolean {
  return (
    /^(?:NS|CG|CF|CA|CI|CL|CV|MT|MTL|VN|AX|UI|WK|SC|UT|AV|CM)[A-Z][A-Za-z0-9]+$/.test(
      feature,
    ) || /^Win32_[A-Za-z0-9_]+$/.test(feature)
  );
}

function collectUnusedSymbolFeatures(params: {
  readonly crateName: string;
  readonly decl: string;
  readonly startLine: number;
  readonly allRustSource: string;
  readonly locale: TautLocale;
  readonly findings: TautFinding[];
}): void {
  const { crateName, decl, startLine, allRustSource, locale, findings } =
    params;
  const featArrayMatch = /features\s*=\s*\[([\s\S]*?)\]/.exec(decl);
  if (!featArrayMatch?.[1]) return;

  for (const m of featArrayMatch[1].matchAll(/"([^"]+)"/g)) {
    const feat = m[1]!;
    if (!isSymbolFeatureName(feat)) continue;
    const symbolRe = new RegExp(`\\b${feat}\\b`);
    if (symbolRe.test(allRustSource)) continue;
    findings.push({
      id: `dead:unused-feature:${crateName}:${feat}`,
      dimension: 'dead',
      severity: 'warn',
      rule: 'dead/rust-unused-feature',
      file: 'Cargo.toml',
      line: startLine + 1,
      tool: 'taut-static-features',
      message: msg(
        locale,
        `依赖 "${crateName}" 声明的符号特性 "${feat}" 在源码中零引用`,
        `Declared feature symbol "${feat}" on "${crateName}" has 0 references in Rust sources`,
      ),
      hint: msg(
        locale,
        `从 Cargo.toml 移除未用特性 "${feat}" 以缩减编译与二进制体量`,
        `Remove unused feature "${feat}" from Cargo.toml to cut compile time and bloat`,
      ),
    });
  }
}

function checkDefaultFeaturesBloat(params: {
  readonly crateName: string;
  readonly decl: string;
  readonly startLine: number;
  readonly allRustSource: string;
  readonly locale: TautLocale;
  readonly findings: TautFinding[];
}): void {
  const { crateName, decl, startLine, allRustSource, locale, findings } =
    params;
  if (/default-features\s*=\s*false/.test(decl)) return;
  const usedCodecs = IMAGE_CODEC_PATTERNS.filter(([, re]) =>
    re.test(allRustSource),
  ).map(([name]) => name);
  if (usedCodecs.length > 1) return;

  const codecLabel = usedCodecs[0] ?? 'none';
  findings.push({
    id: `dead:default-features:${crateName}:${String(startLine + 1)}`,
    dimension: 'dead',
    severity: 'warn',
    rule: 'dead/rust-default-features-bloat',
    file: 'Cargo.toml',
    line: startLine + 1,
    tool: 'taut-static-features',
    message: msg(
      locale,
      `重型多编解码依赖 "${crateName}" 未关闭 default-features (源码仅涉及 ${codecLabel}), 会拖入全部未使用编解码器`,
      `Heavy multi-codec crate "${crateName}" keeps implicit default-features (sources only use: ${codecLabel}), pulling unused codecs`,
    ),
    hint: msg(
      locale,
      `改为 default-features = false 并仅显式启用实际用到的 codec 特性`,
      `Set default-features = false and enable only required codec features`,
    ),
  });
}

export function scanRustUnusedFeaturesAndDefaults(
  targetDir: string,
  locale: TautLocale,
): TautFinding[] {
  const cargoPath = join(targetDir, 'Cargo.toml');
  const cargoText = safeReadText(cargoPath);
  if (cargoText === null || /^\s*\[workspace\]/m.test(cargoText)) {
    return [];
  }

  const rsFiles = walkProjectFiles(targetDir, {
    extensions: new Set(['.rs']),
  });
  let allRustSource = '';
  for (const f of rsFiles) {
    const text = safeReadText(f.absPath);
    if (text !== null) {
      allRustSource += `\n${text}`;
    }
  }

  const findings: TautFinding[] = [];
  const lines = cargoText.split(/\r?\n/);
  let inDepsSection = false;

  for (let i = 0; i < lines.length; i += 1) {
    const trimmed = lines[i]!.trim();
    if (trimmed.length === 0 || trimmed.startsWith('#')) continue;

    const secMatch = /^\[([^\]]+)\]/.exec(trimmed);
    if (secMatch?.[1]) {
      const sec = secMatch[1].trim();
      inDepsSection =
        sec === 'dependencies' ||
        sec.endsWith('.dependencies') ||
        sec === 'build-dependencies' ||
        sec.endsWith('.build-dependencies');
      continue;
    }
    if (!inDepsSection) continue;

    const depNameMatch = /^([A-Za-z0-9_-]+)\s*=\s*(.*)$/.exec(trimmed);
    if (!depNameMatch?.[1]) continue;
    const crateName = depNameMatch[1];
    const startLine = i;
    let decl = trimmed;
    let braceBalance =
      (decl.match(/\{/g) ?? []).length - (decl.match(/\}/g) ?? []).length;
    let bracketBalance =
      (decl.match(/\[/g) ?? []).length - (decl.match(/\]/g) ?? []).length;
    while ((braceBalance > 0 || bracketBalance > 0) && i + 1 < lines.length) {
      i += 1;
      const nextLine = lines[i]!;
      decl += `\n${nextLine}`;
      braceBalance +=
        (nextLine.match(/\{/g) ?? []).length -
        (nextLine.match(/\}/g) ?? []).length;
      bracketBalance +=
        (nextLine.match(/\[/g) ?? []).length -
        (nextLine.match(/\]/g) ?? []).length;
    }

    if (
      SYMBOL_FEATURE_CRATE_RE.test(crateName) &&
      !hasTomlIgnore(lines, startLine, 'dead/rust-unused-feature')
    ) {
      collectUnusedSymbolFeatures({
        crateName,
        decl,
        startLine,
        allRustSource,
        locale,
        findings,
      });
    }

    if (
      MULTI_CODEC_IMAGE_CRATES.has(crateName) &&
      !hasTomlIgnore(lines, startLine, 'dead/rust-default-features-bloat')
    ) {
      checkDefaultFeaturesBloat({
        crateName,
        decl,
        startLine,
        allRustSource,
        locale,
        findings,
      });
    }
  }

  return findings;
}
