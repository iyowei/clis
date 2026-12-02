/**
 * 内联于 `@iyowei/fan` 的 macOS LaunchDaemon 守护脚本模板 (内部模块, 不进公开 API)。
 * 职责:
 * 1. 开机 (`RunAtLoad`)、真实唤醒 (`FullWake` / 开盖) 以及从后台唤醒升格为用户活跃 (`IOPMUserIsActive == True`) 时从 `state.json` 恢复手动风扇转速;
 * 2. 无外接显示器合盖 (`AppleClamshellState && AppleClamshellCausesSleep`)、进入系统睡眠 (`kIOMessageSystemWillSleep`)
 *    以及无用户活跃的后台维护唤醒 (`DarkWake`: `IOPMUserTriggeredFullWake == False` 且 `IOPMUserIsActive != True`) 期间,
 *    自动将手动风扇临时交还系统 `auto` (停转), 不改写 `state.json`; 外接显示器合盖办公与亮屏会话空闲息屏均保留手动转速;
 * 3. 支持默认「保底下限 + 高温自动提速 (`floor`)」与 `--fixed` 恒定转速: 存在保底下限预设时按核心温度平滑上调转速并降温回落至下限,
 *    纯 `auto` / `--fixed` / `100%` 期间零 SMC 轮询, 且自动识别并尊重 `--once` 临时设定;
 * 4. 复用 `SMC_PY_STRUCTS_AND_CORE`, 统一兼容 Apple M5 (`F*md`)、M1–M4/T2 (`F*Md` + `Ftst`) 与经典 Intel (`FS! `)。
 */
import { DAEMON_IPC_CORE_PY } from './daemon-ipc-script.ts';
import {
  DAEMON_POWER_CTYPES_PY,
  DAEMON_THERMAL_CORE_PY,
  DAEMON_THERMAL_CTYPES_PY,
} from './daemon-thermal-script.ts';
import { SMC_PY_STRUCTS_AND_CORE } from './smc-script.ts';

function daemonPreamble(
  escapedStatePath: string,
  escapedSocketPath: string,
): string {
  return `#!/usr/bin/python3
"""LaunchDaemon for @iyowei/fan: restores SMC fan speeds, releases to auto on sleep, and serves local IPC."""

import ctypes
try:
    import grp
except ImportError:
    grp = None
import json
import math
import os
try:
    import pwd
except ImportError:
    pwd = None
import signal
import socket
import stat as stat_mod
import struct
import sys
import threading
import time

STATE_PATH = ${escapedStatePath}
SOCKET_PATH = ${escapedSocketPath}
IOKIT_PATH = "/System/Library/Frameworks/IOKit.framework/IOKit"
CF_PATH = "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation"
LIBC_PATH = "/usr/lib/libc.dylib"

K_IO_MSG_CAN_SYSTEM_SLEEP = 0xE0000270
K_IO_MSG_SYSTEM_WILL_SLEEP = 0xE0000280
K_IO_MSG_SYSTEM_HAS_POWERED_ON = 0xE0000300
K_CF_STRING_ENCODING_UTF8 = 0x08000100
${SMC_PY_STRUCTS_AND_CORE}
${DAEMON_POWER_CTYPES_PY}
${DAEMON_THERMAL_CTYPES_PY}
K_CF_RUN_LOOP_DEFAULT_MODE = ctypes.c_void_p.in_dll(cf, "kCFRunLoopDefaultMode")
`;
}

