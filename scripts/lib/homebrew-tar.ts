/**
 * 确定性 POSIX USTAR/PAX `.tar.gz` 打包与安全防穿越解包器 (纯 TypeScript, 零外部 tar/gzip 差异)。
 *
 * 设计保障:
 * - 确定性打包: 严格按 UTF-8 路径字典序排列, 归一 mtime=0 / uid=0 / gid=0 / 权限位与 gzip 头字节,
 *   确保 macOS / Linux / Windows 三端对相同文件树产出逐字节一致的 `.tar.gz` 与 SHA-256;
 * - 长路径与多字节兼容: 优先使用 USTAR `prefix/name` (<= 255 ASCII), 超长或非 ASCII 自动写入
 *   POSIX PAX (`typeflag = 'x'`) 扩展头, 完整兼容 BSD tar、GNU tar 与 Homebrew 解包器;
 * - 安全防线: 打包与解包双向严拒符号链接、硬链接、设备文件、绝对路径、`..` 穿越与反斜杠路径。
 */
import {
  lstatSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from 'node:fs';
import { dirname, isAbsolute, join, relative, resolve } from 'node:path';
import { gunzipSync, gzipSync } from 'node:zlib';

const BLOCK_SIZE = 512;
const DEFAULT_MAX_UNPACKED_BYTES = 256 * 1024 * 1024;
const DEFAULT_MAX_ENTRIES = 50_000;
const ASCII_PATH_RE = /^[\x20-\x7e]+$/;
const EXECUTABLE_BIN_ENTRY_RE = /^[^/]+\/bin\/[^/]+\.(?:mjs|sh)$/;

interface TarSourceEntry {
  tarPath: string;
  absPath: string;
  isDir: boolean;
  mode: number;
  size: number;
}

export interface ExtractTarOptions {
  maxUnpackedBytes?: number;
  maxEntries?: number;
}

export interface ExtractTarSummary {
  fileCount: number;
  dirCount: number;
  totalBytes: number;
}

function compareCodeUnits(a: string, b: string): number {
  if (a < b) return -1;
  if (a > b) return 1;
  return 0;
}

function assertSafeRelativeTarPath(raw: string): string {
  if (/[\0\r\n\\]/.test(raw)) {
    throw new Error(`tar 路径含非法控制字符或反斜杠: ${JSON.stringify(raw)}`);
  }
  const stripped = raw.replace(/^(?:\.\/)+/, '').replace(/\/+$/, '');
  if (stripped === '') return '';
  if (stripped.startsWith('/') || /^[A-Za-z]:/.test(stripped)) {
    throw new Error(`tar 路径禁止绝对路径或 Windows 盘符: "${raw}"`);
  }
  const segments = stripped.split('/');
  if (segments.some((seg) => seg === '' || seg === '.' || seg === '..')) {
    throw new Error(`tar 路径含非法点段或空段: "${raw}"`);
  }
  return stripped;
}

function writeOctal(
  buf: Buffer,
  offset: number,
  length: number,
  value: number,
): void {
  const digits = Math.max(0, Math.floor(value)).toString(8);
  if (digits.length > length - 1) {
    throw new Error(`tar 八进制字段溢出: ${value} (上限 ${length - 1} 位)`);
  }
  const padded = digits.padStart(length - 1, '0');
  buf.write(padded, offset, length - 1, 'ascii');
  buf[offset + length - 1] = 0;
}

function finalizeHeaderChecksum(header: Buffer): void {
  header.fill(0x20, 148, 156);
  let sum = 0;
  for (let i = 0; i < BLOCK_SIZE; i += 1) {
    sum += header[i]!;
  }
  const oct = sum.toString(8).padStart(6, '0');
  header.write(oct, 148, 6, 'ascii');
  header[154] = 0;
  header[155] = 0x20;
}

function buildUstarHeader(input: {
  name: string;
  prefix: string;
  mode: number;
  size: number;
  typeflag: '0' | '5' | 'x';
}): Buffer {
  const header = Buffer.alloc(BLOCK_SIZE, 0);
  header.write(input.name, 0, Math.min(100, input.name.length), 'ascii');
  writeOctal(header, 100, 8, input.mode);
  writeOctal(header, 108, 8, 0);
  writeOctal(header, 116, 8, 0);
  writeOctal(header, 124, 12, input.size);
  writeOctal(header, 136, 12, 0);
  header.write(input.typeflag, 156, 1, 'ascii');
  header.write('ustar\0', 257, 6, 'ascii');
  header.write('00', 263, 2, 'ascii');
  if (input.prefix !== '') {
    header.write(
      input.prefix,
      345,
      Math.min(155, input.prefix.length),
      'ascii',
    );
  }
  finalizeHeaderChecksum(header);
  return header;
}

function splitUstarPath(
  fullPath: string,
): { prefix: string; name: string } | null {
  if (!ASCII_PATH_RE.test(fullPath)) return null;
  if (fullPath.length <= 100) return { prefix: '', name: fullPath };
  if (fullPath.length > 256) return null;
  let splitAt = fullPath.lastIndexOf('/', 155);
  while (splitAt > 0) {
    const prefix = fullPath.slice(0, splitAt);
    const name = fullPath.slice(splitAt + 1);
    if (prefix.length <= 155 && name.length > 0 && name.length <= 100) {
      return { prefix, name };
    }
    splitAt = fullPath.lastIndexOf('/', splitAt - 1);
  }
  return null;
}

function formatPaxRecord(key: string, value: string): Buffer {
  const body = Buffer.from(` ${key}=${value}\n`, 'utf8');
  let len = body.byteLength + 2;
  while (true) {
    const prefix = Buffer.from(String(len), 'ascii');
    const total = prefix.byteLength + body.byteLength;
    if (total === len) return Buffer.concat([prefix, body]);
    len = total;
  }
}

function padToBlock(data: Buffer): Buffer {
  const rem = data.byteLength % BLOCK_SIZE;
  if (rem === 0) return data;
  return Buffer.concat([data, Buffer.alloc(BLOCK_SIZE - rem, 0)]);
}

function collectDeterministicEntries(
  srcDir: string,
  rootPrefix: string,
): TarSourceEntry[] {
  const entries: TarSourceEntry[] = [];
  const walk = (dir: string, relDir: string): void => {
    const children = readdirSync(dir, { withFileTypes: true }).sort((a, b) =>
      compareCodeUnits(a.name, b.name),
    );
    for (const child of children) {
      const abs = join(dir, child.name);
      const st = lstatSync(abs);
      if (st.isSymbolicLink()) {
        throw new Error(
          `禁止将符号链接打入离线捆绑包: ${relDir}/${child.name}`,
        );
      }
      const rel = relDir === '' ? child.name : `${relDir}/${child.name}`;
      const tarPath = `${rootPrefix}/${rel}`;
      assertSafeRelativeTarPath(tarPath);
      if (st.isDirectory()) {
        entries.push({
          tarPath: `${tarPath}/`,
          absPath: abs,
          isDir: true,
          mode: 0o755,
          size: 0,
        });
        walk(abs, rel);
      } else if (st.isFile()) {
        const mode = EXECUTABLE_BIN_ENTRY_RE.test(tarPath) ? 0o755 : 0o644;
        entries.push({
          tarPath,
          absPath: abs,
          isDir: false,
          mode,
          size: st.size,
        });
      } else {
        throw new Error(`禁止将非普通文件打入离线捆绑包: ${tarPath}`);
      }
    }
  };
  walk(srcDir, '');
  entries.sort((a, b) => compareCodeUnits(a.tarPath, b.tarPath));
  return entries;
}

function appendTarEntryHeader(
  chunks: Buffer[],
  entry: { tarPath: string; mode: number; size: number; isDir: boolean },
  paxCounter: { seq: number },
): void {
  const split = splitUstarPath(entry.tarPath);
  if (split !== null) {
    chunks.push(
      buildUstarHeader({
        name: split.name,
        prefix: split.prefix,
        mode: entry.mode,
        size: entry.size,
        typeflag: entry.isDir ? '5' : '0',
      }),
    );
    return;
  }
  paxCounter.seq += 1;
  const paxData = formatPaxRecord('path', entry.tarPath);
  chunks.push(
    buildUstarHeader({
      name: `PaxHeaders/${paxCounter.seq}`,
      prefix: '',
      mode: 0o644,
      size: paxData.byteLength,
      typeflag: 'x',
    }),
    padToBlock(paxData),
    buildUstarHeader({
      name: `pax-entry-${paxCounter.seq}`,
      prefix: '',
      mode: entry.mode,
      size: entry.size,
      typeflag: entry.isDir ? '5' : '0',
    }),
  );
}

/** 将目录树确定性打包为 POSIX USTAR/PAX `.tar.gz` (三端逐字节一致) */
export function packDirectoryToDeterministicTarGz(
  srcDir: string,
  rootPrefix: string = 'package',
): Uint8Array {
  const safePrefix = assertSafeRelativeTarPath(rootPrefix);
  if (safePrefix === '') {
    throw new Error(`非法 tar 根目录前缀: "${rootPrefix}"`);
  }
  const entries = collectDeterministicEntries(srcDir, safePrefix);
  const chunks: Buffer[] = [];
  const paxCounter = { seq: 0 };
  appendTarEntryHeader(
    chunks,
    { tarPath: `${safePrefix}/`, mode: 0o755, size: 0, isDir: true },
    paxCounter,
  );

  for (const entry of entries) {
    appendTarEntryHeader(chunks, entry, paxCounter);
    if (!entry.isDir) {
      const content = readFileSync(entry.absPath);
      if (content.byteLength !== entry.size) {
        throw new Error(`打包期间文件体积发生变化: ${entry.tarPath}`);
      }
      chunks.push(padToBlock(content));
    }
  }
  chunks.push(Buffer.alloc(BLOCK_SIZE * 2, 0));

  const gz = Buffer.from(gzipSync(Buffer.concat(chunks), { level: 6 }));
  // 归一 gzip 头 mtime (4..7) 与 OS (9 = Unix), 该头部字节不参与 CRC32 且保证跨 OS 一致
  if (gz.byteLength >= 10 && gz[0] === 0x1f && gz[1] === 0x8b) {
    gz[4] = 0;
    gz[5] = 0;
    gz[6] = 0;
    gz[7] = 0;
    gz[9] = 3;
  }
  return new Uint8Array(gz);
}

function readAsciiField(block: Buffer, start: number, len: number): string {
  let end = start;
  const limit = start + len;
  while (end < limit && block[end] !== 0) end += 1;
  return block.subarray(start, end).toString('utf8');
}

function parseOctalField(block: Buffer, start: number, len: number): number {
  const raw = readAsciiField(block, start, len).trim();
  if (raw === '') return 0;
  if (!/^[0-7]+$/.test(raw)) {
    throw new Error(`tar 头部包含非法八进制数字: "${raw}"`);
  }
  return Number.parseInt(raw, 8);
}

function isZeroBlock(buf: Buffer, offset: number): boolean {
  for (let i = 0; i < BLOCK_SIZE; i += 1) {
    if (buf[offset + i] !== 0) return false;
  }
  return true;
}

function verifyHeaderChecksum(block: Buffer): void {
  const expected = parseOctalField(block, 148, 8);
  let sum = 0;
  for (let i = 0; i < BLOCK_SIZE; i += 1) {
    sum += i >= 148 && i < 156 ? 0x20 : block[i]!;
  }
  if (sum !== expected) {
    throw new Error(`tar 头部校验和不匹配 (期望 ${expected}, 实际 ${sum})`);
  }
}

function parsePaxRecords(data: Buffer): Record<string, string> {
  const out: Record<string, string> = {};
  let pos = 0;
  while (pos < data.byteLength) {
    const spaceIdx = data.indexOf(0x20, pos);
    if (spaceIdx === -1) {
      throw new Error('PAX 扩展头缺少长度分隔符');
    }
    const lenRaw = data.subarray(pos, spaceIdx).toString('ascii');
    if (!/^[0-9]+$/.test(lenRaw)) {
      throw new Error(`PAX 扩展头长度字段非法: "${lenRaw}"`);
    }
    const len = Number(lenRaw);
    const minLen = spaceIdx - pos + 3;
    if (
      !Number.isSafeInteger(len) ||
      len < minLen ||
      pos + len > data.byteLength ||
      data[pos + len - 1] !== 0x0a
    ) {
      throw new Error('PAX 扩展头长度字段非法或缺少换行终止符');
    }
    const line = data.subarray(spaceIdx + 1, pos + len - 1).toString('utf8');
    const eq = line.indexOf('=');
    if (eq <= 0) {
      throw new Error('PAX 扩展头缺少键值分隔符');
    }
    out[line.slice(0, eq)] = line.slice(eq + 1);
    pos += len;
  }
  return out;
}

function resolveContainedTarget(destRoot: string, relPath: string): string {
  const abs = resolve(destRoot, relPath);
  const rel = relative(destRoot, abs);
  if (rel === '' || rel.startsWith('..') || isAbsolute(rel)) {
    throw new Error(`tar 条目越出目标目录边界: "${relPath}"`);
  }
  return abs;
}

/** 安全解包 `.tar.gz` 至目标目录 (严拒符号链接、硬链接、设备节点与路径穿越) */
export function extractSafeTarGz(
  tgzBytes: Uint8Array,
  destDir: string,
  options: ExtractTarOptions = {},
): ExtractTarSummary {
  const maxBytes = options.maxUnpackedBytes ?? DEFAULT_MAX_UNPACKED_BYTES;
  const maxEntries = options.maxEntries ?? DEFAULT_MAX_ENTRIES;
  const tar = gunzipSync(tgzBytes, { maxOutputLength: maxBytes });
  const destRoot = resolve(destDir);
  mkdirSync(destRoot, { recursive: true });

  let offset = 0;
  let fileCount = 0;
  let dirCount = 0;
  let totalBytes = 0;
  let globalPax: Record<string, string> = {};
  let nextPax: Record<string, string> | null = null;
  let nextLongName: string | null = null;

  while (offset + BLOCK_SIZE <= tar.byteLength) {
    if (isZeroBlock(tar, offset)) break;
    const header = tar.subarray(offset, offset + BLOCK_SIZE);
    verifyHeaderChecksum(header);
    const typeflag = String.fromCharCode(header[156]!);
    const rawSize = parseOctalField(header, 124, 12);
    const isMetaHeader =
      typeflag === 'x' || typeflag === 'g' || typeflag === 'L';
    const paxSizeRaw = isMetaHeader
      ? undefined
      : (nextPax?.size ?? globalPax.size);
    let size = rawSize;
    if (paxSizeRaw !== undefined) {
      if (!/^[0-9]+$/.test(paxSizeRaw)) {
        throw new Error(`PAX size 字段非法: "${paxSizeRaw}"`);
      }
      size = Number(paxSizeRaw);
    }
    if (!Number.isSafeInteger(size) || size < 0) {
      throw new Error(`tar 条目体积非法: ${String(size)}`);
    }
    const dataStart = offset + BLOCK_SIZE;
    const dataEnd = dataStart + size;
    if (dataEnd > tar.byteLength) {
      throw new Error('tar 归档截断: 条目数据超出文件末尾');
    }
    const payload = tar.subarray(dataStart, dataEnd);
    const blocks = Math.ceil(size / BLOCK_SIZE);
    offset = dataStart + blocks * BLOCK_SIZE;

    if (typeflag === 'x') {
      nextPax = parsePaxRecords(payload);
      continue;
    }
    if (typeflag === 'g') {
      Object.assign(globalPax, parsePaxRecords(payload));
      continue;
    }
    if (typeflag === 'L') {
      nextLongName = payload.toString('utf8').replace(/\0+$/, '');
      continue;
    }

    const namePart = readAsciiField(header, 0, 100);
    const prefixPart = readAsciiField(header, 345, 155);
    const ustarPath =
      prefixPart !== '' ? `${prefixPart}/${namePart}` : namePart;
    const rawPath =
      nextPax?.path ?? nextLongName ?? globalPax.path ?? ustarPath;
    nextPax = null;
    nextLongName = null;

    if (fileCount + dirCount + 1 > maxEntries) {
      throw new Error(`tar 条目数超过安全上限 (${maxEntries})`);
    }
    const safeRel = assertSafeRelativeTarPath(rawPath);
    if (safeRel === '') continue;

    if (typeflag === '5') {
      mkdirSync(resolveContainedTarget(destRoot, safeRel), { recursive: true });
      dirCount += 1;
      continue;
    }
    if (typeflag === '0' || typeflag === '\0') {
      totalBytes += size;
      if (totalBytes > maxBytes) {
        throw new Error(`tar 解包总字节超过安全上限 (${maxBytes})`);
      }
      const target = resolveContainedTarget(destRoot, safeRel);
      mkdirSync(dirname(target), { recursive: true });
      writeFileSync(target, payload);
      fileCount += 1;
      continue;
    }
    throw new Error(
      `拒绝不安全的 tar 条目类型 "${typeflag}" (禁止符号链接/硬链接/设备节点): ${rawPath}`,
    );
  }

  return { fileCount, dirCount, totalBytes };
}
