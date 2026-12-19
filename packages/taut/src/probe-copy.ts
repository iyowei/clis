/**
 * `copy` 维度探针: 仅覆盖第三方 linter 盲区的 0 拷贝、CPU 拷贝流量与原生资源热边界静态检查。
 * 支持行内或上一行 `// taut-ignore` / `// taut-ignore: <rule>` (`# taut-ignore:` 于 TOML) 豁免。
 */
import { join } from 'node:path';

import { safeReadText, walkProjectFiles } from './detect.ts';
import { msg } from './types.ts';
import type {
  TautDimensionResult,
  TautFinding,
  TautLocale,
  TautStackId,
} from './types.ts';

const SOURCE_EXTS = new Set(['.rs', '.swift', '.ts', '.tsx', '.js', '.mjs']);

const HEAVY_FALLBACK_CRATES = ['xcap', 'arboard', 'fontdue'] as const;

function isTestFile(relPath: string): boolean {
  return (
    /(^|\/)(tests?|__tests__|benches)\//.test(relPath) ||
    /\.(test|spec)\.[cm]?[jt]sx?$/.test(relPath) ||
    relPath.endsWith('_test.rs')
  );
}

function hasIgnoreComment(
  lines: readonly string[],
  lineIdx: number,
  rule: string,
): boolean {
  const checkLine = (line: string | undefined): boolean => {
    if (!line) return false;
    const match = /(?:\/\/|#)\s*taut-ignore(?:\s*:\s*([a-z0-9/_, -]+))?/i.exec(
      line,
    );
    if (!match) return false;
    const listed = match[1]?.trim();
    if (!listed) return true;
    return listed.split(/[,\s]+/).some((tok) => tok === rule || tok === '*');
  };
  return checkLine(lines[lineIdx]) || checkLine(lines[lineIdx - 1]);
}

