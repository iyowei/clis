/**
 * 内联于 `@iyowei/fan` 的本地 Unix Domain Socket 同步 IPC 客户端脚本 (内部模块, 不进公开 API)。
 * 免 `sudo`, 在连接前强制校验父目录与套接字非符号链接、确为 `S_ISSOCK`、非全局可写与属主 (`uid=0`),
 * 并在 `connect()` 后经 `getpeereid` (macOS) / `SO_PEERCRED` (Linux) 双向验证对端确为 `root`。
 */
export const IPC_CLIENT_PY = `
import ctypes, errno, json, os, socket, stat, struct, sys

sock_path = sys.argv[1]
payload_text = sys.argv[2]
timeout_sec = max(0.05, float(sys.argv[3]) / 1000.0)
require_root = sys.argv[4] == "1"


def fail(code, reason, message, path=None, detail=None):
    out = {"ok": False, "code": code, "reason": reason, "message": message}
    if path is not None:
        out["path"] = path
    if detail is not None:
        out["detail"] = detail
    sys.stdout.write(json.dumps(out))
    sys.exit(0)


def check_peer_is_root(sock):
    if sys.platform == "darwin":
        try:
            libc = ctypes.CDLL("/usr/lib/libc.dylib")
            fn = getattr(libc, "getpeereid", None)
            if fn is None:
                return False
            euid = ctypes.c_uint32(0xFFFFFFFF)
            egid = ctypes.c_uint32(0xFFFFFFFF)
            fn.argtypes = [ctypes.c_int, ctypes.POINTER(ctypes.c_uint32), ctypes.POINTER(ctypes.c_uint32)]
            fn.restype = ctypes.c_int
            return fn(sock.fileno(), ctypes.byref(euid), ctypes.byref(egid)) == 0 and euid.value == 0
        except Exception:
            return False
    if sys.platform.startswith("linux"):
        try:
            so_peercred = getattr(socket, "SO_PEERCRED", 17)
            raw = sock.getsockopt(socket.SOL_SOCKET, so_peercred, struct.calcsize("3i"))
            _pid, uid, _gid = struct.unpack("3i", raw)
            return uid == 0
        except Exception:
            return False
    return False


parent = os.path.dirname(sock_path)
try:
    pst = os.lstat(parent)
except FileNotFoundError:
    fail("DAEMON_FAILED", "ipc_unavailable", f"IPC 目录不存在: {parent}", path=parent)
except OSError as exc:
    fail("DAEMON_FAILED", "ipc_unavailable", f"无法访问 IPC 目录: {exc}", path=parent, detail=str(exc))

if stat.S_ISLNK(pst.st_mode) or not stat.S_ISDIR(pst.st_mode):
    fail("PERMISSION_DENIED", "ipc_untrusted", f"拒绝不可信的 IPC 父目录 (符号链接或非目录): {parent}", path=parent, detail="symlink or non-dir parent")
if require_root and (pst.st_uid != 0 or (pst.st_mode & 0o002) != 0):
    fail("PERMISSION_DENIED", "ipc_untrusted", f"拒绝非 root 或全局可写的 IPC 父目录: {parent}", path=parent, detail="untrusted parent ownership/mode")

try:
    st = os.lstat(sock_path)
except FileNotFoundError:
    fail("DAEMON_FAILED", "ipc_unavailable", f"IPC 套接字不存在: {sock_path}", path=sock_path)
except OSError as exc:
    fail("DAEMON_FAILED", "ipc_unavailable", f"无法访问 IPC 套接字: {exc}", path=sock_path, detail=str(exc))

if stat.S_ISLNK(st.st_mode) or not stat.S_ISSOCK(st.st_mode):
    fail("PERMISSION_DENIED", "ipc_untrusted", f"拒绝不可信的 IPC 路径 (符号链接或非套接字): {sock_path}", path=sock_path, detail="symlink or non-socket")
if require_root and (st.st_uid != 0 or (st.st_mode & 0o002) != 0):
    fail("PERMISSION_DENIED", "ipc_untrusted", f"拒绝非 root 或全局可写的 IPC 套接字: {sock_path}", path=sock_path, detail="untrusted socket ownership/mode")

sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.settimeout(timeout_sec)
try:
    sock.connect(sock_path)
    if require_root and not check_peer_is_root(sock):
        fail("PERMISSION_DENIED", "ipc_untrusted", f"IPC 对端进程非 root, 拒绝发送写指令: {sock_path}", path=sock_path, detail="peer is not root")
    write_err = None
    try:
        sock.sendall((payload_text + "\\n").encode("utf-8"))
    except OSError as exc:
        if exc.errno not in (errno.EPIPE, errno.ECONNRESET, errno.ENOTCONN):
            raise
        write_err = exc
    chunks = []
    total = 0
    while True:
        try:
            chunk = sock.recv(4096)
        except OSError as exc:
            if chunks and exc.errno == errno.ECONNRESET:
                break
            raise
        if not chunk:
            break
        total += len(chunk)
        if total > 65536:
            fail("DAEMON_FAILED", "daemon_failed", "IPC 响应超过大小上限", path=sock_path)
        chunks.append(chunk)
        if b"\\n" in chunk:
            break
    raw = b"".join(chunks).split(b"\\n", 1)[0].strip()
    if not raw:
        if write_err is not None:
            raise write_err
        fail("DAEMON_FAILED", "ipc_unavailable", "IPC 守护提前关闭连接", path=sock_path)
    sys.stdout.write(raw.decode("utf-8"))
except PermissionError as exc:
    fail("PERMISSION_DENIED", "ipc_unauthorized", f"无权限连接守护 IPC 套接字: {exc}", path=sock_path, detail=str(exc))
except OSError as exc:
    if exc.errno in (errno.ENOENT, errno.ECONNREFUSED, errno.ENOTSOCK):
        fail("DAEMON_FAILED", "ipc_unavailable", f"守护 IPC 套接字未就绪: {exc}", path=sock_path, detail=str(exc))
    fail("DAEMON_FAILED", "daemon_failed", f"守护 IPC 通信失败: {exc}", path=sock_path, detail=str(exc))
finally:
    try:
        sock.close()
    except Exception:
        pass
`;
