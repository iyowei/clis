/**
 * `scripts/new-tool.ts` 使用的 CLI 入口薄壳模板生成器 (拆出以严守单文件与单函数行数门禁)。
 */
import type { NewToolSpec } from './new-tool-templates.ts';

function renderHelpSnippet(spec: NewToolSpec): string {
  return `function renderHelp(version: string, locale: Locale): string {
  const isEn = locale === 'en';
  const s = createHelpStyles(false);
  const commands: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['lang', 'Show or save display language (system | en | zh)'],
        ['update', 'Upgrade CLI via detected installer (--check to inspect)'],
        ['uninstall', 'Remove CLI and config (--dry-run / --keep-config)'],
      ]
    : [
        ['lang', '查看或设置显示语言 (system | en | zh, 默认 system)'],
        ['update', '自动识别安装器升级到最新版 (--check 仅检查)'],
        ['uninstall', '彻底卸载 CLI 与配置 (--dry-run 预览 / --keep-config)'],
      ];
  const options: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['--json', 'Emit machine-readable JSON output'],
        ['--lang <system|en|zh>', 'Override output language for this run'],
        ['-V, --version', 'Print version'],
        ['-h, --help', 'Show this help'],
      ]
    : [
        ['--json', '输出结构化 JSON 结果 (便于脚本与 AI 集成)'],
        ['--lang <system|en|zh>', '单次覆盖输出语言 (默认 system)'],
        ['-V, --version', '输出版本号'],
        ['-h, --help', '显示本帮助'],
      ];
  const descCol = computeHelpDescColumn([
    ...commands.map(([name]) => name),
    ...options.map(([flag]) => flag),
    '0',
    '1',
  ]);
  const desc = isEn ? ${JSON.stringify(spec.descEn)} : ${JSON.stringify(spec.descZh)};
  const singleTitle = \`  \${BIN} v\${version} - \${desc}\`;
  const headerLines =
    displayWidth(singleTitle) <= 80
      ? [singleTitle]
      : [\`  \${BIN} v\${version}\`, \`  \${s.dim(desc)}\`];
  const lines = [
    '',
    ...headerLines,
    \`  \${s.dim(HELP_RULE)}\`,
    '',
    \`  \${s.section(t(locale, '用法', 'Usage'))}\`,
    \`    \${BIN} \${t(locale, '[选项]', '[options]')}\`,
    \`    \${BIN} \${t(locale, '<子命令> [选项]', '<command> [options]')}\`,
    '',
    \`  \${s.section(t(locale, '子命令', 'Commands'))}\`,
    ...commands.map(([name, desc]) =>
      alignHelpRow(s.bold(name), name, s.dim(desc), descCol),
    ),
    '',
    \`  \${s.section(t(locale, '选项', 'Options'))}\`,
    ...options.map(([flag, desc]) =>
      alignHelpRow(s.token(flag), flag, s.dim(desc), descCol),
    ),
    '',
    ...formatExitAndDocsSection({
      locale,
      color: false,
      descCol,
      exitZeroDesc: t(locale, '执行成功', 'Success'),
      exitOneDesc: t(
        locale,
        '参数或运行期错误',
        'Invalid arguments or runtime error',
      ),
      docsUrl: DOCS_URL,
    }),
  ];
  return lines.join('\\n');
}`;
}