function scanRustFile(
  relPath: string,
  content: string,
  locale: TautLocale,
  findings: TautFinding[],
): void {
  const lines = content.split(/\r?\n/);
  let inCfgTest = false;
  let cfgTestDepth = 0;
  let loopDepth = 0;
  let inHotPollFn = false;
  let hotFnDepth = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i]!;
    const trimmed = line.trim();
    if (trimmed.startsWith('//')) continue;

    // 跳过 `#[cfg(test)] mod tests { ... }` 块
    if (!inCfgTest && trimmed.startsWith('#[cfg(test)]')) {
      inCfgTest = true;
      cfgTestDepth = 0;
    }
    const opens = (line.match(/\{/g) ?? []).length;
    const closes = (line.match(/\}/g) ?? []).length;

    if (inCfgTest) {
      cfgTestDepth += opens - closes;
      if (cfgTestDepth <= 0 && closes > 0) {
        inCfgTest = false;
      }
      continue;
    }

    if (
      !inHotPollFn &&
      /\bfn\s+[a-z0-9_]*(?:tick|poll|frame|redraw|render|on_mouse|cursor_moved)[a-z0-9_]*\s*\(/i.test(
        line,
      )
    ) {
      inHotPollFn = true;
      hotFnDepth = 0;
    }
    if (inHotPollFn) {
      hotFnDepth += opens - closes;
      if (hotFnDepth <= 0 && closes > 0) {
        inHotPollFn = false;
      }
    }

    if (/\b(?:for|while|loop)\b/.test(trimmed) && line.includes('{')) {
      loopDepth += 1;
    } else if (loopDepth > 0 && closes > opens) {
      loopDepth = Math.max(0, loopDepth - (closes - opens));
    }

    // 规则 1: CoreAnimation removeFromSuperlayer 前未先 setContents(None)
    if (
      /\.removeFromSuperlayer\s*\(\s*\)/.test(line) &&
      !hasIgnoreComment(lines, i, 'copy/rust-calayer-contents-leak')
    ) {
      const lookback = lines.slice(Math.max(0, i - 10), i + 1).join('\n');
      if (!/setContents\s*\(\s*None\s*\)/.test(lookback)) {
        findings.push({
          id: `copy:calayer:${relPath}:${String(i + 1)}`,
          dimension: 'copy',
          severity: 'error',
          rule: 'copy/rust-calayer-contents-leak',
          file: relPath,
          line: i + 1,
          message: msg(
            locale,
            '调用 removeFromSuperlayer() 前未清空 setContents(None), 可能导致 CGImage/IOSurface 泄漏',
            'removeFromSuperlayer() called without clearing setContents(None) first; risks CGImage/IOSurface leak',
          ),
          hint: msg(
            locale,
            '先调用 layer.setContents(None) 再 removeFromSuperlayer()',
            'Call layer.setContents(None) before removeFromSuperlayer()',
          ),
        });
      }
    }

    // 规则 2: 热渲染/轮询函数内的 JSON 序列化开销
    if (
      inHotPollFn &&
      /serde_json::(?:to_string|to_vec|from_str|from_slice)\s*\(/.test(line) &&
      !hasIgnoreComment(lines, i, 'copy/rust-json-in-hot-fn')
    ) {
      findings.push({
        id: `copy:json-hot:${relPath}:${String(i + 1)}`,
        dimension: 'copy',
        severity: 'warn',
        rule: 'copy/rust-json-in-hot-fn',
        file: relPath,
        line: i + 1,
        message: msg(
          locale,
          '高频渲染/轮询函数内出现 serde_json 编解码, 建议改为零拷贝固定结构或移出热路径',
          'serde_json serialization inside hot render/poll function; prefer zero-copy structs or move off hot path',
        ),
      });
    }

    // 规则 3: 循环内大图像缓冲 `.to_vec()` 整帧拷贝
    if (
      loopDepth > 0 &&
      /\b[a-z0-9_]*(?:rgba|argb|bgra|pixels|frame|framebuffer)[a-z0-9_]*\.to_vec\s*\(\s*\)/i.test(
        line,
      ) &&
      !hasIgnoreComment(lines, i, 'copy/rust-loop-buffer-copy')
    ) {
      findings.push({
        id: `copy:loop-buf:${relPath}:${String(i + 1)}`,
        dimension: 'copy',
        severity: 'warn',
        rule: 'copy/rust-loop-buffer-copy',
        file: relPath,
        line: i + 1,
        message: msg(
          locale,
          '循环内对图像/帧缓冲调用 .to_vec(), 产生高额 CPU 拷贝流量',
          'Full image/frame buffer .to_vec() copy inside loop causes high CPU memory bandwidth traffic',
        ),
        hint: msg(
          locale,
          "优先改用切片借用或 Cow<'_, [u8]> 实现零拷贝",
          "Prefer slice borrowing or Cow<'_, [u8]> for zero-copy access",
        ),
      });
    }

    // 规则 4: SSE/HTTP 帧通过 format! 拼接 serde_json 中间 String (双份缓冲拷贝)
    if (
      /\bformat!\s*\(/.test(line) &&
      /(?:serde_json::to_string\s*\(|\.data_json\s*\()/.test(line) &&
      !hasIgnoreComment(lines, i, 'copy/rust-format-json-frame')
    ) {
      findings.push({
        id: `copy:format-json:${relPath}:${String(i + 1)}`,
        dimension: 'copy',
        severity: 'warn',
        rule: 'copy/rust-format-json-frame',
        file: relPath,
        line: i + 1,
        message: msg(
          locale,
          'format! 拼接了 serde_json 中间字符串 (双份缓冲拷贝), 建议用 serde_json::to_writer 直接写入单帧缓冲',
          'format! wraps an intermediate serde_json String (double buffer copy); write directly with serde_json::to_writer',
        ),
        hint: msg(
          locale,
          '改用 serde_json::to_writer(&mut buf, ...) 并在帧头后一次性写出',
          'Use serde_json::to_writer(&mut buf, ...) to build the frame in one buffer',
        ),
      });
    }

    // 规则 5: 热响应路径对缓存/请求体/响应体做整块 String/Vec 拷贝 (违背 Arc/Bytes 零拷贝共享)
    if (
      /\b[a-z0-9_]*(?:cached|body|payload|response)[a-z0-9_]*\b(?:\.[a-z0-9_]+)?\.(?:as_str\(\)\s*\.to_owned\(\)|as_bytes\(\)\s*\.to_vec\(\)|to_vec\(\))/i.test(
        line,
      ) &&
      !hasIgnoreComment(lines, i, 'copy/rust-body-buffer-copy')
    ) {
      findings.push({
        id: `copy:body-copy:${relPath}:${String(i + 1)}`,
        dimension: 'copy',
        severity: 'warn',
        rule: 'copy/rust-body-buffer-copy',
        file: relPath,
        line: i + 1,
        message: msg(
          locale,
          '对响应/缓存/请求体调用整块 String/Vec 拷贝 (.to_owned()/.to_vec()), 建议改用 Bytes/Arc 引用计数共享',
          'Full String/Vec copy (.to_owned()/.to_vec()) of cached/request/response body; prefer ref-counted Bytes/Arc sharing',
        ),
        hint: msg(
          locale,
          '将缓存体存为 Bytes 或 Arc<str>, 响应时 clone() 句柄实现零拷贝',
          'Store cached bodies as Bytes or Arc<str> and clone the handle for zero-copy responses',
        ),
      });
    }
  }
}

function scanCargoFallbackDeps(
  targetDir: string,
  detectedStacks: readonly TautStackId[],
  locale: TautLocale,
  findings: TautFinding[],
): void {
  if (!detectedStacks.includes('macos-native')) return;
  const cargoPath = join(targetDir, 'Cargo.toml');
  const content = safeReadText(cargoPath);
  if (content === null) return;

  const lines = content.split(/\r?\n/);
  let currentSection = '';
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i]!;
    const trimmed = line.trim();
    if (trimmed.startsWith('#') || trimmed.length === 0) continue;
    const secMatch = /^\[([^\]]+)\]/.exec(trimmed);
    if (secMatch?.[1]) {
      currentSection = secMatch[1].trim();
      continue;
    }
    if (currentSection !== 'dependencies') continue;
    for (const crateName of HEAVY_FALLBACK_CRATES) {
      const depRe = new RegExp(`^${crateName}\\s*=`);
      if (
        depRe.test(trimmed) &&
        !hasIgnoreComment(lines, i, 'copy/rust-ungated-fallback-dep')
      ) {
        findings.push({
          id: `copy:ungated-dep:${crateName}:${String(i + 1)}`,
          dimension: 'copy',
          severity: 'warn',
          rule: 'copy/rust-ungated-fallback-dep',
          file: 'Cargo.toml',
          line: i + 1,
          message: msg(
            locale,
            `跨端兜底依赖 "${crateName}" 位于无条件 [dependencies], macOS 原生目标会被拖入冗余拷贝/堆开销`,
            `Cross-platform fallback crate "${crateName}" sits in unconditional [dependencies]; macOS native target pays extra copy/heap overhead`,
          ),
          hint: msg(
            locale,
            `若 macOS 已原生覆盖, 请迁至 [target.'cfg(not(target_os = "macos"))'.dependencies]`,
            `If macOS has full native coverage, move to [target.'cfg(not(target_os = "macos"))'.dependencies]`,
          ),
        });
      }
    }
  }
}

