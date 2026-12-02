/**
 * 内联于 `@iyowei/fan` 的本地 Unix Domain Socket IPC 服务端与客户端 Python 片段 (内部模块, 不进公开 API)。
 *
 * 安全设计红线 (fail-closed):
 * 1. 双向身份认证:
 *    - 服务端: root 模式下以 `umask(0o177)` 建套接字再 `chown root:admin` + `chmod 0o660`,
 *      并在 `accept()` 后经 `getpeereid` (macOS) / `SO_PEERCRED` (Linux) 二次校验对端为 `uid=0` 或 `admin` 组成员;
 *      非 root 测试沙箱下以 `0o600` 绑定且仅放行同 `euid` 调用方。
 *    - 客户端: 连接前校验父目录与套接字均非符号链接、确为 `S_ISSOCK`、非全局可写, 生产模式强制校验 `uid=0`,
 *      并在 `connect()` 后用 `getpeereid` 复核对端确为 `uid=0`, 未通过时绝不发送载荷且绝不静默降级。
 * 2. 严格白名单协议 (`v=1`):
 *    - 仅开放 `ping` 与 `mutate` 两个动作; 协议中严禁携带文件路径、任意 SMC 键名或可执行代码;
 *    - 服务端按真实硬件 `FNum` / `F{i}Mn` / `F{i}Mx` 复核风扇编号与转速边界, `persist=true` 时在动硬件前预检 `state.json`,
 *      持 `smc_lock` 串行化写入、原子落盘并即时同步 `thermal_state` (`--once` 立即登记 `detached`)。
 * 3. 反 DoS: 单条请求上限 `16 KiB`, 连接读写限时 `2s`, 异常/恶意连接隔离闭环不影响守护主循环。
 */

