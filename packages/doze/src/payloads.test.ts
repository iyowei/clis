import { describe, expect, test } from 'bun:test';

import { parseRemoteDoctorOutput } from './doctor-parsers.ts';
import { isDozeError } from './errors.ts';
import {
  parseLinuxSystemdInhibit,
  parseMacosPmsetAssertions,
  parseRemoteDispatchOutput,
  parseSshConfigOutput,
  parseUnameOsOutput,
  parseWindowsPowercfgRequests,
} from './parsers.ts';
import {
  buildLinuxDoctorArgs,
  buildLinuxSleepArgs,
  buildMacosDoctorArgs,
  buildMacosSleepArgs,
  buildRemoteSleepArgs,
  buildWindowsDoctorArgs,
  buildWindowsProbeArgs,
  buildWindowsSleepArgs,
  describePlannedCommand,
} from './payloads.ts';

function decodeEncodedCommand(args: readonly string[]): string {
  const b64 = args[4]!;
  return Buffer.from(b64, 'base64').toString('utf16le');
}

describe('@iyowei/doze 跨 OS 载荷安全与解析器', () => {
  test('Windows 休眠载荷使用 -EncodedCommand、严格低于 cmd.exe 8191 上限且显式传 SetSuspendState 参数', () => {
    const sleepArgs = buildWindowsSleepArgs('sleep', 1_500);
    expect(sleepArgs.slice(0, 4)).toEqual([
      'powershell.exe',
      '-NoProfile',
      '-NonInteractive',
      '-EncodedCommand',
    ]);
    expect(/^[A-Za-z0-9+/=]+$/.test(sleepArgs[4]!)).toBe(true);
    expect(sleepArgs.join(' ').length).toBeLessThan(7_000);

    const sleepScript = decodeEncodedCommand(sleepArgs);
    expect(sleepScript).toContain('SeShutdownPrivilege');
    expect(sleepScript).toContain('Pack=4');
    expect(sleepScript).toContain(
      'static extern byte SetSuspendState(byte h,byte f,byte d)',
    );
    // 规避 Windows PowerShell 5.1 无 PTY (`ssh -T`) 下赋值 [Console]::OutputEncoding 抛 ERROR_INVALID_HANDLE
    expect(sleepScript).not.toContain('[Console]::OutputEncoding');
    expect(sleepScript).toContain('[Console]::OpenStandardOutput()');
    // 子脚本用单引号与整数 0/1 拼接, 绝不含双引号 $false/$true 展开风险; 优先 CIM Win32_Process::Create 脱离 SSH Job Object
    expect(sleepScript).toContain("[void][DozePwr]::Go(0)'");
    expect(sleepScript).not.toContain('Go($false)');
    expect(sleepScript).toContain('Start-Sleep -Milliseconds 1500');
    expect(sleepScript).toContain('Invoke-CimMethod -ClassName Win32_Process');
    expect(sleepScript).toContain('Start-Process');
    expect(sleepScript).not.toContain('[DozePwr]::HibOk()');

    const hibArgs = buildWindowsSleepArgs('hibernate', 600_000);
    expect(hibArgs.join(' ').length).toBeLessThan(7_000);
    const hibScript = decodeEncodedCommand(hibArgs);
    expect(hibScript).toContain('[DozePwr]::HibOk()');
    expect(hibScript).toContain("[void][DozePwr]::Go(1)'");
    expect(hibScript).not.toContain('Go($true)');

    const docArgs = buildWindowsDoctorArgs();
    expect(docArgs.join(' ').length).toBeLessThan(7_000);
    const docScript = decodeEncodedCommand(docArgs);
    expect(docScript).toContain('powercfg.exe /requests');
    // 纵深防御: 只读 doctor 载荷绝不包含 SetSuspendState 且绝不赋值 [Console]::OutputEncoding
    expect(docScript).not.toContain('SetSuspendState');
    expect(docScript).not.toContain('[Console]::OutputEncoding');
    expect(docScript).toContain('[Console]::OpenStandardOutput()');

    const probeArgs = buildWindowsProbeArgs();
    expect(decodeEncodedCommand(probeArgs)).toContain('DOZE_OS=windows');
  });

  test('Linux 与 macOS POSIX 载荷体内无单引号/反斜杠/感叹号/换行 (兼容 sh/bash/zsh/fish/csh)', () => {
    const samples = [
      ...buildLinuxSleepArgs('sleep', 1_500),
      ...buildLinuxSleepArgs('hibernate', 0),
      ...buildLinuxDoctorArgs(),
      ...buildMacosSleepArgs('sleep', 2_000),
      ...buildMacosDoctorArgs(),
    ];
    for (const cmd of samples) {
      expect(cmd.startsWith("sh -c '")).toBe(true);
      expect(cmd.endsWith("'")).toBe(true);
      const inner = cmd.slice("sh -c '".length, -1);
      expect(inner).not.toContain("'");
      expect(inner).not.toContain('\\');
      expect(inner).not.toContain('!');
      expect(inner).not.toContain('\n');
    }
  });

  test('macOS 拒绝 --hibernate 并抛出 UNSUPPORTED_MODE', () => {
    try {
      buildRemoteSleepArgs('macos', 'hibernate', 1_500, 'en');
      expect.unreachable();
    } catch (err) {
      expect(isDozeError(err)).toBe(true);
      if (isDozeError(err)) {
        expect(err.code).toBe('UNSUPPORTED_MODE');
        expect(/[\u4e00-\u9fff]/.test(err.message)).toBe(false);
      }
    }
    expect(describePlannedCommand('windows', 'sleep', 1_500)).toContain(
      'hibernate=false',
    );
    expect(describePlannedCommand('macos', 'sleep', 0)).toContain('immediate');
  });
});

