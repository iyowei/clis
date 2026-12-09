/**
 * 部署结果尾部视图组件 (一次性凭据卡片与后续执行步骤):
 * 与 `widgets.ts` 共用同一 2 格左边距、`getBoxWidth()` 列宽与 Apple HIG 语义配色,
 * 同时故意省略右侧竖框线并将密码、URI 与 Shell 命令置于独立无框行, 确保终端双击/三击复制零边框污染。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import {
  type EphemeralCredentialsPayload,
  formatEphemeralReasonLabel,
} from '@iyowei/db-state';

import {
  displayWidth,
  getBoxWidth,
  padEndDisplay,
  palette,
  stripAnsi,
  truncateDisplay,
  wrapMultiline,
} from './ansi.ts';

const BIDI_ZERO_WIDTH_RE = /[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g;

const sanitizeSingle = (text: string): string =>
  stripAnsi(text)
    .replace(BIDI_ZERO_WIDTH_RE, '')
    .replace(/\p{Cc}/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim();

const sanitizeMultiline = (raw: string): string =>
  raw
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) =>
      stripAnsi(line)
        .replace(BIDI_ZERO_WIDTH_RE, '')
        .replace(/\p{Cc}/gu, ' '),
    )
    .join('\n');

const formatSplitHeader = (
  leftText: string,
  rightText: string | undefined,
  boxW: number,
  styleLeft: (s: string) => string,
): string => {
  const cleanLeft = sanitizeSingle(leftText);
  if (!rightText) {
    return `  ${styleLeft(truncateDisplay(cleanLeft, boxW))}`;
  }
  const cleanRight = sanitizeSingle(rightText);
  const maxLeftW = Math.max(4, boxW - 8);
  const leftClipped = truncateDisplay(cleanLeft, maxLeftW);
  const maxRightW = Math.max(4, boxW - displayWidth(leftClipped) - 2);
  const rightClipped = truncateDisplay(cleanRight, maxRightW);
  const gap = Math.max(
    2,
    boxW - displayWidth(leftClipped) - displayWidth(rightClipped),
  );
  return `  ${styleLeft(leftClipped)}${' '.repeat(gap)}${palette.dim(rightClipped)}`;
};

export interface EphemeralCardRenderOptions {
  locale?: Locale;
  boxW?: number;
}

/** 渲染与汇总卡片同轴对齐、无右边框防复制污染的一次性凭据区块 */
export const formatEphemeralCredentialsLines = (
  creds: EphemeralCredentialsPayload,
  opts: EphemeralCardRenderOptions = {},
): string[] => {
  const locale: Locale = opts.locale ?? 'zh';
  const safeBoxW = Math.max(20, opts.boxW ?? getBoxWidth());
  const textW = Math.max(16, safeBoxW - 7);

  const title = t(locale, '一次性凭据', 'One-Time Credentials');
  const reason = formatEphemeralReasonLabel(creds.reason, locale);
  const amberRule = palette.amber('─'.repeat(safeBoxW));

  const out: string[] = [
    '',
    formatSplitHeader(title, reason, safeBoxW, (s) => palette.amber(s, true)),
    `  ${amberRule}`,
  ];

  const noticeWrapped = wrapMultiline(sanitizeMultiline(creds.notice), textW);
  for (let i = 0; i < noticeWrapped.length; i += 1) {
    const prefix = i === 0 ? `    ${palette.amber('!', true)}  ` : '       ';
    out.push(`${prefix}${palette.amber(noticeWrapped[i]!)}`);
  }

  const systemEntries = creds.system
    ? Object.entries(creds.system).map(
        ([role, acc]) =>
          [
            sanitizeSingle(role),
            sanitizeSingle(acc.user),
            sanitizeSingle(acc.password),
          ] as const,
      )
    : [];
  const appEntries = (creds.apps ?? []).map((app) => {
    const meta: string[] = [];
    if (app.keyPrefix) meta.push(`prefix=${sanitizeSingle(app.keyPrefix)}`);
    if (app.readOnly) meta.push('mode=ro');
    return {
      id: sanitizeSingle(app.id),
      user: sanitizeSingle(app.user),
      password: sanitizeSingle(app.password),
      uris: app.uris.map((u) => sanitizeSingle(u)).filter(Boolean),
      metaText: meta.join(' · '),
    };
  });

  const roleHdr = t(locale, '角色', 'Role');
  const appHdr = t(locale, '应用', 'App');
  const userHdr = t(locale, '用户名', 'User');
  const passHdr = t(locale, '密码', 'Password');
  const scopeHdr = t(locale, '作用域', 'Scope');

  const roleColW = Math.max(
    displayWidth(roleHdr),
    displayWidth(appHdr),
    ...systemEntries.map(([r]) => displayWidth(r)),
    ...appEntries.map((a) => displayWidth(a.id)),
    6,
  );
  const userColW = Math.max(
    displayWidth(userHdr),
    ...systemEntries.map(([, u]) => displayWidth(u)),
    ...appEntries.map((a) => displayWidth(a.user)),
    6,
  );
  const appPassColW = Math.max(
    displayWidth(passHdr),
    ...appEntries.map((a) => displayWidth(a.password)),
    8,
  );

  if (systemEntries.length > 0 || creds.keyFile) {
    out.push(
      '',
      `    ${palette.title(t(locale, '系统账号', 'System Accounts'))}`,
    );
    if (systemEntries.length > 0) {
      out.push(
        `      ${palette.dim(padEndDisplay(roleHdr, roleColW))}  ${palette.dim(padEndDisplay(userHdr, userColW))}  ${palette.dim(passHdr)}`,
      );
      for (const [role, user, password] of systemEntries) {
        out.push(
          `      ${palette.primary(padEndDisplay(role, roleColW))}  ${palette.muted(padEndDisplay(user, userColW))}  ${palette.green(password, true)}`,
        );
      }
      if (systemEntries.some(([r]) => r === 'admin')) {
        const guiTip = t(
          locale,
          '提示: 已禁用匿名 default 账号, GUI / 客户端连接须填用户名 (全库管理用 admin, 业务按前缀用下方应用账号)',
          "Tip: anonymous 'default' is disabled; clients/GUIs must pass a username (use 'admin' for full GUI access, or an app user below).",
        );
        for (const ln of wrapMultiline(guiTip, Math.max(16, safeBoxW - 6))) {
          out.push(`      ${palette.dim(ln)}`);
        }
      }
    }
    if (creds.keyFile) {
      if (systemEntries.length > 0) out.push('');
      out.push(
        `    ${palette.title(t(locale, '副本集密钥 (keyFile)', 'Replica Set KeyFile'))}`,
      );
      out.push(`      ${palette.green(sanitizeSingle(creds.keyFile), true)}`);
    }
  }

  if (appEntries.length > 0) {
    const hasMeta = appEntries.some((a) => a.metaText.length > 0);
    out.push(
      '',
      `    ${palette.title(t(locale, '业务账号与连接 URI', 'Application Accounts & URIs'))}`,
    );
    const passHdrStyled = hasMeta
      ? `${palette.dim(padEndDisplay(passHdr, appPassColW))}  ${palette.dim(scopeHdr)}`
      : palette.dim(passHdr);
    out.push(
      `      ${palette.dim(padEndDisplay(appHdr, roleColW))}  ${palette.dim(padEndDisplay(userHdr, userColW))}  ${passHdrStyled}`,
    );
    for (let i = 0; i < appEntries.length; i += 1) {
      const app = appEntries[i]!;
      const passPart = hasMeta
        ? palette.green(padEndDisplay(app.password, appPassColW), true)
        : palette.green(app.password, true);
      const metaPart = app.metaText ? `  ${palette.dim(app.metaText)}` : '';
      out.push(
        `      ${palette.primary(padEndDisplay(app.id, roleColW))}  ${palette.muted(padEndDisplay(app.user, userColW))}  ${passPart}${metaPart}`,
      );
      for (const uri of app.uris) {
        out.push(`        ${palette.mono(uri)}`);
      }
      if (i < appEntries.length - 1 && app.uris.length > 0) {
        out.push('');
      }
    }
  }

  if (creds.cleanupHint) {
    out.push('');
    const cleanWrapped = wrapMultiline(
      sanitizeMultiline(creds.cleanupHint),
      textW,
    );
    for (let i = 0; i < cleanWrapped.length; i += 1) {
      const prefix = i === 0 ? `    ${palette.amber('!', true)}  ` : '       ';
      out.push(`${prefix}${palette.muted(cleanWrapped[i]!)}`);
    }
  }

  out.push(`  ${amberRule}`);
  return out;
};