function renderRunCliSnippet(spec: NewToolSpec): string {
  const runBody =
    spec.apiPackage !== undefined
      ? 'const result = run({ locale });'
      : `const result = {
    ok: true as const,
    message:
      locale === 'en' ? '${spec.id} is ready.' : '${spec.id} 已就绪。',
  };`;

  return `function peelJson(
  argv: readonly string[],
  valueFlags: ReadonlySet<string>,
): { json: boolean; clean: string[] } {
  let json = false;
  let afterDash = false;
  let expectValue = false;
  const clean: string[] = [];
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (afterDash) {
      clean.push(tok);
      continue;
    }
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') {
        json = true;
        clean.push(tok);
        continue;
      }
      if (tok === '--' || !tok.startsWith('-')) {
        clean.push(tok);
        continue;
      }
      // 非 '--' 的旗标形态未作为取值消耗, 落入当前轮正常解析
    }
    if (tok === '--') {
      afterDash = true;
      clean.push(tok);
      continue;
    }
    if (tok === '--json') {
      json = true;
      continue;
    }
    if (valueFlags.has(tok)) expectValue = true;
    clean.push(tok);
  }
  return { json, clean };
}

function subcommandValueFlags(argv: readonly string[]): ReadonlySet<string> {
  let i = 0;
  while (i < argv.length) {
    const tok = argv[i]!;
    if (tok === '--json') {
      i += 1;
      continue;
    }
    if (tok === '--lang') {
      const next = argv[i + 1];
      i += next !== undefined && !next.startsWith('-') ? 2 : 1;
      continue;
    }
    if (tok.startsWith('--lang=')) {
      i += 1;
      continue;
    }
    break;
  }
  const head = argv[i];
  if (head === 'update') return new Set([...UPDATE_VALUE_FLAGS, '--lang']);
  if (head === 'uninstall') return new Set([...UNINSTALL_VALUE_FLAGS, '--lang']);
  if (head === 'lang') return new Set(['--lang']);
  return new Set(['--lang']);
}

export async function runCli(argv: readonly string[]): Promise<number> {
  const subValueFlags = subcommandValueFlags(argv);
  const wantJsonRaw = peelJson(argv, subValueFlags).json;

  const baseResolved = resolveCliLocale({ toolName: TOOL_NAME });
  const baseLocale = baseResolved.locale;
  const stripped = stripLangArgs(argv, {
    fallbackLocale: baseLocale,
    systemLocale: baseResolved.system.locale,
    valueFlags: subValueFlags,
  });
  if (stripped.error !== undefined) {
    emitError(stripped.error, 'INVALID_ARGUMENT', wantJsonRaw);
    return 1;
  }

  const locale = resolveCliLocale({
    toolName: TOOL_NAME,
    flag: stripped.lang,
  }).locale;
  const peeled = peelJson(stripped.argv, subValueFlags);
  const json = peeled.json;
  const version = readPackageMeta(import.meta.url, locale).version;

  if (peeled.clean[0] === 'lang') {
    return runLangCommand({
      toolName: TOOL_NAME,
      binName: BIN,
      docsUrl: DOCS_URL,
      argv: peeled.clean.slice(1),
      flag: stripped.lang,
      supportsJson: true,
      json,
    });
  }
  if (peeled.clean[0] === 'update') {
    return await runSelfUpdate({
      binName: BIN,
      toolName: TOOL_NAME,
      docsUrl: DOCS_URL,
      entryMetaUrl: import.meta.url,
      argv: peeled.clean.slice(1),
      json,
      locale,
    });
  }
  if (peeled.clean[0] === 'uninstall') {
    return await runSelfUninstall({
      binName: BIN,
      toolName: TOOL_NAME,
      docsUrl: DOCS_URL,
      entryMetaUrl: import.meta.url,
      argv: peeled.clean.slice(1),
      json,
      locale,
    });
  }
  let wantVersion = false;
  let wantHelp = false;
  let afterDash = false;
  for (const arg of peeled.clean) {
    if (!afterDash && arg === '--') {
      afterDash = true;
      continue;
    }
    if (!afterDash && (arg === '-V' || arg === '--version')) {
      wantVersion = true;
      continue;
    }
    if (!afterDash && (arg === '-h' || arg === '--help')) {
      wantHelp = true;
      continue;
    }
    emitError(
      t(locale, \`未知参数: \${arg}\`, \`Unknown argument: \${arg}\`),
      'INVALID_ARGUMENT',
      json,
    );
    return 1;
  }
  if (wantVersion) {
    process.stdout.write(
      json
        ? \`\${JSON.stringify({ ok: true, version }, null, 2)}\\n\`
        : \`\${version}\\n\`,
    );
    return 0;
  }
  if (wantHelp) {
    const help = renderHelp(version, locale);
    process.stdout.write(
      json
        ? \`\${JSON.stringify({ ok: true, help }, null, 2)}\\n\`
        : help.endsWith('\\n')
          ? help
          : \`\${help}\\n\`,
    );
    return 0;
  }
  ${runBody}
  process.stdout.write(
    json ? \`\${JSON.stringify(result, null, 2)}\\n\` : \`\${result.message}\\n\`,
  );
  return 0;
}`;
}

/** 生成极简合规双语 CLI 入口 `src/cli.ts` */
export function renderCliEntryTs(spec: NewToolSpec): string {
  const apiImport =
    spec.apiPackage !== undefined
      ? `import { run } from '${spec.apiPackage}';\n`
      : '';

  return `/**
 * \`${spec.cliPackage}\` CLI 入口薄壳 (原生双语 + AI Agent 确定性 JSON 契约 + 自更新/卸载)。
 */
import { realpathSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  HELP_RULE,
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  createHelpStyles,
  displayWidth,
  formatExitAndDocsSection,
  resolveCliLocale,
  runLangCommand,
  sanitizeCliText,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  readPackageMeta,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
${apiImport}
const BIN = '${spec.bin}';
const TOOL_NAME = '${spec.id}';
const DOCS_URL =
  'https://github.com/${spec.repo}/tree/main/${spec.cliDir}';

function emitError(message: string, code: string, json: boolean): void {
  const safeMsg = sanitizeCliText(message);
  if (json) {
    process.stderr.write(
      \`\${JSON.stringify({ ok: false, error: { code, message: safeMsg } })}\\n\`,
    );
    return;
  }
  process.stderr.write(\`\${safeMsg}\\n\`);
}

function normalizeFsPath(p: string): string {
  let abs = resolve(p);
  try {
    abs = (realpathSync.native ?? realpathSync)(abs);
  } catch {
    // realpath 不可用时退回规范绝对路径
  }
  if (/^\\\\\\\\\\?\\\\unc\\\\/i.test(abs)) abs = \`\\\\\\\\\${abs.slice(8)}\`;
  else if (abs.startsWith('\\\\\\\\?\\\\')) abs = abs.slice(4);
  return process.platform === 'win32' ? abs.toLowerCase() : abs;
}

function isCliEntry(): boolean {
  const entryArg = process.argv[1];
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const selfPath = fileURLToPath(import.meta.url);
  const launcherPath = join(dirname(dirname(selfPath)), 'bin', \`\${BIN}.mjs\`);
  const invoked = normalizeFsPath(entryArg);
  return (
    invoked === normalizeFsPath(selfPath) ||
    invoked === normalizeFsPath(launcherPath)
  );
}

${renderHelpSnippet(spec)}

${renderRunCliSnippet(spec)}

if (isCliEntry()) {
  process.exitCode = await runCli(process.argv.slice(2));
}
`;
}
