/**
 * 一次性终端凭据卡片模型、`--json` `ephemeralCredentials` 载荷构造与渲染原语。
 * 凭据仅在首次创建、增量新增、显式 `--rotate` 或 `--rotate-all` 时构造与展示, 绝不写入本地状态文件。
 */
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

const reasonLabel = (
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

export interface FormatCardOptions {
  locale?: DbStateLocale;
  extraHints?: readonly string[];
}

/** 渲染纯文本一次性凭据告警卡片 (无 ANSI, 便于终端与 NO_COLOR=1 一致呈现) */
export function formatEphemeralCredentialsCard(
  creds: EphemeralCredentialsPayload,
  opts: FormatCardOptions = {},
): string[] {
  const locale = opts.locale;
  const bar =
    '========================================================================';
  const lines: string[] = [
    '',
    bar,
    dbLoc(
      locale,
      `[!] 一次性凭据 · ${reasonLabel(creds.reason, locale)}`,
      `[!] ONE-TIME CREDENTIALS · ${reasonLabel(creds.reason, locale)}`,
    ),
    `    ${creds.notice}`,
    bar,
  ];

  const systemEntries = creds.system ? Object.entries(creds.system) : [];
  if (systemEntries.length > 0 || creds.keyFile) {
    lines.push('', dbLoc(locale, '  系统账号:', '  System accounts:'));
    for (const [role, acc] of systemEntries) {
      lines.push(`    ${role}: user=${acc.user}  password=${acc.password}`);
    }
    if (creds.keyFile) {
      lines.push(`    keyFile: ${creds.keyFile}`);
    }
  }

  if (creds.apps && creds.apps.length > 0) {
    lines.push(
      '',
      dbLoc(
        locale,
        '  业务账号与即用连接 URI:',
        '  Application accounts & ready-to-copy URIs:',
      ),
    );
    for (const app of creds.apps) {
      const meta: string[] = [];
      if (app.keyPrefix) meta.push(`prefix=${app.keyPrefix}`);
      if (app.readOnly) meta.push('mode=ro');
      const suffix = meta.length > 0 ? ` (${meta.join(', ')})` : '';
      lines.push(
        `    - ${app.id}: user=${app.user}  password=${app.password}${suffix}`,
      );
      for (const uri of app.uris) {
        lines.push(`      ${uri}`);
      }
    }
  }

  if (creds.cleanupHint) {
    lines.push('', `  [!] ${creds.cleanupHint}`);
  }
  if (opts.extraHints && opts.extraHints.length > 0) {
    for (const hint of opts.extraHints) {
      lines.push(`      ${hint}`);
    }
  }

  lines.push(bar, `    ${creds.notice}`, bar, '');
  return lines;
}