export const printEphemeralCredentialsCard = (
  creds: EphemeralCredentialsPayload,
  opts: EphemeralCardRenderOptions = {},
): void => {
  for (const line of formatEphemeralCredentialsLines(creds, opts)) {
    console.log(line);
  }
};

export interface ParsedNextStep {
  tag?: string;
  intro?: string;
  body: string;
  note?: string;
  isCommand: boolean;
}

const COMMAND_PREFIX_RE =
  /^(?:ssh\s|mkdir\s|cd\s|rsync\s|scp\s|bash\s|make\s|printf\s|kubectl\s|helm\s|podman\s|docker\s|New-Item\s|Copy-Item\s|\.[\\/])/;

const looksLikeShellCommand = (text: string): boolean =>
  COMMAND_PREFIX_RE.test(text) ||
  text.includes(' && ') ||
  text.includes(' | make ');

const hasBalancedQuotes = (text: string): boolean => {
  let single = false;
  let dbl = false;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i]!;
    if (ch === '\\' && !single) {
      i += 1;
      continue;
    }
    if (ch === "'" && !dbl) single = !single;
    else if (ch === '"' && !single) dbl = !dbl;
  }
  return !single && !dbl;
};

const peelTrailingParenNote = (
  text: string,
): { body: string; note?: string } => {
  if (!text.endsWith(')')) return { body: text };
  let depth = 0;
  let openIdx = -1;
  for (let i = text.length - 1; i >= 0; i -= 1) {
    const ch = text[i]!;
    if (ch === ')') depth += 1;
    else if (ch === '(') {
      depth -= 1;
      if (depth === 0) {
        openIdx = i;
        break;
      }
    }
  }
  if (openIdx < 2 || text[openIdx - 1] !== ' ') return { body: text };
  const head = text.slice(0, openIdx).trimEnd();
  const inner = text.slice(openIdx + 1, -1).trim();
  if (!head || !inner || !hasBalancedQuotes(head)) return { body: text };
  return { body: head, note: inner };
};