const DAEMON_SMC_HELPERS = `
def log(msg):
    ts = time.strftime("%Y-%m-%d %H:%M:%S")
    sys.stdout.write(f"[{ts}] {msg}\\n")
    sys.stdout.flush()


def smc_open():
    svc = iokit.IOServiceGetMatchingService(0, iokit.IOServiceMatching(b"AppleSMC"))
    if not svc:
        raise RuntimeError("AppleSMC service not found")
    conn = ctypes.c_uint32(0)
    kr = iokit.IOServiceOpen(svc, libc.mach_task_self(), 0, ctypes.byref(conn))
    iokit.IOObjectRelease(svc)
    if kr != 0:
        raise RuntimeError(f"IOServiceOpen(AppleSMC) failed: {hex(kr)}")
    return conn


def read_pm_bool(pm_svc, key_bytes):
    if not pm_svc:
        return None
    cf_key = cf.CFStringCreateWithCString(None, key_bytes, K_CF_STRING_ENCODING_UTF8)
    if not cf_key:
        return None
    val = iokit.IORegistryEntryCreateCFProperty(pm_svc, cf_key, None, 0)
    cf.CFRelease(cf_key)
    if not val:
        return None
    try:
        if cf.CFGetTypeID(val) == cf.CFBooleanGetTypeID():
            return bool(cf.CFBooleanGetValue(val))
        return None
    finally:
        cf.CFRelease(val)


def is_initial_dark_wake(pm_svc):
    if not pm_svc:
        return False
    full_wake = read_pm_bool(pm_svc, b"IOPMUserTriggeredFullWake")
    if full_wake is not False:
        return False
    # XNU 在非 HID 唤醒 (如 USB-C_plug / RTC) 后升格为 FullWake 时不会把
    # IOPMUserTriggeredFullWake 改回 True, 而是置 IOPMUserIsActive = True
    user_active = read_pm_bool(pm_svc, b"IOPMUserIsActive")
    return user_active is not True


def is_promoted_to_full_wake(pm_svc):
    if not pm_svc:
        return True
    if read_pm_bool(pm_svc, b"IOPMUserIsActive") is True:
        return True
    return read_pm_bool(pm_svc, b"IOPMUserTriggeredFullWake") is True


def should_suspend_fans(pm_svc, system_sleeping, in_dark_wake):
    if system_sleeping:
        return True, "system-sleep"
    clamshell_closed = read_pm_bool(pm_svc, b"AppleClamshellState")
    if clamshell_closed is True:
        causes_sleep = read_pm_bool(pm_svc, b"AppleClamshellCausesSleep")
        if causes_sleep is not False:
            return True, "clamshell-closed"
    if in_dark_wake and not is_promoted_to_full_wake(pm_svc):
        return True, "dark-wake"
    return False, "active"
`;

