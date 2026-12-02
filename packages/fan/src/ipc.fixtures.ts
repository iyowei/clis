/**
 * 本地守护 Unix Domain Socket IPC 真实仿真测试夹具 (仅测试使用, 不进公开 API 产物)。
 */
import { type ChildProcess, spawn, spawnSync } from 'node:child_process';
import {
  closeSync,
  existsSync,
  mkdtempSync,
  openSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { DAEMON_IPC_CORE_PY } from './daemon-ipc-script.ts';
import { DAEMON_CORE_PY } from './daemon-script.ts';
import { createMacOsDaemonIpc } from './ipc.ts';
import { MACOS_PYTHON3_BIN } from './smc-apple.ts';
import { SMC_PY_STRUCTS_AND_CORE } from './smc-script.ts';
import type { FanInfo } from './types.ts';

export function resolveIpcTestPython3(): string | null {
  if (process.platform === 'win32') return null;
  const candidates =
    process.platform === 'darwin'
      ? [MACOS_PYTHON3_BIN, 'python3']
      : ['python3'];
  for (const bin of candidates) {
    if (bin.startsWith('/') && !existsSync(bin)) continue;
    const res = spawnSync(
      bin,
      [
        '-c',
        'import ctypes, json, socket, struct, sys, threading; print(sys.executable)',
      ],
      {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    if (res.status === 0) {
      const resolved = res.stdout.trim();
      if (resolved !== '' && existsSync(resolved)) {
        return resolved;
      }
      return bin;
    }
  }
  return null;
}

export const DUAL_IPC_FANS: readonly FanInfo[] = [
  {
    index: 0,
    actualRpm: 1350,
    targetRpm: 1350,
    minRpm: 1350,
    maxRpm: 6250,
    mode: 'auto',
    percent: 0,
  },
  {
    index: 1,
    actualRpm: 1350,
    targetRpm: 1350,
    minRpm: 1350,
    maxRpm: 6750,
    mode: 'auto',
    percent: 0,
  },
];

export interface FakeDaemonTrace {
  writes: number;
  detached: number[];
  fans: Record<string, { mode: string; target: number }>;
}

export interface LiveFakeDaemon {
  dir: string;
  socketPath: string;
  statePath: string;
  tracePath: string;
  proc: ChildProcess;
  killHard: () => void;
  readTrace: () => FakeDaemonTrace;
}

export interface IpcTestSandbox {
  makeShortTempDir: () => string;
  startFakeIpcDaemon: (options: {
    dir: string;
    socketPath: string;
    statePath: string;
    rejectPeer?: boolean;
  }) => LiveFakeDaemon;
  sendRawSocketPayload: (
    socketPath: string,
    rawText: string,
  ) => Record<string, unknown>;
  cleanup: () => void;
}

function buildFakeDaemonPy(options: {
  statePath: string;
  socketPath: string;
  tracePath: string;
  rejectPeer: boolean;
}): string {
  return `
import ctypes, json, math, os, signal, socket, stat as stat_mod, struct, sys, threading, time
try:
    import grp
except ImportError:
    grp = None
try:
    import pwd
except ImportError:
    pwd = None

STATE_PATH = ${JSON.stringify(options.statePath)}
SOCKET_PATH = ${JSON.stringify(options.socketPath)}
TRACE_PATH = ${JSON.stringify(options.tracePath)}

class FakeLibC:
    pass

libc = ctypes.CDLL("/usr/lib/libc.dylib") if sys.platform == "darwin" else FakeLibC()

${SMC_PY_STRUCTS_AND_CORE}
${DAEMON_CORE_PY}
${DAEMON_IPC_CORE_PY}

class FakeConn:
    value = 1

class FakeIOKit:
    def IOServiceClose(self, _conn):
        pass

iokit = FakeIOKit()

class FakeSMC:
    def __init__(self):
        self.write_count = 0
        self.store = {
            "FNum": ("ui8 ", b"\\x02"),
            "Ftst": ("ui8 ", b"\\x00"),
            "F0Md": ("ui8 ", b"\\x00"),
            "F1Md": ("ui8 ", b"\\x00"),
            "F0Mn": ("flt ", struct.pack("<f", 1350.0)),
            "F0Mx": ("flt ", struct.pack("<f", 6250.0)),
            "F0Ac": ("flt ", struct.pack("<f", 1350.0)),
            "F0Tg": ("flt ", struct.pack("<f", 1350.0)),
            "F1Mn": ("flt ", struct.pack("<f", 1350.0)),
            "F1Mx": ("flt ", struct.pack("<f", 6750.0)),
            "F1Ac": ("flt ", struct.pack("<f", 1350.0)),
            "F1Tg": ("flt ", struct.pack("<f", 1350.0)),
            "Tp01": ("flt ", struct.pack("<f", 58.4)),
        }

    def call_raw(self, _conn, inp):
        out = SMCKeyData()
        k = unfoucc(inp.key)
        if k not in self.store:
            out.result = K_SMC_KEY_NOT_FOUND
            return out
        dt, raw = self.store[k]
        if inp.data8 == K_SMC_GET_KEY_INFO:
            out.result = 0
            out.keyInfo.dataType = fourcc(dt)
            out.keyInfo.dataSize = len(raw)
            return out
        if inp.data8 == K_SMC_READ_KEY:
            out.result = 0
            for i, b in enumerate(raw):
                out.bytes[i] = b
            return out
        if inp.data8 == K_SMC_WRITE_KEY:
            self.write_count += 1
            sz = inp.keyInfo.dataSize
            payload = bytes(inp.bytes[:sz])
            self.store[k] = (dt, payload)
            if k == "F0Tg":
                self.store["F0Ac"] = (dt, payload)
            elif k == "F1Tg":
                self.store["F1Ac"] = (dt, payload)
            out.result = 0
            return out
        raise RuntimeError(f"unexpected op {inp.data8}")

SMC_MODE_STABILIZE_SEC = 0.0
fake_smc = FakeSMC()
smc_call_raw = fake_smc.call_raw
smc_open = lambda: FakeConn()
thermal_state = create_thermal_state()
smc_lock = threading.Lock()
stop_event = threading.Event()

def write_trace():
    snap = {
        "writes": fake_smc.write_count,
        "detached": sorted(list(thermal_state["detached"])),
        "fans": {
            "0": {"mode": read_fan_mode(None, 0), "target": float(read_key(None, "F0Tg"))},
            "1": {"mode": read_fan_mode(None, 1), "target": float(read_key(None, "F1Tg"))},
        },
    }
    tmp = f"{TRACE_PATH}.tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(snap, fh)
    os.replace(tmp, TRACE_PATH)

orig_dispatch = ipc_dispatch_request
def wrapped_dispatch(req, ts, lk):
    res = orig_dispatch(req, ts, lk)
    write_trace()
    return res

ipc_dispatch_request = wrapped_dispatch
write_trace()

auth_fn = (lambda _s: False) if ${options.rejectPeer ? 'True' : 'False'} else ipc_is_authorized_peer
srv, thread = start_ipc_server(SOCKET_PATH, thermal_state, smc_lock, stop_event=stop_event, auth_fn=auth_fn)

def handle_sig(_signum, _frame):
    stop_event.set()

signal.signal(signal.SIGTERM, handle_sig)
signal.signal(signal.SIGINT, handle_sig)
while not stop_event.is_set():
    time.sleep(0.05)
thread.join(timeout=1.0)
`;
}

export function createIpcTestSandbox(
  python3Bin: string | null,
): IpcTestSandbox {
  const tempDirs: string[] = [];
  const liveProcs: ChildProcess[] = [];

  function makeShortTempDir(): string {
    const baseDir = existsSync('/tmp')
      ? realpathSync('/tmp')
      : realpathSync(tmpdir());
    const dir = mkdtempSync(join(baseDir, 'fi-'));
    tempDirs.push(dir);
    return dir;
  }

  function startFakeIpcDaemon(options: {
    dir: string;
    socketPath: string;
    statePath: string;
    rejectPeer?: boolean;
  }): LiveFakeDaemon {
    const tracePath = join(options.dir, 'daemon-trace.json');
    const scriptPath = join(options.dir, 'fake-ipc-daemon.py');
    const stderrPath = join(options.dir, 'daemon-stderr.log');
    writeFileSync(
      scriptPath,
      buildFakeDaemonPy({
        statePath: options.statePath,
        socketPath: options.socketPath,
        tracePath,
        rejectPeer: options.rejectPeer === true,
      }),
      'utf8',
    );
    const stderrFd = openSync(stderrPath, 'w');
    let proc: ChildProcess;
    try {
      proc = spawn(python3Bin!, [scriptPath], {
        stdio: ['ignore', 'ignore', stderrFd],
      });
    } finally {
      closeSync(stderrFd);
    }
    liveProcs.push(proc);

    const readStderrDiag = (): string => {
      try {
        const text = readFileSync(stderrPath, 'utf8').trim();
        return text !== '' ? ` | stderr=${text}` : '';
      } catch {
        return '';
      }
    };

    if (options.rejectPeer !== true) {
      const probe = createMacOsDaemonIpc({
        socketPath: options.socketPath,
        platform: process.platform,
        python3Bin: python3Bin!,
        requireRootSocket: false,
        pingTimeoutMs: 5_000,
      });
      if (!probe.waitReady(15_000)) {
        throw new Error(
          `Fake IPC daemon failed to start at ${options.socketPath} (python3=${python3Bin}, exit=${String(proc.exitCode)}, signal=${String(proc.signalCode)})${readStderrDiag()}`,
        );
      }
    } else {
      const deadline = Date.now() + 15_000;
      const waitBuf = new Int32Array(new SharedArrayBuffer(4));
      while (!existsSync(options.socketPath) && Date.now() < deadline) {
        Atomics.wait(waitBuf, 0, 0, 25);
      }
      if (!existsSync(options.socketPath)) {
        throw new Error(
          `Reject-peer IPC daemon socket missing: ${options.socketPath} (python3=${python3Bin}, exit=${String(proc.exitCode)})${readStderrDiag()}`,
        );
      }
    }

    return {
      dir: options.dir,
      socketPath: options.socketPath,
      statePath: options.statePath,
      tracePath,
      proc,
      killHard: () => {
        try {
          proc.kill('SIGKILL');
        } catch {
          // ignore
        }
      },
      readTrace: () =>
        JSON.parse(readFileSync(tracePath, 'utf8')) as FakeDaemonTrace,
    };
  }

  function sendRawSocketPayload(
    socketPath: string,
    rawText: string,
  ): Record<string, unknown> {
    const dir = makeShortTempDir();
    const clientPath = join(dir, 'raw-client.py');
    writeFileSync(
      clientPath,
      `
import errno, socket, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(3.0)
s.connect(sys.argv[1])
if sys.argv[2] != "__EMPTY__":
    try:
        s.sendall(sys.argv[2].encode("utf-8"))
    except OSError as exc:
        if exc.errno not in (errno.EPIPE, errno.ECONNRESET, errno.ENOTCONN):
            raise
try:
    s.shutdown(socket.SHUT_WR)
except OSError as exc:
    if exc.errno not in (errno.EPIPE, errno.ECONNRESET, errno.ENOTCONN):
        raise
chunks = []
while True:
    try:
        c = s.recv(4096)
    except OSError as exc:
        if chunks and exc.errno == errno.ECONNRESET:
            break
        raise
    if not c:
        break
    chunks.append(c)
s.close()
sys.stdout.write(b"".join(chunks).decode("utf-8", "replace"))
`,
      'utf8',
    );
    const res = spawnSync(python3Bin!, [clientPath, socketPath, rawText], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 10_000,
    });
    if (res.status !== 0) {
      throw new Error(`raw socket client failed: ${res.stderr}`);
    }
    return JSON.parse(res.stdout.trim()) as Record<string, unknown>;
  }

  function cleanup(): void {
    for (const proc of liveProcs.splice(0)) {
      try {
        proc.kill('SIGKILL');
      } catch {
        // ignore
      }
    }
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  }

  return {
    makeShortTempDir,
    startFakeIpcDaemon,
    sendRawSocketPayload,
    cleanup,
  };
}