describe('@iyowei/doze 远端输出与唤醒锁解析器', () => {
  test('parseSshConfigOutput 解析 hostname/port/user 与 ProxyJump (忽略 none)', () => {
    const parsed = parseSshConfigOutput(
      [
        'user admin',
        'hostname 192.168.1.50',
        'port 2222',
        'proxyjump none',
        'proxycommand none',
      ].join('\n'),
    );
    expect(parsed).toEqual({
      hostname: '192.168.1.50',
      port: 2222,
      user: 'admin',
    });

    const jumped = parseSshConfigOutput(
      'hostname 10.0.0.8\nport 22\nproxyjump bastion\n',
    );
    expect(jumped?.proxyJump).toBe('bastion');
  });

  test('parseUnameOsOutput 识别 macOS / Linux / Git-Bash Windows', () => {
    expect(parseUnameOsOutput('Darwin\n')).toBe('macos');
    expect(parseUnameOsOutput('Linux\n')).toBe('linux');
    expect(parseUnameOsOutput('MINGW64_NT-10.0-22631\n')).toBe('windows');
    expect(parseUnameOsOutput('unknown-os\n')).toBeNull();
  });

  test('parseRemoteDispatchOutput 严格校验成功标记并映射结构化错误码', () => {
    expect(
      parseRemoteDispatchOutput(
        'Welcome banner\nDOZE_JSON:{"ok":true,"dispatched":true,"command":"PowrProf.dll::SetSuspendState"}\n',
        '',
      ),
    ).toEqual({ remoteCommand: 'PowrProf.dll::SetSuspendState' });

    expect(
      parseRemoteDispatchOutput('DOZE_OK=1\nDOZE_CMD=systemctl suspend\n', ''),
    ).toEqual({ remoteCommand: 'systemctl suspend' });

    try {
      parseRemoteDispatchOutput(
        'DOZE_JSON:{"ok":false,"code":"PERMISSION_DENIED","win32Error":1300}\n',
        '',
        'zh',
      );
      expect.unreachable();
    } catch (err) {
      expect(isDozeError(err) && err.code === 'PERMISSION_DENIED').toBe(true);
      if (isDozeError(err)) expect(err.message).toContain('缺少休眠特权');
    }

    try {
      parseRemoteDispatchOutput(
        'DOZE_JSON:{"ok":false,"code":"UNSUPPORTED_MODE"}\n',
        '',
        'en',
      );
      expect.unreachable();
    } catch (err) {
      expect(isDozeError(err) && err.code === 'UNSUPPORTED_MODE').toBe(true);
      if (isDozeError(err)) {
        expect(/[\u4e00-\u9fff]/.test(err.message)).toBe(false);
      }
    }

    expect(() =>
      parseRemoteDispatchOutput('DOZE_ERR=COMMAND_UNAVAILABLE\n', ''),
    ).toThrow();
    expect(() => parseRemoteDispatchOutput('random stdout', '')).toThrow();
  });

  test('parseWindowsPowercfgRequests 同时兼容英文与简体中文 Windows 输出', () => {
    const enOut = [
      'DISPLAY:',
      'None.',
      '',
      'SYSTEM:',
      '[PROCESS] \\Device\\HarddiskVolume3\\Program Files\\App\\video.exe',
      'Playing audio stream',
      '',
      'AWAYMODE:',
      'None.',
    ].join('\r\n');
    expect(parseWindowsPowercfgRequests(enOut)).toEqual([
      {
        category: 'SYSTEM/PROCESS',
        process: '\\Device\\HarddiskVolume3\\Program Files\\App\\video.exe',
        reason: 'Playing audio stream',
      },
    ]);

    const zhOut = [
      'DISPLAY:',
      '无。',
      '',
      'SYSTEM:',
      '[DRIVER] Realtek High Definition Audio',
      '音频流正在使用中。',
      '',
      'AWAYMODE:',
      '无。',
      '',
      '执行:',
      '[PROCESS] \\Device\\HarddiskVolume3\\Windows\\System32\\MoUsoCoreWorker.exe',
      'Windows Update',
    ].join('\r\n');
    expect(parseWindowsPowercfgRequests(zhOut)).toEqual([
      {
        category: 'SYSTEM/DRIVER',
        process: 'Realtek High Definition Audio',
        reason: '音频流正在使用中。',
      },
      {
        category: 'EXECUTION/PROCESS',
        process:
          '\\Device\\HarddiskVolume3\\Windows\\System32\\MoUsoCoreWorker.exe',
        reason: 'Windows Update',
      },
    ]);
  });

  test('parseLinuxSystemdInhibit 与 parseMacosPmsetAssertions 准确筛选休眠阻塞进程', () => {
    const inhibit = [
      'ModemManager  0 root  912 ModemManager  sleep  ModemManager needs to reset devices  block',
      'UPower        0 root  600 upowerd       sleep  Pause device polling                 delay',
      'GNOME Shell   1000 me 1200 gnome-shell  idle   Screen active                        block',
    ].join('\n');
    expect(parseLinuxSystemdInhibit(inhibit)).toEqual([
      {
        category: 'systemd-inhibit',
        process: 'ModemManager',
        reason: 'ModemManager needs to reset devices',
      },
    ]);

    const pmset = [
      'Listed by owning process:',
      '   pid 321(caffeinate): [0x00001] 00:05:12 PreventUserIdleSystemSleep named: "caffeinate command-line tool"',
      '   pid 456(WindowServer): [0x00002] 00:01:00 PreventUserIdleDisplaySleep named: "Display active"',
    ].join('\n');
    expect(parseMacosPmsetAssertions(pmset)).toEqual([
      {
        category: 'PreventUserIdleSystemSleep',
        process: 'caffeinate',
        reason: 'caffeinate command-line tool',
      },
    ]);
  });
});

