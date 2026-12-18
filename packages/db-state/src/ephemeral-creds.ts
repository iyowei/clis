/**
 * 一次性终端凭据卡片模型、`--json` `ephemeralCredentials` 载荷构造与纯文本渲染原语。
 * 凭据仅在首次创建 (`initial` / `--bootstrap`)、增量新增、显式 `--rotate` 或 `--rotate-all` 时构造与展示, 绝不写入本地状态文件。
 */
import { sanitizeDisplayField } from './display-sanitize.ts';
import { type DbStateLocale, dbLoc } from './types.ts';

export type EphemeralCredentialReason =
  'initial' | 'incremental' | 'rotate' | 'rotate-all';

export interface EphemeralSystemAccount {
  user: string;
  password: string;
}

export interface EphemeralAppCredential {
  id: string;
  user: string;
  password: string;
  uris: string[];
  keyPrefix?: string;
  readOnly?: boolean;
}

export interface EphemeralCredentialsPayload {
  notice: string;
  reason: EphemeralCredentialReason;
  system?: Record<string, EphemeralSystemAccount>;
  keyFile?: string;
  apps?: EphemeralAppCredential[];
  cleanupHint?: string;
}

export const buildEphemeralNotice = (locale?: DbStateLocale): string =>
  dbLoc(
    locale,
    '以下凭据仅此一次展示, 请立刻存入密码管理器 (如 1Password / Bitwarden), 本工具不会将密码写入任何本地状态文件。',
    'Displayed once only. Save into your password manager immediately (e.g. 1Password / Bitwarden); never written to local lock files.',
  );

export const buildCleanupDistHint = (locale?: DbStateLocale): string =>
  dbLoc(
    locale,
    '部署包上传服务器并确认服务正常启动后, 请及时清理本地临时 dist/ 目录 (其中包含首次生成的 .env.secrets 或 create-secret.sh)。',
    'After uploading the bundle and verifying the service is healthy, remove the temporary local dist/ directory (which contains initial .env.secrets or create-secret.sh).',
  );

/** 返回一次性凭据生成原因的本地化短标签 (供 CLI 终端卡片与纯文本回退共用单一事实来源) */
export const formatEphemeralReasonLabel = (
  reason: EphemeralCredentialReason,
  locale?: DbStateLocale,
): string => {
  switch (reason) {
    case 'initial':
      return dbLoc(
        locale,
        '首次创建 (全套新凭据)',
        'Initial setup (full credential set)',
      );
    case 'incremental':
      return dbLoc(
        locale,
        '增量新增 (仅本次新增账号)',
        'Incremental addition (new accounts only)',
      );
    case 'rotate':
      return dbLoc(
        locale,
        '受控轮换 (--rotate)',
        'Controlled rotation (--rotate)',
      );
    case 'rotate-all':
      return dbLoc(
        locale,
        '全量轮换 (--rotate-all)',
        'Full rotation (--rotate-all)',
      );
  }
};

const isWideCodePoint = (cp: number): boolean =>
  cp === 0x3000 ||
  (cp >= 0x1100 && cp <= 0x115f) ||
  (cp >= 0x2e80 && cp <= 0xa4cf) ||
  (cp >= 0xac00 && cp <= 0xd7a3) ||
  (cp >= 0xf900 && cp <= 0xfaff) ||
  (cp >= 0xfe10 && cp <= 0xfe19) ||
  (cp >= 0xfe30 && cp <= 0xfe6f) ||
  (cp >= 0xff01 && cp <= 0xff60) ||
  (cp >= 0xffe0 && cp <= 0xffe6) ||
  (cp >= 0x1f300 && cp <= 0x1faff) ||
  (cp >= 0x20000 && cp <= 0x3fffd);

const plainCharWidth = (ch: string): number => {
  const cp = ch.codePointAt(0) ?? 0;
  if (cp < 0x20 || (cp >= 0x7f && cp <= 0x9f)) return 0;
  return isWideCodePoint(cp) ? 2 : 1;
};

const plainDisplayWidth = (text: string): number => {
  let w = 0;
  for (const ch of text) w += plainCharWidth(ch);
  return w;
};

const padPlainEnd = (text: string, targetWidth: number): string => {
  const gap = Math.max(0, targetWidth - plainDisplayWidth(text));
  return `${text}${' '.repeat(gap)}`;
};

const wrapPlainText = (text: string, maxCols: number): string[] => {
  const limit = Math.max(16, maxCols);
  const out: string[] = [];
  for (const rawParagraph of text.replace(/\r\n?/g, '\n').split('\n')) {
    const clean = rawParagraph.trim();
    if (!clean) {
      out.push('');
      continue;
    }
    let line = '';
    let lineW = 0;
    let lastSpaceIdx = -1;
    for (const ch of clean) {
      const cw = plainCharWidth(ch);
      if (lineW + cw > limit && line.length > 0) {
        if (lastSpaceIdx > 0 && cw === 1 && ch !== ' ') {
          const head = line.slice(0, lastSpaceIdx).trimEnd();
          const tail = line.slice(lastSpaceIdx + 1);
          out.push(head);
          line = tail + ch;
          lineW = plainDisplayWidth(line);
          lastSpaceIdx = line.lastIndexOf(' ');
        } else {
          out.push(line.trimEnd());
          line = ch === ' ' ? '' : ch;
          lineW = plainDisplayWidth(line);
          lastSpaceIdx = line === ' ' ? 0 : -1;
        }
        continue;
      }
      if (ch === ' ') lastSpaceIdx = line.length;
      line += ch;
      lineW += cw;
    }
    if (line.trimEnd().length > 0) out.push(line.trimEnd());
  }
  return out.length > 0 ? out : [''];
};