function scanTsFile(
  relPath: string,
  content: string,
  locale: TautLocale,
  findings: TautFinding[],
): void {
  const lines = content.split(/\r?\n/);
  let loopDepth = 0;
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i]!;
    const trimmed = line.trim();
    if (trimmed.startsWith('//') || trimmed.startsWith('*')) continue;

    const opens = (line.match(/\{/g) ?? []).length;
    const closes = (line.match(/\}/g) ?? []).length;
    if (/\b(?:for|while)\s*\(/.test(trimmed) && line.includes('{')) {
      loopDepth += 1;
    } else if (loopDepth > 0 && closes > opens) {
      loopDepth = Math.max(0, loopDepth - (closes - opens));
    }

    if (
      /JSON\.parse\s*\(\s*JSON\.stringify\s*\(/.test(line) &&
      !hasIgnoreComment(lines, i, 'copy/ts-json-deep-clone')
    ) {
      findings.push({
        id: `copy:ts-json-clone:${relPath}:${String(i + 1)}`,
        dimension: 'copy',
        severity: 'warn',
        rule: 'copy/ts-json-deep-clone',
        file: relPath,
        line: i + 1,
        message: msg(
          locale,
          '检测到 JSON.parse(JSON.stringify(...)) 深拷贝, 产生高额临时字符串与 GC 压力', // taut-ignore: copy/ts-json-deep-clone
          'JSON.parse(JSON.stringify(...)) deep clone creates heavy temporary allocations and GC pressure', // taut-ignore: copy/ts-json-deep-clone
        ),
        hint: msg(
          locale,
          '优先直接字段投影或使用 structuredClone()',
          'Prefer direct field projection or structuredClone()',
        ),
      });
    }

    if (
      loopDepth > 0 &&
      /\b(?:buf|buffer|bytes|chunk|frame|pixels)\w*\.slice\s*\(/.test(line) &&
      !hasIgnoreComment(lines, i, 'copy/ts-loop-buffer-slice')
    ) {
      findings.push({
        id: `copy:ts-slice:${relPath}:${String(i + 1)}`,
        dimension: 'copy',
        severity: 'warn',
        rule: 'copy/ts-loop-buffer-slice',
        file: relPath,
        line: i + 1,
        message: msg(
          locale,
          '循环内调用缓冲 .slice() 会复制底层字节, 建议改用零拷贝 .subarray()',
          'Buffer/TypedArray .slice() inside loop copies bytes; prefer zero-copy .subarray()',
        ),
      });
    }
  }
}

export function runCopyProbe(params: {
  readonly targetDir: string;
  readonly detectedStacks: readonly TautStackId[];
  readonly locale: TautLocale;
}): TautDimensionResult {
  const start = Date.now();
  const { targetDir, detectedStacks, locale } = params;
  const findings: TautFinding[] = [];

  scanCargoFallbackDeps(targetDir, detectedStacks, locale, findings);

  const files = walkProjectFiles(targetDir, { extensions: SOURCE_EXTS });
  for (const file of files) {
    if (isTestFile(file.relPath)) continue;
    const content = safeReadText(file.absPath);
    if (content === null) continue;
    if (file.ext === '.rs') {
      scanRustFile(file.relPath, content, locale, findings);
    } else if (
      file.ext === '.ts' ||
      file.ext === '.tsx' ||
      file.ext === '.js' ||
      file.ext === '.mjs'
    ) {
      scanTsFile(file.relPath, content, locale, findings);
    }
  }

  const hasError = findings.some((f) => f.severity === 'error');
  return {
    dimension: 'copy',
    status: hasError ? 'fail' : 'pass',
    durationMs: Date.now() - start,
    toolsUsed: ['taut-static-copy'],
    missingTools: [],
    findings,
  };
}
