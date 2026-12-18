/**
 * 零外部依赖原生 WebSocket Chrome DevTools Protocol (CDP) 客户端。
 * 同时兼容 Bun 与 Node.js (>= 22.18.0) 原生全局 WebSocket,
 * 自动收集未捕获页面异常、console.error 与失败 HTTP 请求, 防悬垂 Promise 泄漏。
 */
import { RimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import { sleepMs } from './runtime.ts';
import type { SmokeFailedRequest } from './types.ts';

interface PendingCommand {
  readonly resolve: (value: Record<string, unknown>) => void;
  readonly reject: (err: Error) => void;
  readonly timer: ReturnType<typeof setTimeout>;
}

/** 单页 CDP 事件采集上限: 防恶意/异常页面大量 console.error / 异常 / 网络请求撑爆宿主内存 */
const MAX_CONSOLE_ERRORS = 200;
const MAX_PAGE_EXCEPTIONS = 200;
const MAX_FAILED_REQUESTS = 500;
const MAX_NETWORK_RECORDS = 5000;
const MAX_CDP_TEXT_LENGTH = 2048;
const MAX_CDP_URL_LENGTH = 2048;

function capCdpText(raw: string, maxLen: number = MAX_CDP_TEXT_LENGTH): string {
  const clean = sanitizeLine(raw);
  return clean.length > maxLen ? `${clean.slice(0, maxLen - 1)}…` : clean;
}

function capCdpUrl(raw: string): string {
  const cleaned = sanitizeLine(raw);
  return cleaned.length > MAX_CDP_URL_LENGTH
    ? `${cleaned.slice(0, MAX_CDP_URL_LENGTH - 1)}…`
    : cleaned;
}

interface CdpMessage {
  readonly id?: number;
  readonly result?: Record<string, unknown>;
  readonly error?: { readonly message?: string };
  readonly method?: string;
  readonly params?: Record<string, unknown>;
}

/** 探测无头 Chrome 页面目标的 WebSocket 调试地址 */
export async function waitForCdpPageWsUrl(options: {
  debugPort: number;
  timeoutMs?: number;
  locale?: RimLocale;
  signal?: AbortSignal;
  fetchFn?: typeof fetch;
}): Promise<string> {
  const locale = options.locale ?? 'zh';
  const timeoutMs = options.timeoutMs ?? 15_000;
  const fetchFn = options.fetchFn ?? fetch;
  const deadline = Date.now() + timeoutMs;

  while (Date.now() < deadline) {
    if (options.signal?.aborted === true) {
      throw new RimError(
        'CANCELLED',
        rimT(locale, 'CDP 连接已取消', 'CDP connection cancelled'),
      );
    }
    const remainingMs = deadline - Date.now();
    if (remainingMs <= 0) break;
    const probeCtrl = new AbortController();
    const onParentAbort = (): void => probeCtrl.abort();
    options.signal?.addEventListener('abort', onParentAbort, { once: true });
    const probeTimer = setTimeout(
      () => probeCtrl.abort(),
      Math.min(remainingMs, 1500),
    );
    try {
      const resp = await fetchFn(
        `http://127.0.0.1:${options.debugPort}/json/list`,
        { signal: probeCtrl.signal },
      );
      if (resp.ok) {
        const targets = (await resp.json()) as Array<{
          type?: string;
          webSocketDebuggerUrl?: string;
        }>;
        const page = targets.find(
          (item) =>
            item.type === 'page' &&
            typeof item.webSocketDebuggerUrl === 'string',
        );
        if (page?.webSocketDebuggerUrl !== undefined) {
          return page.webSocketDebuggerUrl;
        }
      } else {
        await resp.body?.cancel().catch(() => {});
      }
    } catch {
      // 尚未就绪
    } finally {
      clearTimeout(probeTimer);
      options.signal?.removeEventListener('abort', onParentAbort);
    }
    const sleepBudget = Math.min(30, Math.max(0, deadline - Date.now()));
    if (sleepBudget > 0) {
      await sleepMs(sleepBudget, options.signal);
    }
  }

  throw new RimError(
    'CDP_ERROR',
    rimT(
      locale,
      `等待 Chrome CDP 页面目标 (${options.debugPort}) 超时`,
      `Timed out waiting for Chrome CDP page target on port ${options.debugPort}`,
    ),
  );
}

export interface CdpNetworkRecord {
  readonly requestId: string;
  readonly url: string;
  status?: number;
  protocol?: string;
  encodedDataLength: number;
  finished: boolean;
  failed: boolean;
  errorText?: string;
}

/** 轻量原生 WebSocket CDP 会话客户端 */
export class CdpClient {
  private readonly ws: WebSocket;
  private nextId = 1;
  private closed = false;
  private readonly pending = new Map<number, PendingCommand>();
  private readonly requestUrls = new Map<string, string>();
  public readonly networkRecords = new Map<string, CdpNetworkRecord>();
  public readonly consoleErrors: string[] = [];
  public readonly pageExceptions: string[] = [];
  public readonly failedRequests: SmokeFailedRequest[] = [];

  private constructor(ws: WebSocket) {
    this.ws = ws;
    ws.addEventListener('message', (event) => {
      this.handleMessage(String(event.data));
    });
    ws.addEventListener('close', () => {
      this.rejectAll(new RimError('CDP_ERROR', 'CDP WebSocket closed'));
    });
    ws.addEventListener('error', () => {
      this.rejectAll(new RimError('CDP_ERROR', 'CDP WebSocket error'));
    });
  }

  public static async connect(
    wsUrl: string,
    timeoutMs = 10_000,
    signal?: AbortSignal,
  ): Promise<CdpClient> {
    if (signal?.aborted === true) {
      throw new RimError('CANCELLED', 'Cancelled');
    }
    const ws = new WebSocket(wsUrl);
    await new Promise<void>((resolve, reject) => {
      let settled = false;
      const done = (fn: () => void): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        signal?.removeEventListener('abort', onAbort);
        ws.removeEventListener('open', onOpen);
        ws.removeEventListener('error', onError);
        ws.removeEventListener('close', onClose);
        fn();
      };
      const onOpen = (): void => done(resolve);
      const onError = (): void =>
        done(() =>
          reject(
            new RimError(
              'CDP_ERROR',
              `CDP WebSocket connection failed: ${wsUrl}`,
            ),
          ),
        );
      const onClose = (): void =>
        done(() =>
          reject(
            new RimError(
              'CDP_ERROR',
              `CDP WebSocket closed during connect: ${wsUrl}`,
            ),
          ),
        );
      const onAbort = (): void => {
        try {
          ws.close();
        } catch {
          // 忽略
        }
        done(() => reject(new RimError('CANCELLED', 'Cancelled')));
      };
      const timer = setTimeout(() => {
        try {
          ws.close();
        } catch {
          // 忽略
        }
        done(() =>
          reject(new RimError('CDP_ERROR', `CDP connect timed out: ${wsUrl}`)),
        );
      }, timeoutMs);
      signal?.addEventListener('abort', onAbort, { once: true });
      ws.addEventListener('open', onOpen, { once: true });
      ws.addEventListener('error', onError, { once: true });
      ws.addEventListener('close', onClose, { once: true });
    });
    return new CdpClient(ws);
  }

  public send(
    method: string,
    params: Record<string, unknown> = {},
    timeoutMs = 15_000,
  ): Promise<Record<string, unknown>> {
    if (this.closed) {
      return Promise.reject(
        new RimError('CDP_ERROR', `CDP already closed (${method})`),
      );
    }
    const id = this.nextId;
    this.nextId += 1;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(
          new RimError(
            'CDP_ERROR',
            `CDP command timed out after ${timeoutMs}ms: ${method}`,
          ),
        );
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      try {
        this.ws.send(JSON.stringify({ id, method, params }));
      } catch (error) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(
          new RimError(
            'CDP_ERROR',
            `CDP send failed (${method}): ${error instanceof Error ? error.message : String(error)}`,
          ),
        );
      }
    });
  }

  public async evalValue<T>(
    expression: string,
    timeoutMs = 15_000,
  ): Promise<T> {
    const res = await this.send(
      'Runtime.evaluate',
      {
        expression,
        awaitPromise: true,
        returnByValue: true,
      },
      timeoutMs,
    );
    const exc = res.exceptionDetails as
      { text?: string; exception?: { description?: string } } | undefined;
    if (exc !== undefined) {
      throw new RimError(
        'CDP_ERROR',
        `Eval error: ${sanitizeLine(exc.exception?.description || exc.text || 'unknown')}`,
      );
    }
    const resultObj = res.result as { value?: T } | undefined;
    return resultObj?.value as T;
  }

  public async waitUntil(
    expression: string,
    description: string,
    timeoutMs = 10_000,
    signal?: AbortSignal,
  ): Promise<void> {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (signal?.aborted === true) {
        throw new RimError('CANCELLED', 'Cancelled');
      }
      const remainingMs = Math.max(100, deadline - Date.now());
      const ok = await this.evalValue<boolean>(
        `Boolean(${expression})`,
        remainingMs,
      );
      if (ok) return;
      const sleepBudget = Math.min(45, Math.max(0, deadline - Date.now()));
      if (sleepBudget > 0) {
        await sleepMs(sleepBudget, signal);
      }
    }
    throw new RimError(
      'SMOKE_FAILED',
      `Wait condition timed out (${timeoutMs}ms): ${description}`,
    );
  }

  public close(): void {
    this.rejectAll(new RimError('CDP_ERROR', 'CDP session closed'));
    try {
      this.ws.close();
    } catch {
      // 忽略重复关闭
    }
  }

  private rejectAll(err: Error): void {
    this.closed = true;
    for (const [, slot] of this.pending) {
      clearTimeout(slot.timer);
      slot.reject(err);
    }
    this.pending.clear();
  }

  private handleMessage(raw: string): void {
    let msg: CdpMessage;
    try {
      msg = JSON.parse(raw) as CdpMessage;
    } catch {
      return;
    }
    if (typeof msg.id === 'number') {
      const slot = this.pending.get(msg.id);
      if (slot === undefined) return;
      this.pending.delete(msg.id);
      clearTimeout(slot.timer);
      if (msg.error !== undefined) {
        slot.reject(
          new RimError(
            'CDP_ERROR',
            sanitizeLine(msg.error.message || 'CDP command failed'),
          ),
        );
      } else {
        slot.resolve(msg.result ?? {});
      }
      return;
    }
    this.handleEvent(msg.method, msg.params);
  }

  private handleEvent(
    method: string | undefined,
    params: Record<string, unknown> | undefined,
  ): void {
    if (method === 'Runtime.exceptionThrown') {
      const details = (params?.exceptionDetails ?? {}) as {
        text?: string;
        exception?: { description?: string };
      };
      if (this.pageExceptions.length < MAX_PAGE_EXCEPTIONS) {
        this.pageExceptions.push(
          capCdpText(
            details.exception?.description ||
              details.text ||
              'Unknown exception',
          ),
        );
      }
      return;
    }
    if (method === 'Runtime.consoleAPICalled') {
      if (String(params?.type ?? '') !== 'error') return;
      const args = (params?.args ?? []) as Array<{
        value?: unknown;
        description?: string;
      }>;
      const text = args
        .map((arg) => String(arg.value ?? arg.description ?? ''))
        .join(' ');
      if (this.consoleErrors.length < MAX_CONSOLE_ERRORS) {
        this.consoleErrors.push(capCdpText(text));
      }
      return;
    }
    if (method === 'Network.requestWillBeSent') {
      const reqId = String(params?.requestId ?? '');
      const req = params?.request as { url?: string } | undefined;
      if (reqId !== '' && typeof req?.url === 'string') {
        if (!this.requestUrls.has(reqId)) {
          if (this.requestUrls.size >= MAX_NETWORK_RECORDS) return;
          const safeUrl = capCdpUrl(req.url);
          this.requestUrls.set(reqId, safeUrl);
          this.networkRecords.set(reqId, {
            requestId: reqId,
            url: safeUrl,
            encodedDataLength: 0,
            finished: false,
            failed: false,
          });
        } else {
          this.requestUrls.set(reqId, capCdpUrl(req.url));
        }
      }
      return;
    }
    if (method === 'Network.responseReceived') {
      const reqId = String(params?.requestId ?? '');
      const resp = params?.response as
        | {
            url?: string;
            status?: number;
            statusText?: string;
            protocol?: string;
          }
        | undefined;
      if (reqId !== '' && resp !== undefined) {
        const rec = this.networkRecords.get(reqId);
        if (rec !== undefined) {
          if (typeof resp.status === 'number') rec.status = resp.status;
          if (typeof resp.protocol === 'string') rec.protocol = resp.protocol;
        }
      }
      if (
        typeof resp?.status === 'number' &&
        resp.status >= 400 &&
        typeof resp.url === 'string' &&
        this.failedRequests.length < MAX_FAILED_REQUESTS
      ) {
        this.failedRequests.push({
          url: capCdpUrl(resp.url),
          status: resp.status,
          reason: capCdpText(resp.statusText || `HTTP ${resp.status}`, 240),
        });
      }
      return;
    }
    if (method === 'Network.loadingFinished') {
      const reqId = String(params?.requestId ?? '');
      if (reqId !== '') {
        this.requestUrls.delete(reqId);
        const rec = this.networkRecords.get(reqId);
        if (rec !== undefined) {
          rec.finished = true;
          if (typeof params?.encodedDataLength === 'number') {
            rec.encodedDataLength = params.encodedDataLength;
          }
        }
      }
      return;
    }
    if (method === 'Network.loadingFailed') {
      const reqId = String(params?.requestId ?? '');
      const url = this.requestUrls.get(reqId) ?? 'unknown';
      if (reqId !== '') this.requestUrls.delete(reqId);
      if (params?.canceled === true) return;
      const errText = capCdpText(
        String(params?.errorText ?? 'loadingFailed'),
        240,
      );
      const rec = this.networkRecords.get(reqId);
      if (rec !== undefined) {
        rec.failed = true;
        rec.errorText = errText;
      }
      if (this.failedRequests.length < MAX_FAILED_REQUESTS) {
        this.failedRequests.push({
          url: capCdpUrl(url),
          status: 0,
          reason: errText,
        });
      }
    }
  }
}
