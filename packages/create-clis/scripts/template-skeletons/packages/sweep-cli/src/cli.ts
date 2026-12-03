/**
 * 示例 CLI 入口 (模板骨架): 薄壳形态 —— 命令面在这里, 领域逻辑在 API 包 ({{SCOPE}}/{{NAME}})。
 *
 * 生成后的项目应把它替换为自己的命令实现 (打包与发布自证见 package.json 与 scripts/)。
 * 退出码: 0 成功; 值解析与命令分发按需要扩展。
 */
import { readFileSync } from 'node:fs';

import { greet } from '{{SCOPE}}/{{NAME}}';

// 排版规范 (全仓所有 CLI 遵循): 多栏帮助文案按终端显示列宽 (CJK=2, ASCII=1) 将全部右栏左对齐到同一垂直列线
const HELP_TEXT = [
  '{{BIN_NAME}}: 示例命令行工具 (模板骨架)',
  '',
  '用法: {{BIN_NAME}} [--name <名字>] [--json] [--version] [--help]',
  '',
  '选项:',
  '  --name <名字>   要问候的名字 (缺省 world)',
  '  --json          以结构化 JSON 格式输出 (便于脚本与 AI 集成)',
  '  -V, --version   打印当前版本号',
  '  -h, --help      打印本帮助',
  '',
  '退出码:',
  '  0               执行成功',
  '  1               参数非法或执行失败',
].join('\n');

/** 读取当前 CLI 包版本号 (源码态 src/cli.ts 与打包态 dist/cli.js 同位于包根下一级) */
const readCliVersion = (): string => {
  try {
    const raw = readFileSync(
      new URL('../package.json', import.meta.url),
      'utf8',
    );
    const parsed = JSON.parse(raw) as { version?: unknown };
    return typeof parsed.version === 'string' ? parsed.version : 'unknown';
  } catch {
    return 'unknown';
  }
};

/** 解析最小示例参数: 支持 --version / -V、--help / -h、--json 与 --name <名字> */
const parseArgs = (
  argv: readonly string[],
):
  | { ok: true; help: boolean; version: boolean; json: boolean; who: string }
  | { ok: false; json: boolean; message: string } => {
  let help = false;
  let version = false;
  let json = false;
  let who = 'world';
  let errorMessage: string | undefined;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === undefined) continue;
    if (arg === '--') break;
    if (arg === '--version' || arg === '-V') version = true;
    else if (arg === '--help' || arg === '-h') help = true;
    else if (arg === '--json') json = true;
    else if (arg === '--name') {
      const next = argv[i + 1];
      if (next === undefined) {
        errorMessage ??= '参数 --name 缺少取值';
      } else {
        who = next;
        i += 1;
      }
    } else if (arg.startsWith('--name=')) {
      const value = arg.slice('--name='.length);
      if (value.length === 0) {
        errorMessage ??= '参数 --name 缺少取值';
      } else {
        who = value;
      }
    } else if (arg.startsWith('-')) {
      errorMessage ??= `未知选项: ${arg}`;
    }
  }
  if (errorMessage !== undefined) {
    return { ok: false, json, message: errorMessage };
  }
  return { ok: true, help, version, json, who };
};

const main = (): number => {
  const parsed = parseArgs(process.argv.slice(2));
  if (!parsed.ok) {
    if (parsed.json) {
      process.stderr.write(
        `${JSON.stringify({ ok: false, error: { code: 'INVALID_ARGUMENT', message: parsed.message } })}\n`,
      );
    } else {
      process.stderr.write(`${parsed.message}\n`);
    }
    return 1;
  }
  const { help, version, json, who } = parsed;
  if (version) {
    const ver = readCliVersion();
    process.stdout.write(
      json ? `${JSON.stringify({ ok: true, version: ver }, null, 2)}\n` : `${ver}\n`,
    );
    return 0;
  }
  if (help) {
    process.stdout.write(
      json
        ? `${JSON.stringify({ ok: true, help: HELP_TEXT }, null, 2)}\n`
        : `${HELP_TEXT}\n`,
    );
    return 0;
  }
  const greeting = greet({ who });
  process.stdout.write(
    json
      ? `${JSON.stringify({ ok: true, greeting }, null, 2)}\n`
      : `${greeting}\n`,
  );
  return 0;
};

process.exitCode = main();
