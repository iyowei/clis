/**
 * `@iyowei/fan` 零依赖内置双语辅助 (默认 `'zh'`, 供错误、告警与状态明细原生双语产出)。
 */
import type { FanErrorDetails } from './errors.ts';

export type FanLocale = 'zh' | 'en';

export function loc(
  locale: FanLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

/**
 * 将 macOS 系统工具 (`launchctl` / `sudo`) 的原始英文 stderr 转为清晰可读的双语原因。
 * 仅匹配系统级英文原样输出, 不做任何中译英反推。
 */
export function formatSystemErrorDetail(
  raw: string,
  locale: FanLocale | undefined,
): string {
  const clean = raw.replace(/\s+/g, ' ').trim();
  if (/Bootstrap failed:\s*5\b|Input\/output error/i.test(clean)) {
    return loc(
      locale,
      'macOS launchd 仍在卸载旧服务或拒绝加载 plist (错误码 5)',
      'macOS launchd was still unloading the previous daemon or rejected plist load (code 5)',
    );
  }
  if (
    /password is required|a terminal is required|not in the sudoers|incorrect password/i.test(
      clean,
    )
  ) {
    return loc(
      locale,
      '管理员权限未通过或已取消',
      'administrator authentication cancelled or denied',
    );
  }
  return clean;
}

/**
 * 根据结构化 `FanErrorDetails.reason` 生成双语错误文案 (供原生 C IPC 响应解码与结构化回退复用)。
 */
export function formatFanErrorFromDetails(
  details: FanErrorDetails,
  locale: FanLocale | undefined,
): string | undefined {
  const d = details;
  const detailText =
    d.detail !== undefined && d.detail !== ''
      ? formatSystemErrorDetail(d.detail, locale)
      : '';
  switch (d.reason) {
    case 'unsupported_platform':
      return loc(
        locale,
        `fan 仅支持 macOS AppleSMC (当前平台: ${d.platform ?? 'unknown'})`,
        `macOS AppleSMC fan control is only supported on macOS (current: ${d.platform ?? 'unknown'})`,
      );
    case 'missing_helper':
      return loc(
        locale,
        `缺少原生 AppleSMC 助手 (${d.path ?? 'assets/bin/fan-helper'}), 请重新安装 @iyowei/fan-cli 或 @iyowei/fan`,
        `Native AppleSMC helper binary is missing (${d.path ?? 'assets/bin/fan-helper'}); reinstall @iyowei/fan-cli or @iyowei/fan`,
      );
    case 'missing_python':
      return loc(
        locale,
        `缺少 macOS 运行时助手 (${d.path ?? 'fan-helper'})${detailText !== '' ? `: ${detailText}` : ''}`,
        `Required macOS runtime helper is unavailable (${d.path ?? 'fan-helper'})${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'smc_service_unavailable':
      return loc(
        locale,
        `AppleSMC 不可用${detailText !== '' ? `: ${detailText}` : ''}`,
        `AppleSMC unavailable${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'smc_timeout':
      return loc(
        locale,
        d.timeoutMs !== undefined
          ? `${d.elevate === true ? '写入' : '读取'} AppleSMC 超时 (${String(d.timeoutMs)}ms)`
          : '守护 SMC 锁争用超时',
        d.timeoutMs !== undefined
          ? `Timed out ${d.elevate === true ? 'writing to' : 'reading from'} AppleSMC (${String(d.timeoutMs)}ms)`
          : 'Daemon SMC lock contention timed out',
      );
    case 'daemon_suspended':
      return loc(
        locale,
        '后台守护已因系统睡眠、合盖或后台唤醒暂停写入, 请待唤醒或开盖后重试',
        'Background daemon temporarily suspended fan writes (sleep/clamshell/DarkWake); retry once awake',
      );
    case 'smc_command_failed':
      return loc(
        locale,
        `AppleSMC 调用失败${detailText !== '' ? `: ${detailText}` : ''}`,
        `AppleSMC command failed${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'no_fans':
      return loc(
        locale,
        '未检测到受控风扇',
        'No controllable fans detected via AppleSMC',
      );
    case 'invalid_fan_index':
      return loc(
        locale,
        `无效的风扇编号 ${String(d.fanIndex ?? '')}${d.maxIndex !== undefined ? ` (可用范围: 0..${String(d.maxIndex)})` : ''}`,
        `Invalid fan index ${String(d.fanIndex ?? '')}${d.maxIndex !== undefined ? ` (available: 0..${String(d.maxIndex)})` : ''}`,
      );
    case 'fan_not_found':
      return loc(
        locale,
        `未找到编号为 ${String(d.fanIndex ?? '')} 的风扇`,
        `Fan ${String(d.fanIndex ?? '')} not found`,
      );
    case 'empty_speed':
      return loc(locale, '转速不能为空', 'Target speed cannot be empty');
    case 'relative_speed_unsupported':
      return loc(
        locale,
        `不支持相对增减写法 "${d.received ?? ''}", 请直接指定目标 RPM 或百分比`,
        `Relative speed "${d.received ?? ''}" is not supported; pass an absolute RPM or percentage`,
      );
    case 'invalid_speed_format':
      return loc(
        locale,
        `无法识别的转速格式: ${d.received ?? ''} (请输入正数 RPM 如 3000, 或百分比如 60%)`,
        `Unrecognized speed format: ${d.received ?? ''} (pass positive RPM like 3000, or percentage like 60%)`,
      );
    case 'invalid_percent':
      return loc(
        locale,
        `百分比必须在 0% 到 100% 之间${d.received !== undefined ? `, 收到 ${d.received}` : ''}`,
        `Percentage must be between 0% and 100%${d.received !== undefined ? `, received ${d.received}` : ''}`,
      );
    case 'invalid_rpm':
      return loc(
        locale,
        `RPM 必须为正数${d.received !== undefined ? `, 收到 ${d.received}` : ''}`,
        `RPM must be a positive number${d.received !== undefined ? `, received ${d.received}` : ''}`,
      );
    case 'speed_out_of_range':
      return loc(
        locale,
        `目标转速 ${d.received ?? ''} RPM 超出允许范围 ${String(d.minRpm ?? 0)}-${String(d.maxRpm ?? 0)}`,
        `Target speed ${d.received ?? ''} RPM is outside allowed range ${String(d.minRpm ?? 0)}-${String(d.maxRpm ?? 0)} RPM`,
      );
    case 'invalid_boost_temp':
      return loc(
        locale,
        `积极散热阈值必须为合法摄氏温度数字 (允许 ${String(d.minTempC ?? 30)}-${String(d.maxTempC ?? 85)}°C)`,
        `Boost threshold must be a valid Celsius temperature (allowed ${String(d.minTempC ?? 30)}-${String(d.maxTempC ?? 85)}°C)`,
      );
    case 'boost_temp_out_of_range':
      return loc(
        locale,
        `积极散热阈值 ${d.received ?? ''}°C 超出允许范围 ${String(d.minTempC ?? 30)}-${String(d.maxTempC ?? 85)}°C`,
        `Boost threshold ${d.received ?? ''}°C is outside allowed range ${String(d.minTempC ?? 30)}-${String(d.maxTempC ?? 85)}°C`,
      );
    case 'boost_range_invalid': {
      const start = d.startTempC ?? 45;
      const full = d.fullTempC ?? 63;
      const span = d.minSpanC ?? 5;
      const suggested =
        start <= 58 + 1e-9
          ? 63
          : Math.min(95, Math.round((start + 18) * 10) / 10);
      return loc(
        locale,
        `起始阈值 (${String(start)}°C) 须比满速阈值 (${String(full)}°C) 至少低 ${String(span)}°C, 请同时指定满速温度 (如 fan boost ${String(start)} ${String(suggested)})`,
        `Start temp (${String(start)}°C) must be at least ${String(span)}°C below full-speed temp (${String(full)}°C); pass both, e.g. 'fan boost ${String(start)} ${String(suggested)}'`,
      );
    }
    case 'missing_sudo':
      return loc(
        locale,
        `需要 root 权限, 但找不到 ${d.path ?? '/usr/bin/sudo'}`,
        `Administrator privileges are required, but ${d.path ?? '/usr/bin/sudo'} was not found`,
      );
    case 'sudo_denied':
      return loc(
        locale,
        '管理员权限未通过或已取消',
        'Administrator privileges required (sudo authentication cancelled or denied)',
      );
    case 'untrusted_env_path':
      return loc(
        locale,
        `特权操作禁止通过环境变量覆写路径${d.path ? ` (${d.path})` : ''}`,
        `Refused untrusted environment path override in privileged operation${d.path ? ` (${d.path})` : ''}`,
      );
    case 'ipc_unavailable':
      return loc(
        locale,
        `本地守护 IPC 不可用${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
        `Local daemon IPC socket is unavailable${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'ipc_untrusted':
      return loc(
        locale,
        `拒绝不可信的本地守护 IPC 套接字${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
        `Refused untrusted daemon IPC socket${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'ipc_unauthorized':
      return loc(
        locale,
        `本地守护 IPC 拒绝未授权调用方${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
        `Daemon IPC rejected unauthorized caller${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'daemon_sync_failed':
      return loc(
        locale,
        `硬件与持久化配置已更新, 但后台守护同步失败${detailText !== '' ? `: ${detailText}` : ''}`,
        `Hardware & saved state updated, but background daemon sync failed${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'daemon_failed':
      return loc(
        locale,
        `操作 LaunchDaemon 失败${detailText !== '' ? `: ${detailText}` : ''}`,
        `LaunchDaemon operation failed${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    case 'state_corrupt':
      return loc(
        locale,
        `持久化状态文件损坏${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
        `Corrupted fan state file${d.path ? ` (${d.path})` : ''}${detailText !== '' ? `: ${detailText}` : ''}`,
      );
    default:
      return undefined;
  }
}