export const DAEMON_IPC_CORE_PY = `
IPC_PROTOCOL_VERSION = 1
MAX_IPC_REQUEST_BYTES = 16384
IPC_CONN_TIMEOUT_SEC = 2.0
IPC_LOCK_TIMEOUT_SEC = 10.0
MAX_IPC_REQUEST_FANS = 16

IPC_ALLOWED_TOP_KEYS = frozenset({"v", "op", "requests", "persist", "updates", "reattach"})
IPC_ALLOWED_AUTO_REQ_KEYS = frozenset({"kind", "fanIndex"})
IPC_ALLOWED_MANUAL_REQ_KEYS = frozenset({"kind", "fanIndex", "targetRpm"})
IPC_ALLOWED_AUTO_UPD_KEYS = frozenset({"mode"})
IPC_ALLOWED_MANUAL_UPD_KEYS = frozenset({"mode", "kind", "value", "strategy"})


def ipc_err(code, reason, message, **extra):
    payload = {"ok": False, "code": code, "reason": reason, "message": message}
    for k, v in extra.items():
        if v is not None:
            payload[k] = v
    return payload


def ipc_read_fan_snapshot(conn, idx):
    mn, mx, ac = float(read_key(conn, f"F{idx}Mn")), float(read_key(conn, f"F{idx}Mx")), float(read_key(conn, f"F{idx}Ac"))
    tg_opt = read_key_opt(conn, f"F{idx}Tg")
    tg = float(tg_opt) if tg_opt is not None else ac
    span = mx - mn
    pct = 0.0 if span <= 0 else round(max(0.0, min(100.0, (ac - mn) / span * 100.0)), 1)
    return {"index": idx, "actualRpm": round(ac, 1), "targetRpm": round(tg, 1), "minRpm": round(mn, 1), "maxRpm": round(mx, 1), "mode": read_fan_mode(conn, idx), "percent": pct}


def ipc_read_all_fans(conn):
    count = read_fan_count(conn)
    return [ipc_read_fan_snapshot(conn, i) for i in range(count)]


def ipc_wait_state(conn, idx, mode, target=None, timeout=1.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        snap = ipc_read_fan_snapshot(conn, idx)
        if snap["mode"] == mode and (target is None or abs(snap["targetRpm"] - target) < 5.0):
            return
        time.sleep(0.05)


def ipc_get_peer_uid_gid(conn_sock):
    if sys.platform == "darwin":
        try:
            euid, egid = ctypes.c_uint32(0xFFFFFFFF), ctypes.c_uint32(0xFFFFFFFF)
            fn = getattr(libc, "getpeereid", None)
            if fn is None:
                return None
            fn.argtypes = [ctypes.c_int, ctypes.POINTER(ctypes.c_uint32), ctypes.POINTER(ctypes.c_uint32)]
            fn.restype = ctypes.c_int
            if fn(conn_sock.fileno(), ctypes.byref(euid), ctypes.byref(egid)) != 0:
                return None
            return int(euid.value), int(egid.value)
        except Exception:
            return None
    if sys.platform.startswith("linux"):
        try:
            raw = conn_sock.getsockopt(socket.SOL_SOCKET, getattr(socket, "SO_PEERCRED", 17), struct.calcsize("3i"))
            _pid, uid, gid = struct.unpack("3i", raw)
            return int(uid), int(gid)
        except Exception:
            return None
    return None


def ipc_is_authorized_peer(conn_sock):
    creds = ipc_get_peer_uid_gid(conn_sock)
    if creds is None:
        return False
    peer_uid, peer_gid = creds
    self_euid = os.geteuid() if hasattr(os, "geteuid") else -1
    if self_euid != 0:
        return peer_uid == self_euid
    if peer_uid == 0:
        return True
    if grp is None or pwd is None:
        return False
    try:
        admin_grp = grp.getgrnam("admin")
        if peer_gid == admin_grp.gr_gid:
            return True
        pw = pwd.getpwuid(peer_uid)
        if pw.pw_name in admin_grp.gr_mem:
            return True
        return hasattr(os, "getgrouplist") and admin_grp.gr_gid in os.getgrouplist(pw.pw_name, pw.pw_gid)
    except Exception:
        return False


def ipc_validate_persisted_entry(entry):
    if not isinstance(entry, dict):
        return False
    mode = entry.get("mode")
    if mode == "auto":
        return set(entry.keys()) == IPC_ALLOWED_AUTO_UPD_KEYS
    if mode != "manual":
        return False
    if not set(entry.keys()).issubset(IPC_ALLOWED_MANUAL_UPD_KEYS):
        return False
    kind = entry.get("kind")
    val = entry.get("value")
    strat = entry.get("strategy")
    if strat is not None and strat not in ("floor", "fixed"):
        return False
    if type(val) not in (int, float) or not math.isfinite(val):
        return False
    if kind == "percent":
        return 0.0 <= float(val) <= 100.0
    if kind == "rpm":
        return float(val) > 0.0
    return False


def ipc_read_and_validate_state():
    parent = os.path.dirname(STATE_PATH)
    if os.path.islink(parent):
        return None, ipc_err("STATE_CORRUPT", "state_corrupt", f"持久化目录不得为符号链接: {parent}", path=parent)
    if os.path.islink(STATE_PATH):
        return None, ipc_err("STATE_CORRUPT", "state_corrupt", f"持久化状态文件不得为符号链接: {STATE_PATH}", path=STATE_PATH)
    if not os.path.exists(STATE_PATH):
        return {}, None
    try:
        with open(STATE_PATH, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    except Exception:
        return None, ipc_err("STATE_CORRUPT", "state_corrupt", f"持久化状态文件损坏 (非合法 JSON): {STATE_PATH}", path=STATE_PATH)
    if not isinstance(data, dict) or type(data.get("version")) is not int or data.get("version") != 1:
        return None, ipc_err("STATE_CORRUPT", "state_corrupt", f"持久化状态版本或字段不合法: {STATE_PATH}", path=STATE_PATH)
    fans = data.get("fans")
    if not isinstance(fans, dict):
        return None, ipc_err("STATE_CORRUPT", "state_corrupt", f"持久化状态版本或字段不合法: {STATE_PATH}", path=STATE_PATH)
    clean = {}
    for k, v in fans.items():
        if not isinstance(k, str) or not (k == "0" or (k.isascii() and k.isdigit() and not k.startswith("0"))) or not ipc_validate_persisted_entry(v):
            return None, ipc_err("STATE_CORRUPT", "state_corrupt", f"持久化状态中风扇 {k} 条目不合法: {STATE_PATH}", path=STATE_PATH)
        clean[k] = v
    return clean, None


def ipc_atomic_write_state(state_obj):
    parent = os.path.dirname(STATE_PATH)
    if os.path.islink(parent) or os.path.islink(STATE_PATH):
        raise RuntimeError(f"Refusing symlink path: {STATE_PATH}")
    os.makedirs(parent, mode=0o755, exist_ok=True)
    is_root = hasattr(os, "geteuid") and os.geteuid() == 0
    if is_root:
        os.chown(parent, 0, 0)
    os.chmod(parent, 0o755)
    tmp = f"{STATE_PATH}.tmp.{os.getpid()}.{threading.get_ident()}"
    serialized = json.dumps(state_obj, indent=2) + "\\n"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o644)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(serialized)
        if is_root:
            os.chown(tmp, 0, 0)
        os.chmod(tmp, 0o644)
        os.replace(tmp, STATE_PATH)
    except Exception:
        try:
            os.unlink(tmp)
        except Exception:
            pass
        raise


def ipc_validate_mutate_payload(req):
    persist = req.get("persist")
    if type(persist) is not bool:
        return None, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC mutate requires boolean persist")
    reattach = req.get("reattach", False)
    if type(reattach) is not bool or (reattach and persist):
        return None, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC mutate reattach flag is invalid")
    requests_raw = req.get("requests")
    if not isinstance(requests_raw, list) or not (1 <= len(requests_raw) <= MAX_IPC_REQUEST_FANS):
        return None, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC mutate requires 1..16 requests")
    seen_idx = set()
    parsed_reqs = []
    for item in requests_raw:
        if not isinstance(item, dict):
            return None, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC request entry must be object")
        kind = item.get("kind")
        fidx = item.get("fanIndex")
        if type(fidx) is not int or fidx < 0:
            return None, ipc_err("INVALID_FAN_INDEX", "invalid_fan_index", f"无效的风扇编号 {fidx}", fanIndex=fidx if type(fidx) is int else None)
        if fidx in seen_idx:
            return None, ipc_err("DAEMON_FAILED", "daemon_failed", f"Duplicate fanIndex {fidx}")
        seen_idx.add(fidx)
        if kind == "auto":
            if set(item.keys()) != IPC_ALLOWED_AUTO_REQ_KEYS:
                return None, ipc_err("DAEMON_FAILED", "daemon_failed", "Unexpected keys in auto request")
            parsed_reqs.append({"kind": "auto", "fanIndex": fidx})
        elif kind == "manual":
            if set(item.keys()) != IPC_ALLOWED_MANUAL_REQ_KEYS:
                return None, ipc_err("DAEMON_FAILED", "daemon_failed", "Unexpected keys in manual request")
            rpm = item.get("targetRpm")
            if type(rpm) not in (int, float) or not math.isfinite(rpm) or float(rpm) <= 0.0:
                return None, ipc_err("INVALID_SPEED", "invalid_rpm", f"RPM 必须为正数 (收到 {rpm})", received=str(rpm))
            parsed_reqs.append({"kind": "manual", "fanIndex": fidx, "targetRpm": float(rpm)})
        else:
            return None, ipc_err("DAEMON_FAILED", "daemon_failed", f"Unsupported request kind: {kind}")

    updates_raw = req.get("updates")
    parsed_updates = None
    if persist:
        if not isinstance(updates_raw, dict) or len(updates_raw) == 0:
            return None, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC persist=true requires non-empty updates")
        req_by_key = {str(r["fanIndex"]): r for r in parsed_reqs}
        if not set(updates_raw.keys()).issubset(set(req_by_key.keys())):
            return None, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC updates keys must match requests")
        parsed_updates = {}
        for k, entry in updates_raw.items():
            if not ipc_validate_persisted_entry(entry):
                return None, ipc_err("DAEMON_FAILED", "daemon_failed", f"Invalid persisted update entry for fan {k}")
            if entry["mode"] != req_by_key[k]["kind"]:
                return None, ipc_err("DAEMON_FAILED", "daemon_failed", f"Mode mismatch between request and update for fan {k}")
            clean_entry = {"mode": entry["mode"]}
            if entry["mode"] == "manual":
                clean_entry["kind"] = entry["kind"]
                clean_entry["value"] = float(entry["value"]) if entry["kind"] == "percent" else round(float(entry["value"]), 2)
                if "strategy" in entry and entry["strategy"] is not None:
                    clean_entry["strategy"] = entry["strategy"]
            parsed_updates[k] = clean_entry
    elif updates_raw is not None:
        return None, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC persist=false must not include updates")

    return (parsed_reqs, persist, parsed_updates, reattach), None


def ipc_apply_writes_on_conn(conn, items):
    count = read_fan_count(conn)
    saw_auto = False
    for item in items:
        idx = item["fanIndex"]
        if item["kind"] == "auto":
            set_fan_mode(conn, idx, False)
            saw_auto = True
            ipc_wait_state(conn, idx, "auto")
        else:
            tg = item["targetRpm"]
            set_fan_mode(conn, idx, True)
            write_key(conn, f"F{idx}Tg", float(tg))
            ipc_wait_state(conn, idx, "manual", tg)
    if saw_auto:
        sync_ftst_if_all_auto(conn, count)


def ipc_speed_out_of_range(rpm, mn, mx):
    r_int, mn_int, mx_int = int(round(rpm)), int(round(mn)), int(round(mx))
    return ipc_err(
        "INVALID_SPEED",
        "speed_out_of_range",
        f"目标转速 {r_int} RPM 超出允许范围 {mn_int}-{mx_int}",
        received=str(r_int),
        minRpm=mn_int,
        maxRpm=mx_int,
    )


def ipc_handle_mutate(req, thermal_state, smc_lock):
    validated, v_err = ipc_validate_mutate_payload(req)
    if v_err is not None:
        return v_err
    parsed_reqs, persist, parsed_updates, reattach = validated

    if not smc_lock.acquire(timeout=IPC_LOCK_TIMEOUT_SEC):
        return ipc_err("SMC_UNAVAILABLE", "smc_timeout", "守护 SMC 锁争用超时")
    conn = None
    try:
        existing_fans = None
        if persist:
            existing_fans, st_err = ipc_read_and_validate_state()
            if st_err is not None:
                return st_err

        conn = smc_open()
        count = read_fan_count(conn)
        if count <= 0:
            return ipc_err("SMC_UNAVAILABLE", "no_fans", "未检测到受控风扇")

        bounded_reqs, prev_reqs = [], []
        for item in parsed_reqs:
            idx = item["fanIndex"]
            if idx < 0 or idx >= count:
                return ipc_err("INVALID_FAN_INDEX", "invalid_fan_index", f"无效的风扇编号 {idx} (可用范围: 0..{count - 1})", fanIndex=idx, maxIndex=count - 1)
            prev_snap = ipc_read_fan_snapshot(conn, idx)
            prev_reqs.append({"kind": "auto", "fanIndex": idx} if prev_snap["mode"] == "auto" else {"kind": "manual", "fanIndex": idx, "targetRpm": prev_snap["targetRpm"]})

            if item["kind"] == "auto":
                bounded_reqs.append(item)
                continue
            mn, mx, rpm = float(read_key(conn, f"F{idx}Mn")), float(read_key(conn, f"F{idx}Mx")), item["targetRpm"]
            if rpm < mn - 1.0 or rpm > mx + 1.0:
                return ipc_speed_out_of_range(rpm, mn, mx)
            if persist and parsed_updates is not None:
                upd = parsed_updates.get(str(idx))
                if upd is not None and upd.get("mode") == "manual" and upd.get("kind") == "rpm":
                    uval = float(upd["value"])
                    if uval < mn - 1.0 or uval > mx + 1.0:
                        return ipc_speed_out_of_range(uval, mn, mx)
                    upd["value"] = round(max(mn, min(mx, uval)), 2)
            bounded_reqs.append({"kind": "manual", "fanIndex": idx, "targetRpm": max(mn, min(mx, rpm))})

        ipc_apply_writes_on_conn(conn, bounded_reqs)
        fans_after = ipc_read_all_fans(conn)
        temp_val = read_hotspot_temp(conn, thermal_state) if thermal_state is not None else read_smc_hotspot_temp(conn)
        hotspot = round(float(temp_val), 1) if temp_val is not None and 0.0 < float(temp_val) <= 125.0 else None

        persisted_obj = None
        if persist and existing_fans is not None and parsed_updates is not None:
            merged = dict(existing_fans)
            merged.update(parsed_updates)
            persisted_obj = {"version": 1, "updatedAt": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "fans": merged}
            try:
                ipc_atomic_write_state(persisted_obj)
            except Exception as write_exc:
                try:
                    ipc_apply_writes_on_conn(conn, prev_reqs)
                    rb_note = " (已回滚硬件风扇状态)"
                except Exception as rb_exc:
                    rb_note = f" (硬件转速已改变但回滚失败: {rb_exc})"
                return ipc_err("DAEMON_FAILED", "daemon_failed", f"写入持久化状态失败: {write_exc}{rb_note}")
            if thermal_state is not None:
                thermal_state["mtime_ns"] = stat_state_mtime_ns()
                thermal_state["cfg"] = merged
                for item in bounded_reqs:
                    fidx = item["fanIndex"]
                    thermal_state["detached"].discard(fidx)
                    if item["kind"] == "manual":
                        thermal_state["last_targets"][fidx] = item["targetRpm"]
                    else:
                        thermal_state["last_targets"].pop(fidx, None)
        elif thermal_state is not None:
            for item in bounded_reqs:
                fidx = item["fanIndex"]
                if reattach:
                    thermal_state["detached"].discard(fidx)
                    if item["kind"] == "manual":
                        thermal_state["last_targets"][fidx] = item["targetRpm"]
                    else:
                        thermal_state["last_targets"].pop(fidx, None)
                else:
                    thermal_state["detached"].add(fidx)

        resp = {"ok": True, "fans": fans_after, "didPersist": persist}
        if hotspot is not None:
            resp["hotspotTempC"] = hotspot
        if persist:
            resp["persisted"] = persisted_obj
        return resp
    except Exception as exc:
        return ipc_err("SMC_COMMAND_FAILED", "smc_command_failed", f"AppleSMC 写入失败: {exc}", detail=str(exc))
    finally:
        if conn is not None and getattr(conn, "value", 0):
            iokit.IOServiceClose(conn)
        smc_lock.release()


def ipc_dispatch_request(req, thermal_state, smc_lock):
    if not isinstance(req, dict):
        return ipc_err("DAEMON_FAILED", "daemon_failed", "IPC payload must be JSON object")
    if not set(req.keys()).issubset(IPC_ALLOWED_TOP_KEYS):
        return ipc_err("DAEMON_FAILED", "daemon_failed", "IPC payload contains disallowed keys")
    if type(req.get("v")) is not int or req.get("v") != IPC_PROTOCOL_VERSION:
        return ipc_err("DAEMON_FAILED", "daemon_failed", "Unsupported IPC protocol version")
    op = req.get("op")
    if op == "ping":
        if set(req.keys()) != {"v", "op"}:
            return ipc_err("DAEMON_FAILED", "daemon_failed", "Unexpected keys in ping request")
        return {"ok": True, "v": IPC_PROTOCOL_VERSION, "pid": os.getpid()}
    if op == "mutate":
        return ipc_handle_mutate(req, thermal_state, smc_lock)
    return ipc_err("DAEMON_FAILED", "daemon_failed", f"Unsupported IPC op: {op}")


def ipc_send_json(conn_sock, obj):
    conn_sock.sendall((json.dumps(obj) + "\\n").encode("utf-8"))


def ipc_handle_connection(conn_sock, thermal_state, smc_lock, auth_fn=ipc_is_authorized_peer):
    try:
        deadline = time.monotonic() + IPC_CONN_TIMEOUT_SEC
        conn_sock.settimeout(IPC_CONN_TIMEOUT_SEC)
        if not auth_fn(conn_sock):
            ipc_send_json(conn_sock, ipc_err("PERMISSION_DENIED", "ipc_unauthorized", "未授权的本地 IPC 调用方"))
            return
        chunks, total = [], 0
        while True:
            rem = deadline - time.monotonic()
            if rem <= 0:
                ipc_send_json(conn_sock, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC request timed out"))
                return
            conn_sock.settimeout(rem)
            chunk = conn_sock.recv(4096)
            if not chunk:
                break
            total += len(chunk)
            if total > MAX_IPC_REQUEST_BYTES:
                ipc_send_json(conn_sock, ipc_err("DAEMON_FAILED", "daemon_failed", "IPC request exceeds maximum size"))
                return
            chunks.append(chunk)
            if b"\\n" in chunk:
                break
        raw = b"".join(chunks).split(b"\\n", 1)[0].strip()
        if not raw:
            resp = ipc_err("DAEMON_FAILED", "daemon_failed", "Empty IPC request")
        else:
            try:
                parsed = json.loads(raw.decode("utf-8"))
            except Exception:
                resp = ipc_err("DAEMON_FAILED", "daemon_failed", "Invalid JSON IPC request")
            else:
                resp = ipc_dispatch_request(parsed, thermal_state, smc_lock)
        ipc_send_json(conn_sock, resp)
    except Exception as exc:
        try:
            ipc_send_json(conn_sock, ipc_err("DAEMON_FAILED", "daemon_failed", f"IPC handler error: {exc}"))
        except Exception:
            pass
    finally:
        for fn in (lambda: conn_sock.shutdown(socket.SHUT_WR), conn_sock.close):
            try: fn()
            except Exception: pass


def bind_ipc_socket(socket_path):
    parent = os.path.dirname(socket_path)
    if os.path.islink(parent) or os.path.islink(socket_path):
        raise RuntimeError(f"Refusing symlink IPC socket path: {socket_path}")
    os.makedirs(parent, mode=0o755, exist_ok=True)
    is_root = hasattr(os, "geteuid") and os.geteuid() == 0
    if is_root:
        os.chown(parent, 0, 0)
    os.chmod(parent, 0o755)
    try:
        st = os.lstat(socket_path)
        if not stat_mod.S_ISSOCK(st.st_mode):
            raise RuntimeError(f"Refusing non-socket path: {socket_path}")
        os.unlink(socket_path)
    except FileNotFoundError:
        pass
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    old_umask = os.umask(0o177)
    try:
        srv.bind(socket_path)
    finally:
        os.umask(old_umask)
    if is_root:
        try:
            admin_gid = grp.getgrnam("admin").gr_gid if grp is not None else -1
            if admin_gid < 0:
                raise KeyError("admin")
            os.chown(socket_path, 0, admin_gid)
            os.chmod(socket_path, 0o660)
        except Exception:
            os.chown(socket_path, 0, 0)
            os.chmod(socket_path, 0o600)
    else:
        os.chmod(socket_path, 0o600)
    srv.listen(8)
    return srv


def start_ipc_server(socket_path, thermal_state, smc_lock, stop_event=None, auth_fn=ipc_is_authorized_peer):
    srv = bind_ipc_socket(socket_path)
    srv.settimeout(0.5)

    def serve():
        try:
            while stop_event is None or not stop_event.is_set():
                try:
                    conn_sock, _ = srv.accept()
                except socket.timeout:
                    continue
                except OSError:
                    break
                ipc_handle_connection(conn_sock, thermal_state, smc_lock, auth_fn=auth_fn)
        finally:
            try:
                srv.close()
            except Exception:
                pass
            try:
                if stat_mod.S_ISSOCK(os.lstat(socket_path).st_mode):
                    os.unlink(socket_path)
            except Exception:
                pass

    thread = threading.Thread(target=serve, name="fan-ipc-server", daemon=True)
    thread.start()
    return srv, thread
`;
