/**
 * 带字节上限的 HTTP 响应读取原语 (防恶意/异常注册表用超大 JSON 或流撑爆内存)。
 */

/** 注册表元数据响应体积硬上限 (8 MiB) */
export const MAX_REGISTRY_RESPONSE_BYTES = 8 * 1024 * 1024;

export type BoundedResponseReadResult =
  { ok: true; bytes: Buffer } | { ok: false; overLimit: true; size: number };

/** 带字节上限的响应体读取 (流式提前终止超限响应, 无 stream 时兜底校验) */
export async function readResponseBytesWithLimit(
  response: Response,
  maxBytes: number,
): Promise<BoundedResponseReadResult> {
  const clHeader = response.headers.get('content-length');
  if (clHeader !== null) {
    const declared = Number.parseInt(clHeader.trim(), 10);
    if (Number.isFinite(declared) && declared > maxBytes) {
      await response.body?.cancel().catch(() => {});
      return { ok: false, overLimit: true, size: declared };
    }
  }
  if (response.body === null || typeof response.body.getReader !== 'function') {
    const raw = Buffer.from(await response.arrayBuffer());
    if (raw.length > maxBytes) {
      return { ok: false, overLimit: true, size: raw.length };
    }
    return { ok: true, bytes: raw };
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value === undefined || value.byteLength === 0) continue;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel().catch(() => {});
        return { ok: false, overLimit: true, size: total };
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  return { ok: true, bytes: Buffer.concat(chunks, total) };
}

/** 读取并解析有上限的 JSON 响应; 超限或非法 JSON 返回结构化失败 */
export async function readResponseJsonWithLimit(
  response: Response,
  maxBytes: number = MAX_REGISTRY_RESPONSE_BYTES,
): Promise<
  | { ok: true; value: unknown }
  | { ok: false; reason: 'over-limit' | 'invalid-json'; size?: number }
> {
  let read: BoundedResponseReadResult;
  try {
    read = await readResponseBytesWithLimit(response, maxBytes);
  } catch {
    return { ok: false, reason: 'invalid-json' };
  }
  if (!read.ok) {
    return { ok: false, reason: 'over-limit', size: read.size };
  }
  try {
    return {
      ok: true,
      value: JSON.parse(read.bytes.toString('utf8')) as unknown,
    };
  } catch {
    return { ok: false, reason: 'invalid-json' };
  }
}