/** 将引擎输出的纯字符串步骤解析为 `[标签]`、前置说明、可执行命令与尾部备注 (不改动 API 字符串契约) */
export const parseNextStepDisplay = (raw: string): ParsedNextStep => {
  const clean = sanitizeSingle(sanitizeCliText(raw));
  let tag: string | undefined;
  let rest = clean;

  const tagMatch = /^\[([^\]]+)\]\s+(.+)$/.exec(clean);
  if (tagMatch) {
    tag = tagMatch[1]!.trim();
    rest = tagMatch[2]!.trim();
  }

  const peeled = peelTrailingParenNote(rest);
  let body = peeled.body;
  const note = peeled.note;
  let intro: string | undefined;

  const introMatch = /^([^:'"`\n]{2,48}):\s+(.+)$/.exec(body);
  if (introMatch && looksLikeShellCommand(introMatch[2]!)) {
    intro = introMatch[1]!.trim();
    body = introMatch[2]!.trim();
  }

  return {
    ...(tag ? { tag } : {}),
    ...(intro ? { intro } : {}),
    body,
    ...(note ? { note } : {}),
    isCommand: looksLikeShellCommand(body),
  };
};

export interface NextStepsRenderOptions {
  locale?: Locale;
  dryRun?: boolean;
  boxW?: number;
}

/** 渲染分层对齐、命令可三击整行复制的「接下来只需按顺序执行」视图 */
export const formatNextStepsLines = (
  title: string,
  steps: readonly string[],
  opts: NextStepsRenderOptions = {},
): string[] => {
  const locale: Locale = opts.locale ?? 'zh';
  const safeBoxW = Math.max(20, opts.boxW ?? getBoxWidth());
  const proseW = Math.max(20, safeBoxW - 8);
  const countLabel =
    !opts.dryRun && steps.length > 0
      ? t(
          locale,
          `共 ${steps.length} 步`,
          `${steps.length} ${steps.length === 1 ? 'step' : 'steps'}`,
        )
      : undefined;

  const out: string[] = [
    '',
    formatSplitHeader(title, countLabel, safeBoxW, (s) => palette.title(s)),
    `  ${palette.rule('─'.repeat(safeBoxW))}`,
  ];

  const numColW = Math.max(2, String(steps.length).length + 1);
  const bodyIndent = ' '.repeat(4 + numColW + 2);

  for (let idx = 0; idx < steps.length; idx += 1) {
    const parsed = parseNextStepDisplay(steps[idx]!);
    const numPlain = `${idx + 1}.`;
    const numPad = ' '.repeat(Math.max(0, numColW - numPlain.length));
    const numStyled = `${palette.blue(numPlain, true)}${numPad}`;

    if (parsed.tag) {
      const introSuffix = parsed.intro
        ? `  ${palette.dim(`· ${parsed.intro}`)}`
        : '';
      out.push(`    ${numStyled}  ${palette.title(parsed.tag)}${introSuffix}`);
      if (parsed.isCommand) {
        out.push(`${bodyIndent}${palette.mono(parsed.body)}`);
      } else {
        for (const ln of wrapMultiline(parsed.body, proseW)) {
          out.push(`${bodyIndent}${palette.primary(ln)}`);
        }
      }
    } else if (parsed.isCommand) {
      if (parsed.intro) {
        out.push(`    ${numStyled}  ${palette.muted(parsed.intro)}`);
        out.push(`${bodyIndent}${palette.mono(parsed.body)}`);
      } else {
        out.push(`    ${numStyled}  ${palette.mono(parsed.body)}`);
      }
    } else {
      const wrapped = wrapMultiline(parsed.body, proseW);
      out.push(`    ${numStyled}  ${palette.primary(wrapped[0] ?? '')}`);
      for (let j = 1; j < wrapped.length; j += 1) {
        out.push(`${bodyIndent}${palette.primary(wrapped[j]!)}`);
      }
    }

    if (parsed.note) {
      for (const ln of wrapMultiline(parsed.note, proseW)) {
        out.push(`${bodyIndent}${palette.muted(ln)}`);
      }
    }

    if (idx < steps.length - 1) {
      out.push('');
    }
  }

  out.push('');
  return out;
};

export const printNextSteps = (
  title: string,
  steps: readonly string[],
  opts: NextStepsRenderOptions = {},
): void => {
  for (const line of formatNextStepsLines(title, steps, opts)) {
    console.log(line);
  }
};
