/**
 * 优雅 `SIGINT` (`Ctrl+C`) / `SIGTERM` 取消包装器 (对齐 ADR 0031):
 * 首次中断触发 AbortController 优雅清理 Chrome 与本地桥接并退 130 (SIGTERM 退 143);
 * 连续第二次 SIGINT 直接强制退出 130 防止进程挂死。
 */

export async function runWithSiteGateInterrupt<T>(
  onInterruptStart: () => void,
  task: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  const controller = new AbortController();
  let interruptedOnce = false;
  const onSigInt = (): void => {
    if (interruptedOnce) {
      process.exit(130);
    }
    interruptedOnce = true;
    onInterruptStart();
    controller.abort();
  };
  const onSigTerm = (): void => {
    if (interruptedOnce) {
      process.exit(143);
    }
    interruptedOnce = true;
    onInterruptStart();
    controller.abort();
  };
  process.on('SIGINT', onSigInt);
  process.on('SIGTERM', onSigTerm);
  try {
    return await task(controller.signal);
  } finally {
    process.off('SIGINT', onSigInt);
    process.off('SIGTERM', onSigTerm);
  }
}
