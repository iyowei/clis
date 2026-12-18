/**
 * Rust Workspace 格式化、静态分析与单元测试统一入口 (Cargo.toml / packages/* Rust 成员):
 * 沉淀 `cargo fmt`、`cargo clippy --workspace --all-targets -- -D warnings` 与
 * `cargo test --workspace` 进仓库工程链。
 *
 * 跨平台与模板兼容口径:
 * - 仓根不存在 `Cargo.toml` 时 (如 `create-clis` 生成的纯 TS 新仓) 静默跳过并返回 0;
 * - 存在 `Cargo.toml` 时按模式运行格式化、Clippy 与单元测试, 失败返回非零退出码。
 *
 * 用法:
 *   bun scripts/lint-rust.ts [--check | --lint | --format | --fix | --format-check | --test]
 */
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';

export type RustMode = 'check' | 'lint' | 'format' | 'format-check' | 'test';

export interface RustCheckResult {
  ok: boolean;
  skipped: boolean;
  skipReason?: string;
  messages: string[];
}

const DEFAULT_REPO_ROOT = resolve(import.meta.dir, '..');

/** 解析命令行模式旗标 */
export function parseRustMode(argv: readonly string[]): RustMode {
  for (const arg of argv) {
    if (arg === '--format' || arg === '--fix') return 'format';
    if (arg === '--format-check') return 'format-check';
    if (arg === '--lint') return 'lint';
    if (arg === '--test') return 'test';
    if (arg === '--check') return 'check';
    if (arg === '--help' || arg === '-h') {
      process.stdout.write(
        '用法: bun scripts/lint-rust.ts [--check | --lint | --format | --fix | --format-check | --test]\n',
      );
      process.exit(0);
    }
    throw new Error(`未知参数: ${arg}`);
  }
  return 'check';
}

function runCargoStep(
  cargoBin: string,
  args: readonly string[],
  repoRoot: string,
  timeoutMs: number,
  label: string,
): { ok: boolean; message: string } {
  const res = spawnSync(cargoBin, args, {
    cwd: repoRoot,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: timeoutMs,
  });
  if (res.error !== undefined) {
    return {
      ok: false,
      message: `${label} 启动失败: ${res.error.message}`,
    };
  }
  if (res.status === 0) {
    return { ok: true, message: `${label} 通过` };
  }
  const detail = [res.stdout.trim(), res.stderr.trim()]
    .filter((s) => s !== '')
    .join('\n');
  return {
    ok: false,
    message: `${label} 未通过:\n${detail || `exit ${String(res.status)}`}`,
  };
}

/** 解析本机 cargo 可执行文件路径 */
export function resolveCargoBin(): string | null {
  const probe = spawnSync('cargo', ['--version'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'ignore'],
    timeout: 20_000,
  });
  return probe.status === 0 ? 'cargo' : null;
}

/** 执行 Rust Workspace 检查/格式化/测试主流程 */
export function runRustCheck(options: {
  mode: RustMode;
  repoRoot?: string;
}): RustCheckResult {
  const repoRoot = options.repoRoot ?? DEFAULT_REPO_ROOT;
  if (!existsSync(join(repoRoot, 'Cargo.toml'))) {
    return {
      ok: true,
      skipped: true,
      skipReason: '未检测到 Cargo.toml, 跳过 Rust Workspace 检查',
      messages: [],
    };
  }

  const cargoBin = resolveCargoBin();
  if (cargoBin === null) {
    return {
      ok: false,
      skipped: false,
      messages: ['未找到 cargo 工具链 (请安装 Rust: https://rustup.rs/)'],
    };
  }

  const messages: string[] = [];
  let ok = true;

  if (
    options.mode === 'format' ||
    options.mode === 'format-check' ||
    options.mode === 'check'
  ) {
    const write = options.mode === 'format';
    const r = runCargoStep(
      cargoBin,
      write ? ['fmt', '--all'] : ['fmt', '--all', '--', '--check'],
      repoRoot,
      60_000,
      write ? 'cargo fmt --all' : 'cargo fmt --check',
    );
    messages.push(r.message);
    if (!r.ok) ok = false;
  }

  if (options.mode === 'lint' || options.mode === 'check') {
    const r = runCargoStep(
      cargoBin,
      ['clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'],
      repoRoot,
      900_000,
      'cargo clippy --workspace',
    );
    messages.push(r.message);
    if (!r.ok) ok = false;
  }

  if (options.mode === 'test' || options.mode === 'check') {
    const r = runCargoStep(
      cargoBin,
      ['test', '--workspace'],
      repoRoot,
      900_000,
      'cargo test --workspace',
    );
    messages.push(r.message);
    if (!r.ok) ok = false;
  }

  return { ok, skipped: false, messages };
}

function main(): void {
  let mode: RustMode;
  try {
    mode = parseRustMode(process.argv.slice(2));
  } catch (err) {
    process.stderr.write(
      `${err instanceof Error ? err.message : String(err)}\n`,
    );
    process.exit(2);
  }
  const result = runRustCheck({ mode });
  if (result.skipped) {
    process.stdout.write(`${result.skipReason}\n`);
    return;
  }
  for (const msg of result.messages) {
    if (result.ok) process.stdout.write(`${msg}\n`);
    else process.stderr.write(`${msg}\n`);
  }
  if (!result.ok) process.exit(1);
  process.stdout.write('Rust Workspace 门禁全绿 ✓\n');
}

if (import.meta.main) main();