const DAEMON_LOOP = `
def load_state():
    if not os.path.exists(STATE_PATH) or os.path.islink(STATE_PATH):
        return None
    with open(STATE_PATH, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    if (
        not isinstance(data, dict)
        or type(data.get("version")) is not int
        or data.get("version") != 1
    ):
        return None
    fans = data.get("fans")
    return fans if isinstance(fans, dict) else None


def release_manual_fans_to_auto(reason):
    for attempt in range(4):
        conn = None
        try:
            conn = smc_open()
            count = read_fan_count(conn)
            released = []
            for idx in range(count):
                if read_fan_mode(conn, idx) == "manual":
                    set_fan_mode(conn, idx, False)
                    released.append(f"F{idx}=auto")
            sync_ftst_if_all_auto(conn, count)
            if released:
                log(f"{reason}: released {', '.join(released)}")
            return
        except Exception as exc:
            if attempt == 3:
                log(f"{reason}: failed to release manual fans: {exc}")
            else:
                time.sleep(0.1)
        finally:
            if conn is not None and conn.value:
                iokit.IOServiceClose(conn)


def apply_saved_state(reason, should_abort=None, thermal_state=None):
    cur_mtime = stat_state_mtime_ns()
    try:
        fans_cfg = load_state()
    except Exception as exc:
        log(f"{reason}: failed to read {STATE_PATH}: {exc}")
        return
    if thermal_state is not None:
        thermal_state["mtime_ns"] = cur_mtime
        thermal_state["cfg"] = fans_cfg
        reset_thermal_runtime(thermal_state)
    if not fans_cfg:
        return
    has_floor = any(is_floor_entry(v) for v in fans_cfg.values())

    for attempt in range(10):
        if should_abort is not None and should_abort():
            log(f"{reason}: aborted restore because system entered sleep/clamshell")
            release_manual_fans_to_auto(f"{reason}-abort")
            return
        conn = None
        try:
            conn = smc_open()
            count = read_fan_count(conn)
            ema_temp = None
            if has_floor and thermal_state is not None:
                raw_temp = read_hotspot_temp(conn, thermal_state)
                ema_temp = update_ema_temp(thermal_state, raw_temp)
            applied = []
            any_auto_applied = False
            for idx in range(count):
                entry = fans_cfg.get(str(idx))
                if not isinstance(entry, dict):
                    continue
                if entry.get("mode") == "auto":
                    if read_fan_mode(conn, idx) == "manual":
                        set_fan_mode(conn, idx, False)
                        applied.append(f"F{idx}=auto")
                        any_auto_applied = True
                    continue
                if entry.get("mode") != "manual":
                    continue
                mn = float(read_key(conn, f"F{idx}Mn"))
                mx = float(read_key(conn, f"F{idx}Mx"))
                base_rpm = resolve_entry_base_rpm(entry, mn, mx)
                target = (
                    compute_floor_boost_rpm(base_rpm, mn, mx, ema_temp)
                    if is_floor_entry(entry)
                    else base_rpm
                )
                if thermal_state is not None:
                    thermal_state["last_targets"][idx] = target
                cur_mode = read_fan_mode(conn, idx)
                cur_tg = read_key_opt(conn, f"F{idx}Tg")
                if (
                    cur_mode != "manual"
                    or cur_tg is None
                    or abs(float(cur_tg) - target) >= 1.0
                ):
                    set_fan_mode(conn, idx, True)
                    write_key(conn, f"F{idx}Tg", float(target))
                    applied.append(f"F{idx}={int(target)}RPM")
            if any_auto_applied:
                sync_ftst_if_all_auto(conn, count)
            if applied:
                log(f"{reason}: applied {', '.join(applied)}")
            return
        except Exception as exc:
            if attempt == 9:
                log(f"{reason}: SMC apply failed after retries: {exc}")
            else:
                time.sleep(0.5)
        finally:
            if conn is not None and conn.value:
                iokit.IOServiceClose(conn)


def create_power_reconciler(
    pm_svc,
    apply_fn=apply_saved_state,
    release_fn=release_manual_fans_to_auto,
    smc_lock=None,
):
    import threading

    thermal_state = create_thermal_state()
    lock = smc_lock if smc_lock is not None else threading.Lock()
    runtime = {
        "system_sleeping": False,
        "dark_wake": is_initial_dark_wake(pm_svc),
        "suspended": False,
        "root_port": 0,
    }
    should_abort_restore = lambda: (
        should_suspend_fans(
            pm_svc, runtime["system_sleeping"], runtime["dark_wake"]
        )[0]
    )

    def run_locked(fn, *args, timeout=None):
        if timeout is None:
            with lock:
                return fn(*args)
        acquired = lock.acquire(timeout=timeout)
        try:
            return fn(*args)
        finally:
            if acquired:
                lock.release()

    def boot():
        init_suspend, init_reason = should_suspend_fans(
            pm_svc, False, runtime["dark_wake"]
        )
        runtime["suspended"] = init_suspend
        if init_suspend:
            reset_thermal_runtime(thermal_state)
            run_locked(release_fn, f"boot-{init_reason}")
        else:
            run_locked(apply_fn, "boot", should_abort_restore, thermal_state)

    def reconcile(trigger, force_check_on_wake=False):
        if runtime["dark_wake"] and is_promoted_to_full_wake(pm_svc):
            runtime["dark_wake"] = False
        want_suspend, reason = should_suspend_fans(
            pm_svc, runtime["system_sleeping"], runtime["dark_wake"]
        )
        if want_suspend and not runtime["suspended"]:
            runtime["suspended"] = True
            reset_thermal_runtime(thermal_state)
            run_locked(release_fn, f"{trigger}:{reason}", timeout=3.0)
        elif not want_suspend and runtime["suspended"]:
            runtime["suspended"] = False
            run_locked(apply_fn, trigger, should_abort_restore, thermal_state)
        elif want_suspend and force_check_on_wake:
            reset_thermal_runtime(thermal_state)
            run_locked(release_fn, f"{trigger}:{reason}", timeout=3.0)

    def handle_will_sleep():
        runtime["system_sleeping"] = True
        runtime["dark_wake"] = False
        reconcile("sleep")

    def handle_powered_on(settle_sec=0.5):
        runtime["system_sleeping"] = False
        if settle_sec > 0:
            time.sleep(settle_sec)
        runtime["dark_wake"] = is_initial_dark_wake(pm_svc)
        reconcile("wake", force_check_on_wake=True)

    def handle_interest():
        if not runtime["system_sleeping"]:
            reconcile("pm-state")

    def handle_thermal_tick():
        if not runtime["system_sleeping"] and not runtime["suspended"]:
            if lock.acquire(blocking=False):
                try:
                    run_thermal_floor_tick(thermal_state, load_state)
                finally:
                    lock.release()

    def handle_shutdown(reason="shutdown"):
        runtime["suspended"] = True
        reset_thermal_runtime(thermal_state)
        run_locked(release_fn, reason, timeout=3.0)

    return {
        "runtime": runtime,
        "thermal": thermal_state,
        "lock": lock,
        "boot": boot,
        "reconcile": reconcile,
        "handle_will_sleep": handle_will_sleep,
        "handle_powered_on": handle_powered_on,
        "handle_interest": handle_interest,
        "handle_thermal_tick": handle_thermal_tick,
        "handle_shutdown": handle_shutdown,
    }
`;