export interface FormatCardOptions {
  locale?: DbStateLocale;
  extraHints?: readonly string[];
  maxWidth?: number;
}

/** 渲染纯文本一次性凭据告警卡片 (无 ANSI, 严格折行 <= maxWidth, 供纯文本/程序化回退消费) */
export function formatEphemeralCredentialsCard(
  creds: EphemeralCredentialsPayload,
  opts: FormatCardOptions = {},
): string[] {
  const locale = opts.locale;
  const maxW = Math.max(48, Math.min(88, opts.maxWidth ?? 76));
  const rule = '─'.repeat(maxW);
  const heading = dbLoc(locale, '一次性凭据', 'ONE-TIME CREDENTIALS');
  const reason = formatEphemeralReasonLabel(creds.reason, locale);
  const headerGap = Math.max(
    2,
    maxW - plainDisplayWidth(heading) - plainDisplayWidth(reason),
  );

  const lines: string[] = [
    '',
    `  ${heading}${' '.repeat(headerGap)}${reason}`,
    `  ${rule}`,
  ];

  const safeNotice = sanitizeDisplayField(creds.notice, 1024);
  const noticeLines = wrapPlainText(safeNotice, maxW - 5);
  for (let i = 0; i < noticeLines.length; i += 1) {
    const prefix = i === 0 ? '    !  ' : '       ';
    lines.push(`${prefix}${noticeLines[i]!}`);
  }

  const systemEntries = creds.system
    ? Object.entries(creds.system)
        .slice(0, 64)
        .map(
          ([role, acc]) =>
            [
              sanitizeDisplayField(role, 128),
              {
                user: sanitizeDisplayField(acc.user, 128),
                password: sanitizeDisplayField(acc.password, 512),
              },
            ] as const,
        )
    : [];
  const apps = (creds.apps ?? []).slice(0, 64).map((app) => ({
    ...app,
    id: sanitizeDisplayField(app.id, 128),
    user: sanitizeDisplayField(app.user, 128),
    password: sanitizeDisplayField(app.password, 512),
    ...(app.keyPrefix !== undefined
      ? { keyPrefix: sanitizeDisplayField(app.keyPrefix, 128) }
      : {}),
    uris: (Array.isArray(app.uris) ? app.uris : [])
      .slice(0, 16)
      .map((uri) => sanitizeDisplayField(uri, 1024)),
  }));
  const keyFile =
    creds.keyFile !== undefined
      ? sanitizeDisplayField(creds.keyFile, 512)
      : undefined;
  const allRoles = [...systemEntries.map(([r]) => r), ...apps.map((a) => a.id)];
  const allUsers = [
    ...systemEntries.map(([, acc]) => `user=${acc.user}`),
    ...apps.map((a) => `user=${a.user}`),
  ];
  const roleW = Math.min(
    18,
    Math.max(6, ...allRoles.map((r) => plainDisplayWidth(r))),
  );
  const userW = Math.min(
    24,
    Math.max(8, ...allUsers.map((u) => plainDisplayWidth(u))),
  );

  if (systemEntries.length > 0 || keyFile !== undefined) {
    lines.push('', dbLoc(locale, '    系统账号', '    System Accounts'));
    for (const [role, acc] of systemEntries) {
      const roleCol = padPlainEnd(role, roleW);
      const userCol = padPlainEnd(`user=${acc.user}`, userW);
      lines.push(`      ${roleCol}  ${userCol}  password=${acc.password}`);
    }
    if (keyFile !== undefined) {
      lines.push(`      keyFile: ${keyFile}`);
    }
  }

  if (apps.length > 0) {
    lines.push(
      '',
      dbLoc(
        locale,
        '    业务账号与即用连接 URI',
        '    Application Accounts & Connection URIs',
      ),
    );
    for (const app of apps) {
      const meta: string[] = [];
      if (app.keyPrefix) meta.push(`prefix=${app.keyPrefix}`);
      if (app.readOnly) meta.push('mode=ro');
      const suffix = meta.length > 0 ? `  (${meta.join(', ')})` : '';
      const roleCol = padPlainEnd(app.id, roleW);
      const userCol = padPlainEnd(`user=${app.user}`, userW);
      lines.push(
        `      ${roleCol}  ${userCol}  password=${app.password}${suffix}`,
      );
      for (const uri of app.uris) {
        lines.push(`        ${uri}`);
      }
    }
  }

  if (creds.cleanupHint) {
    lines.push('');
    const hintLines = wrapPlainText(
      sanitizeDisplayField(creds.cleanupHint, 1024),
      maxW - 5,
    );
    for (let i = 0; i < hintLines.length; i += 1) {
      const prefix = i === 0 ? '    !  ' : '       ';
      lines.push(`${prefix}${hintLines[i]!}`);
    }
  }
  if (opts.extraHints && opts.extraHints.length > 0) {
    for (const hint of opts.extraHints.slice(0, 16)) {
      for (const ln of wrapPlainText(
        sanitizeDisplayField(hint, 1024),
        maxW - 5,
      )) {
        lines.push(`       ${ln}`);
      }
    }
  }

  lines.push(`  ${rule}`, '');
  return lines;
}
