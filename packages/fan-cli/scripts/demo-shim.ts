/**
 * `@iyowei/fan-cli` 终端演示 GIF (`docs/assets/demo.tape`) 的无硬件副作用模拟桩:
 * 直连真实 `runCli` 入口与 `liveSettle` 实时帧渲染, 通过环境变量 `FAN_DEMO_STATE` 跨命令延续双风扇状态,
 * 避免录制过程弹出 `sudo` 提权提示或改动宿主机物理风扇与真实守护状态。
 */
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import type {
  FanInfo,
  FanPersistedState,
  FanStateStore,
  FanTransport,
  PersistDaemonStatus,
} from '@iyowei/fan';

import { runCli } from '../src/cli.ts';

interface SimFan {
  index: number;
  actualRpm: number;
  targetRpm: number;
  minRpm: number;
  maxRpm: number;
  mode: 'auto' | 'manual';
}

interface SimState {
  fans: SimFan[];
  hotspotTempC: number;
  persisted: FanPersistedState | null;
}

const STATE_FILE =
  process.env.FAN_DEMO_STATE?.trim() ||
  join(tmpdir(), 'fan-cli-vhs-demo-state.json');

const DEFAULT_STATE: SimState = {
  fans: [
    {
      index: 0,
      actualRpm: 0,
      targetRpm: 0,
      minRpm: 1350,
      maxRpm: 6250,
      mode: 'auto',
    },
    {
      index: 1,
      actualRpm: 0,
      targetRpm: 0,
      minRpm: 1350,
      maxRpm: 6750,
      mode: 'auto',
    },
  ],
  hotspotTempC: 44.5,
  persisted: {
    version: 1,
    updatedAt: new Date().toISOString(),
    fans: { '0': { mode: 'auto' }, '1': { mode: 'auto' } },
  },
};

function loadSim(): SimState {
  if (!existsSync(STATE_FILE)) return structuredClone(DEFAULT_STATE);
  return JSON.parse(readFileSync(STATE_FILE, 'utf8')) as SimState;
}

function saveSim(state: SimState): void {
  writeFileSync(STATE_FILE, JSON.stringify(state));
}

function toFanInfo(fan: SimFan): FanInfo {
  const span = Math.max(1, fan.maxRpm - fan.minRpm);
  const clamped = Math.max(
    0,
    Math.min(100, ((fan.actualRpm - fan.minRpm) / span) * 100),
  );
  return {
    index: fan.index,
    actualRpm: Math.round(fan.actualRpm),
    targetRpm: Math.round(fan.targetRpm),
    minRpm: fan.minRpm,
    maxRpm: fan.maxRpm,
    mode: fan.mode,
    percent: fan.actualRpm <= fan.minRpm ? 0 : Math.round(clamped * 10) / 10,
  };
}

function stepPhysics(sim: SimState): void {
  let avgPct = 0;
  for (const fan of sim.fans) {
    const goal = fan.mode === 'auto' ? 0 : fan.targetRpm;
    const diff = goal - fan.actualRpm;
    if (diff > 0) {
      fan.actualRpm =
        fan.actualRpm === 0
          ? Math.min(goal, fan.minRpm + 180)
          : Math.min(goal, fan.actualRpm + 540);
    } else if (diff < 0) {
      fan.actualRpm = Math.max(goal, fan.actualRpm - 620);
    }
    avgPct +=
      (fan.actualRpm - fan.minRpm) / Math.max(1, fan.maxRpm - fan.minRpm);
  }
  const loadRatio =
    sim.fans.length === 0
      ? 0
      : Math.max(0, Math.min(1, avgPct / sim.fans.length));
  const targetTemp = 44.5 - loadRatio * 7.5;
  sim.hotspotTempC =
    Math.round(
      (sim.hotspotTempC + (targetTemp - sim.hotspotTempC) * 0.45) * 10,
    ) / 10;
}

const sim = loadSim();

const transport: FanTransport = {
  readFans() {
    stepPhysics(sim);
    saveSim(sim);
    return sim.fans.map(toFanInfo);
  },
  applyWrites(requests) {
    for (const req of requests) {
      const fan = sim.fans.find((item) => item.index === req.fanIndex);
      if (!fan) continue;
      if (req.kind === 'auto') {
        fan.mode = 'auto';
        fan.targetRpm = 0;
      } else {
        fan.mode = 'manual';
        fan.targetRpm = Math.max(
          fan.minRpm,
          Math.min(fan.maxRpm, req.targetRpm),
        );
      }
    }
    saveSim(sim);
    return sim.fans.map(toFanInfo);
  },
  isMacsFanControlRunning: () => false,
  readHotspotTempC: () => sim.hotspotTempC,
};

const stateStore: FanStateStore = {
  path: '/Library/Application Support/iyowei-fan/state.json',
  read: () => loadSim().persisted,
  write(next) {
    sim.persisted = next;
    saveSim(sim);
  },
};

const daemonStatus = (installed: boolean): PersistDaemonStatus => ({
  installed,
  running: installed,
  label: 'com.iyowei.fan',
  plistPath: '/Library/LaunchDaemons/com.iyowei.fan.plist',
  daemonScriptPath: '/Library/Application Support/iyowei-fan/fan-helper',
  statePath: stateStore.path,
  socketPath: '/Library/Application Support/iyowei-fan/fan.sock',
  ipcReady: installed,
  logPath: '/var/log/iyowei-fan.log',
  state: sim.persisted,
});

const rawLocale = process.env.FAN_DEMO_LOCALE?.trim().toLowerCase();
const explicitLocale =
  rawLocale === 'zh' || rawLocale === 'en' ? rawLocale : undefined;

const code = await runCli(process.argv.slice(2), {
  transport,
  stateStore,
  persistOps: {
    getStatus: () => daemonStatus(true),
    install: () => daemonStatus(true),
    uninstall: () => daemonStatus(false),
    ensure: () => ({ status: daemonStatus(true), action: 'unchanged' }),
  },
  platform: 'darwin',
  ...(explicitLocale !== undefined ? { locale: explicitLocale } : {}),
  stdoutColor: true,
  stderrColor: true,
  liveSettle: true,
  settleIntervalMs: 90,
});

process.exitCode = code;