const DAEMON_ENTRYPOINT = `
def main():
    log(f"fan-daemon started (state={STATE_PATH}, socket={SOCKET_PATH})")
    pm_svc = iokit.IOServiceGetMatchingService(
        0, iokit.IOServiceMatching(b"IOPMrootDomain")
    )
    if not pm_svc:
        log("warning: IOPMrootDomain service not found; clamshell/DarkWake monitoring disabled")
    ctrl = create_power_reconciler(pm_svc)
    runtime = ctrl["runtime"]
    ctrl["boot"]()
    shutdown_event, ipc_stop_event = threading.Event(), threading.Event()
    shutdown_sig, run_loop_ref, ipc_thread = [0], [None], None

    def on_shutdown(signum, _frame):
        shutdown_sig[0] = signum
        shutdown_event.set()
        ipc_stop_event.set()
        if run_loop_ref[0]:
            try: cf.CFRunLoopStop(run_loop_ref[0])
            except Exception: pass

    signal.signal(signal.SIGTERM, on_shutdown)
    signal.signal(signal.SIGINT, on_shutdown)
    try:
        _, ipc_thread = start_ipc_server(SOCKET_PATH, ctrl["thermal"], ctrl["lock"], stop_event=ipc_stop_event)
        log(f"ipc server listening on {SOCKET_PATH}")
    except Exception as exc:
        log(f"warning: failed to start IPC server on {SOCKET_PATH}: {exc}")

    @POWER_CB
    def on_power(_refcon, _service, msg_type, msg_arg):
        try:
            if msg_type == K_IO_MSG_CAN_SYSTEM_SLEEP:
                iokit.IOAllowPowerChange(runtime["root_port"], msg_arg)
            elif msg_type == K_IO_MSG_SYSTEM_WILL_SLEEP:
                try:
                    ctrl["handle_will_sleep"]()
                finally:
                    iokit.IOAllowPowerChange(runtime["root_port"], msg_arg)
            elif msg_type == K_IO_MSG_SYSTEM_HAS_POWERED_ON:
                ctrl["handle_powered_on"](0.5)
        except Exception as exc:
            log(f"on_power error: {exc}")

    @INTEREST_CB
    def on_interest(_refcon, _service, _msg_type, _msg_arg):
        try:
            ctrl["handle_interest"]()
        except Exception as exc:
            log(f"on_interest error: {exc}")

    @TIMER_CB
    def on_thermal_timer(_timer, _info):
        try:
            ctrl["handle_thermal_tick"]()
        except Exception as exc:
            log(f"on_thermal_timer error: {exc}")

    notify_port = ctypes.c_void_p()
    notifier = ctypes.c_uint32()
    root_port = iokit.IORegisterForSystemPower(
        None, ctypes.byref(notify_port), on_power, ctypes.byref(notifier)
    )
    if not root_port or not notify_port.value:
        log("IORegisterForSystemPower failed; exiting")
        sys.exit(1)
    runtime["root_port"] = root_port

    run_loop = cf.CFRunLoopGetCurrent()
    run_loop_ref[0] = run_loop
    cf.CFRunLoopAddSource(
        run_loop,
        iokit.IONotificationPortGetRunLoopSource(notify_port),
        K_CF_RUN_LOOP_DEFAULT_MODE,
    )

    thermal_timer = cf.CFRunLoopTimerCreate(
        None,
        cf.CFAbsoluteTimeGetCurrent() + THERMAL_POLL_SEC,
        THERMAL_POLL_SEC,
        0,
        0,
        on_thermal_timer,
        None,
    )
    if thermal_timer:
        cf.CFRunLoopAddTimer(run_loop, thermal_timer, K_CF_RUN_LOOP_DEFAULT_MODE)

    interest_port = None
    interest_notifier = ctypes.c_uint32()
    if pm_svc:
        interest_port = iokit.IONotificationPortCreate(0)
        if interest_port:
            kr = iokit.IOServiceAddInterestNotification(
                interest_port,
                pm_svc,
                b"IOGeneralInterest",
                on_interest,
                None,
                ctypes.byref(interest_notifier),
            )
            if kr == 0:
                cf.CFRunLoopAddSource(
                    run_loop,
                    iokit.IONotificationPortGetRunLoopSource(interest_port),
                    K_CF_RUN_LOOP_DEFAULT_MODE,
                )
            else:
                log(f"IOServiceAddInterestNotification failed: {hex(kr)}")

    try:
        while not shutdown_event.is_set():
            cf.CFRunLoopRunInMode(K_CF_RUN_LOOP_DEFAULT_MODE, 0.5, False)
    finally:
        ipc_stop_event.set()
        if ipc_thread is not None:
            try: ipc_thread.join(timeout=1.5)
            except Exception: pass
        try:
            ctrl["handle_shutdown"](f"signal-{shutdown_sig[0]}" if shutdown_sig[0] else "shutdown")
        except Exception as exc:
            log(f"shutdown release error: {exc}")
        try:
            st = os.lstat(SOCKET_PATH)
            if not stat_mod.S_ISLNK(st.st_mode) and stat_mod.S_ISSOCK(st.st_mode):
                os.unlink(SOCKET_PATH)
        except OSError:
            pass
        log("fan-daemon exited cleanly")


if __name__ == "__main__":
    main()
`;

/** 纯 Python 电源状态机、温度保底闭环与 SMC 恢复逻辑片段 (供跨平台单测直接加载验证) */
export const DAEMON_CORE_PY = [
  DAEMON_SMC_HELPERS,
  DAEMON_THERMAL_CORE_PY,
  DAEMON_LOOP,
].join('\n');

export function buildDaemonPythonScript(
  statePath: string,
  socketPath = '/Library/Application Support/iyowei-fan/fan.sock',
): string {
  return [
    daemonPreamble(JSON.stringify(statePath), JSON.stringify(socketPath)),
    DAEMON_CORE_PY,
    DAEMON_IPC_CORE_PY,
    DAEMON_ENTRYPOINT,
  ].join('\n');
}