describe('@iyowei/doze 远端诊断输出解析器', () => {
  test('parseRemoteDoctorOutput 完整解析三端诊断结构', () => {
    const winRes = parseRemoteDoctorOutput(
      'windows',
      `DOZE_JSON:${JSON.stringify({
        ok: true,
        os: 'windows',
        canSleep: true,
        privError: 0,
        hibernateAllowed: true,
        suspendAllowed: true,
        powercfgOk: false,
        powercfgOutput: '',
      })}\n`,
      'en',
    );
    expect(winRes.canSleep).toBe(true);
    expect(winRes.blockersNote).toContain('Administrator');

    const linRes = parseRemoteDoctorOutput(
      'linux',
      'DOZE_CMD=systemctl\nDOZE_ROOT=0\nDOZE_SUDO_SUSPEND=1\nDOZE_SUDO_HIBERNATE=0\nDOZE_LOGIND_HIBERNATE=s "no"\nDOZE_INHIBIT_OK=1\nDOZE_BLOCKERS_BEGIN\nDOZE_BLOCKERS_END\n',
    );
    expect(linRes.canSleep).toBe(true);
    expect(linRes.hibernateAllowed).toBe(false);
    expect(linRes.sleepCommand).toBe('sudo -n systemctl suspend');

    // sudo -n 允许 hibernate 时, 非 root polkit 返回 "no" 不应误判为硬件不支持, 而 "na" 仍判不支持
    const linSudoHib = parseRemoteDoctorOutput(
      'linux',
      'DOZE_CMD=systemctl\nDOZE_ROOT=0\nDOZE_SUDO_SUSPEND=1\nDOZE_SUDO_HIBERNATE=1\nDOZE_LOGIND_HIBERNATE=s "no"\nDOZE_POWER_STATE=freeze mem disk\nDOZE_INHIBIT_OK=1\nDOZE_BLOCKERS_BEGIN\nDOZE_BLOCKERS_END\n',
    );
    expect(linSudoHib.hibernateAllowed).toBe(true);

    const linHibNa = parseRemoteDoctorOutput(
      'linux',
      'DOZE_CMD=systemctl\nDOZE_ROOT=1\nDOZE_LOGIND_HIBERNATE=s "na"\nDOZE_POWER_STATE=freeze mem disk\nDOZE_INHIBIT_OK=1\nDOZE_BLOCKERS_BEGIN\nDOZE_BLOCKERS_END\n',
    );
    expect(linHibNa.hibernateAllowed).toBe(false);

    const linDenied = parseRemoteDoctorOutput(
      'linux',
      'DOZE_CMD=systemctl\nDOZE_ROOT=0\nDOZE_SUDO_SUSPEND=0\nDOZE_LOGIND_SUSPEND=s "challenge"\nDOZE_INHIBIT_OK=1\nDOZE_BLOCKERS_BEGIN\nDOZE_BLOCKERS_END\n',
      'en',
    );
    expect(linDenied.canSleep).toBe(false);
    expect(linDenied.reason).toContain('permission');

    const winAddTypeErr = parseRemoteDoctorOutput(
      'windows',
      `DOZE_JSON:${JSON.stringify({
        ok: true,
        os: 'windows',
        canSleep: false,
        addTypeError: 'ConstrainedLanguageMode blocked Add-Type',
        powercfgOk: false,
        powercfgOutput: '',
      })}\n`,
      'en',
    );
    expect(winAddTypeErr.canSleep).toBe(false);
    expect(winAddTypeErr.reason).toContain('Add-Type');

    const macRes = parseRemoteDoctorOutput(
      'macos',
      'DOZE_PMSET=1\nDOZE_BLOCKERS_BEGIN\nDOZE_BLOCKERS_END\n',
    );
    expect(macRes.canSleep).toBe(true);
    expect(macRes.hibernateAllowed).toBe(false);
  });
});
