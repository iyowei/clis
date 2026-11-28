/**
 * 包管理器升级子进程失败尾部日志净化与错误指引渲染 (中英双语)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';

import { type PackageManager } from './detect.ts';
import { type ExecuteUpgradeResult } from './exec-async.ts';
import { type UpdateUi, sanitizeMultilineTail } from './ui.ts';
import { type UpdateIORef, sanitize } from './update-helpers.ts';

function emitCapturedFailureTail(
  result: ExecuteUpgradeResult,
  verbose: boolean,
  io: UpdateIORef,
  ui: UpdateUi,
  locale: Locale,
): void {
  if (verbose || typeof result.capturedOutput !== 'string') return;
  const tail = sanitizeMultilineTail(result.capturedOutput);
  if (tail.lines.length === 0) return;
  const isClipped = result.truncated === true || tail.clipped;
  io.err(
    ui.errorHint(
      isClipped
        ? t(
            locale,
            '底层输出摘要 (仅显示末尾):',
            'Package manager output (tail):',
          )
        : t(locale, '底层输出摘要:', 'Package manager output:'),
    ),
  );
  for (const line of tail.lines) {
    io.err(ui.errorLogLine(line));
  }
}

export function emitUpgradeExecutionFailure(input: {
  result: ExecuteUpgradeResult;
  binName: string;
  targetPm: PackageManager;
  platform: NodeJS.Platform;
  displayCommand: string;
  verbose: boolean;
  io: UpdateIORef;
  ui: UpdateUi;
  locale: Locale;
}): number {
  const {
    result,
    binName,
    targetPm,
    platform,
    displayCommand,
    verbose,
    io,
    ui,
    locale,
  } = input;
  const manualHint = t(
    locale,
    `手动更新命令: ${displayCommand}`,
    `Run manually: ${displayCommand}`,
  );
  if (result.error !== undefined) {
    io.err(
      ui.error(
        t(
          locale,
          `更新命令启动失败: ${sanitize(result.error.message)}`,
          `Failed to launch package manager: ${sanitize(result.error.message)}`,
        ),
      ),
    );
    emitCapturedFailureTail(result, verbose, io, ui, locale);
    io.err(ui.errorHint(manualHint));
    return 1;
  }
  if (result.signal !== undefined && result.signal !== null) {
    io.err(
      ui.error(
        t(
          locale,
          `更新进程被信号中断 (${result.signal})`,
          `Upgrade interrupted by signal (${result.signal})`,
        ),
      ),
    );
    emitCapturedFailureTail(result, verbose, io, ui, locale);
    io.err(ui.errorHint(manualHint));
    return 1;
  }
  io.err(
    ui.error(
      t(
        locale,
        `更新失败 (${targetPm} 退出码 ${String(result.status ?? 1)})`,
        `Upgrade failed (${targetPm} exited with code ${String(result.status ?? 1)})`,
      ),
    ),
  );
  emitCapturedFailureTail(result, verbose, io, ui, locale);
  if (platform === 'win32') {
    io.err(
      ui.errorHint(
        t(
          locale,
          `Windows 提示: 当前正在运行的 ${sanitize(binName)} 自身可执行/shim 文件可能被系统锁定 (EBUSY / EPERM), 请退出当前命令并关闭其他占用终端后直接执行下方命令:`,
          `Windows note: The running '${sanitize(binName)}' shim may be locked (EBUSY / EPERM); close active terminals and run manually:`,
        ),
      ),
    );
  }
  if (targetPm === 'pnpm') {
    io.err(
      ui.errorHint(
        t(
          locale,
          'pnpm 提示: 若提示未配置全局 bin 目录, 请检查 PNPM_HOME 环境变量或先运行 pnpm setup。',
          "pnpm note: If global bin directory is unconfigured, check PNPM_HOME or run 'pnpm setup'.",
        ),
      ),
    );
  }
  io.err(ui.errorHint(manualHint));
  return 1;
}
