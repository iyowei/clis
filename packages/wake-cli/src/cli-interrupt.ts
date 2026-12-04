/**
 * `@iyowei/wake-cli` `SIGINT` 优雅取消与启动器重复信号防抖护盾 (ADR 0031)。
 */
const DUPLICATE_SIGINT_DEBOUNCE_MS = 400;

function armSigintTeardownShield(ms = 500): void {
  const shield = (): void => {};
  process.on('SIGINT', shield);
  const timer = setTimeout(() => {
    process.off('SIGINT', shield);
  }, ms);
  timer.unref?.();
}

/** 挂接一次 `SIGINT` 触发 AbortSignal、两次强退 130、收尾吸收启动器 100ms 延迟补发 */
export async function runWithWakeInterrupt<T>(
  stderrWrite: (chunk: string) => void,
  onInterrupt: () => void,
  execute: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  const controller = new AbortController();
  let sigintCount = 0;
  let firstSigintAt = 0;
  const onSigint = (): void => {
    const now = Date.now();
    if (
      sigintCount >= 1 &&
      now - firstSigintAt < DUPLICATE_SIGINT_DEBOUNCE_MS
    ) {
      return;
    }
    if (sigintCount === 0) firstSigintAt = now;
    sigintCount += 1;
    onInterrupt();
    if (sigintCount >= 2) {
      if (process.stderr.isTTY === true) stderrWrite('\n');
      process.exit(130);
    }
    controller.abort();
  };
  process.on('SIGINT', onSigint);
  try {
    return await execute(controller.signal);
  } finally {
    process.off('SIGINT', onSigint);
    if (sigintCount > 0) armSigintTeardownShield();
  }
}
