/**
 * 本地桥接 HTTP 请求/响应体有界流式桥接 (默认 64 MiB 硬上限, 防大 body OOM)。
 */
import { type IncomingMessage, type ServerResponse } from 'node:http';

/** 本地桥接单次请求/响应体最大字节数 (64 MiB) */
export const MAX_BRIDGE_BODY_BYTES = 64 * 1024 * 1024;

interface CodedError extends Error {
  statusCode?: number;
}

function bodyTooLargeError(): CodedError {
  const err = new Error('Body exceeds safety limit') as CodedError;
  err.statusCode = 413;
  return err;
}

export async function readIncomingBody(
  req: IncomingMessage,
): Promise<Uint8Array | undefined> {
  if (req.method === 'GET' || req.method === 'HEAD') return undefined;
  const cl = req.headers['content-length'];
  if (typeof cl === 'string') {
    const declared = Number.parseInt(cl.trim(), 10);
    if (Number.isFinite(declared) && declared > MAX_BRIDGE_BODY_BYTES) {
      throw bodyTooLargeError();
    }
  }
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
    total += buf.byteLength;
    if (total > MAX_BRIDGE_BODY_BYTES) {
      throw bodyTooLargeError();
    }
    chunks.push(buf);
  }
  if (chunks.length === 0) return undefined;
  return new Uint8Array(Buffer.concat(chunks));
}

export async function writeWebResponseToNode(
  webRes: Response,
  nodeRes: ServerResponse,
  isHead: boolean,
): Promise<void> {
  const headersObj: Record<string, string | string[]> = {};
  for (const [key, value] of webRes.headers.entries()) {
    const existing = headersObj[key];
    if (existing === undefined) {
      headersObj[key] = value;
    } else if (Array.isArray(existing)) {
      existing.push(value);
    } else {
      headersObj[key] = [existing, value];
    }
  }
  nodeRes.writeHead(webRes.status, headersObj);
  if (isHead || webRes.body === null) {
    nodeRes.end();
    return;
  }
  if (typeof webRes.body.getReader !== 'function') {
    const buf = Buffer.from(await webRes.arrayBuffer());
    if (buf.byteLength > MAX_BRIDGE_BODY_BYTES) {
      nodeRes.destroy();
      return;
    }
    nodeRes.end(buf);
    return;
  }
  const reader = webRes.body.getReader();
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value === undefined || value.byteLength === 0) continue;
      total += value.byteLength;
      if (total > MAX_BRIDGE_BODY_BYTES) {
        await reader.cancel().catch(() => {});
        nodeRes.destroy();
        return;
      }
      nodeRes.write(Buffer.from(value));
    }
  } finally {
    reader.releaseLock();
  }
  nodeRes.end();
}
