/*
 * Comprehensive native C test harness for `@iyowei/fan` (compiled with -DFAN_TEST_BUILD).
 * Exercises the exact production C modules (smc.c, daemon.c, thermal.c, ipc.c, state_fs.c,
 * json_mini.c) with injectable FakeSMC and FakePM hooks, with zero Python dependency.
 *
 * Subcommands (10):
 *   smc-matrix                     -> M5 / M1-M2 / M3-M4 Ftst / Intel FS!+fpe2 / Air 0-fan
 *   power-state-machine <state>    -> FullWake, idle display, clamshell, DarkWake, SIGTERM
 *   thermal-floor <state>          -> 48C Tf06 ignore, 56C linear boost, 63C max, --once, --fixed
 *   thermal-edge <state>           -> 11.5C Tg1C discovery, single-fan update, 4-miss fail-safe
 *   thermal-auto-boost <state>     -> 45C->63C linear default & custom boostTempC/boostFullTempC,
 *                                     hysteresis, sensor loss, corrupt state, hot boot, disk reload
 *   bind-guard <file> <symlink>    -> ipc_server_start refuses regular file & symlink
 *   dir-guard <mid> <leaf> <ok>    -> ensure_dir_secure refuses mid/leaf symlinks
 *   mock-ipc <sock> <state> <trace> [reject-peer:0|1]
 *                                  -> live ipc.c server backed by FakeSMC
 *   raw-client <sock> <payload>    -> raw AF_UNIX frame client
 *   hardening-guards <work-dir>    -> F%X* keys, rollback, suspended IPC, ancestor symlink,
 *                                     FIFO, launchctl retry/rollback, invalid state zero-out
 */
#include <errno.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/un.h>
#include <unistd.h>

#include "../daemon.h"
#include "../ipc.h"
#include "../json_mini.h"
#include "../smc.h"
#include "../state_fs.h"
#include "../thermal.h"

#define MAX_FAKE_KEYS 64

typedef struct {
  char key[5];
  char dt[5];
  uint8_t data[32];
  uint32_t sz;
} fake_kv_t;

typedef struct {
  fake_kv_t kv[MAX_FAKE_KEYS];
  size_t count;
  bool lock_with_ftst;
  int unlock_delay_writes;
  int pending_unlock_writes;
  int stale_reads_after_write;
  int stale_reads_left;
  int write_count;
  int open_count;
  bool mirror_tg_to_ac;
  const char *fail_write_key;
  const char *idx_keys[16];
  size_t idx_key_count;
} fake_smc_t;

static fake_smc_t g_fake;

static void fake_reset(void) {
  memset(&g_fake, 0, sizeof(g_fake));
}

static fake_kv_t *fake_find(const char *key) {
  for (size_t i = 0; i < g_fake.count; i++) {
    if (strcmp(g_fake.kv[i].key, key) == 0) return &g_fake.kv[i];
  }
  return NULL;
}

static void fake_set(const char *key, const char *dt, const void *data, uint32_t sz) {
  fake_kv_t *e = fake_find(key);
  if (e == NULL) {
    if (g_fake.count >= MAX_FAKE_KEYS) abort();
    e = &g_fake.kv[g_fake.count++];
    snprintf(e->key, sizeof(e->key), "%s", key);
  }
  snprintf(e->dt, sizeof(e->dt), "%s", dt);
  e->sz = sz;
  memset(e->data, 0, sizeof(e->data));
  memcpy(e->data, data, sz);
}

static void fake_del(const char *key) {
  for (size_t i = 0; i < g_fake.count; i++) {
    if (strcmp(g_fake.kv[i].key, key) == 0) {
      g_fake.kv[i] = g_fake.kv[--g_fake.count];
      return;
    }
  }
}

static void fake_set_u8(const char *k, uint8_t v) {
  fake_set(k, "ui8 ", &v, 1);
}
static void fake_set_flt(const char *k, float v) {
  fake_set(k, "flt ", &v, 4);
}
static void fake_set_u32_be(const char *k, uint32_t v) {
  uint8_t b[4] = {(uint8_t)(v >> 24), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v};
  fake_set(k, "ui32", b, 4);
}
static void fake_set_fpe2(const char *k, double rpm) {
  uint16_t raw = (uint16_t)llround(rpm * 4.0);
  uint8_t b[2] = {(uint8_t)(raw >> 8), (uint8_t)(raw & 0xFFu)};
  fake_set(k, "fpe2", b, 2);
}

static int fake_smc_open(io_connect_t *out_conn, char *err_buf, size_t err_cap) {
  (void)err_buf;
  (void)err_cap;
  g_fake.open_count++;
  *out_conn = 1;
  return 0;
}

static void fake_smc_close(io_connect_t conn) {
  (void)conn;
}

static bool fake_smc_call_raw(io_connect_t conn, const smc_key_data_t *inp, smc_key_data_t *out,
                              char *err_buf, size_t err_cap) {
  (void)conn;
  (void)err_buf;
  (void)err_cap;
  if (inp->data8 == K_SMC_GET_KEY_FROM_INDEX) {
    if (inp->data32 < g_fake.idx_key_count) {
      out->result = 0;
      out->key = smc_fourcc(g_fake.idx_keys[inp->data32]);
    } else {
      out->result = K_SMC_KEY_NOT_FOUND;
    }
    return true;
  }
  char k[5];
  smc_unfourcc(inp->key, k);
  fake_kv_t *e = fake_find(k);
  if (e == NULL) {
    out->result = K_SMC_KEY_NOT_FOUND;
    return true;
  }
  if (inp->data8 == K_SMC_GET_KEY_INFO) {
    out->result = 0;
    out->key_info.data_type = smc_fourcc(e->dt);
    out->key_info.data_size = e->sz;
    return true;
  }
  if (inp->data8 == K_SMC_READ_KEY) {
    if (g_fake.stale_reads_left > 0 && strlen(k) == 4 && strcmp(k + 2, "Md") == 0) {
      g_fake.stale_reads_left--;
      out->result = 0;
      out->bytes[0] = 0;
      return true;
    }
    out->result = 0;
    memcpy(out->bytes, e->data, e->sz);
    return true;
  }
  if (inp->data8 == K_SMC_WRITE_KEY) {
    g_fake.write_count++;
    if (g_fake.fail_write_key != NULL && strcmp(k, g_fake.fail_write_key) == 0) {
      if (err_buf != NULL && err_cap > 0) {
        snprintf(err_buf, err_cap, "injected SMC write failure on %s", k);
      }
      out->result = 130;
      return false;
    }
    uint32_t sz = inp->key_info.data_size;
    if (sz > 32) sz = 32;
    if (g_fake.lock_with_ftst && strlen(k) == 4 && strcmp(k + 2, "Md") == 0) {
      fake_kv_t *ft = fake_find("Ftst");
      if (ft == NULL || ft->data[0] == 0) {
        out->result = 130;
        return true;
      }
      if (g_fake.pending_unlock_writes > 0) {
        g_fake.pending_unlock_writes--;
        out->result = 130;
        return true;
      }
    }
    memcpy(e->data, inp->bytes, sz);
    e->sz = sz;
    if (g_fake.stale_reads_after_write > 0 && strlen(k) == 4 && strcmp(k + 2, "Md") == 0 &&
        inp->bytes[0] == 1) {
      g_fake.stale_reads_left = g_fake.stale_reads_after_write;
    }
    if (g_fake.lock_with_ftst && strcmp(k, "Ftst") == 0) {
      if (inp->bytes[0] == 1) {
        g_fake.pending_unlock_writes = g_fake.unlock_delay_writes;
      } else if (inp->bytes[0] == 0) {
        for (size_t i = 0; i < g_fake.count; i++) {
          if (strlen(g_fake.kv[i].key) == 4 && strcmp(g_fake.kv[i].key + 2, "Md") == 0 &&
              g_fake.kv[i].data[0] == 0) {
            g_fake.kv[i].data[0] = 3;
          }
        }
      }
    }
    if (g_fake.mirror_tg_to_ac) {
      if (strcmp(k, "F0Tg") == 0)
        fake_set("F0Ac", e->dt, inp->bytes, sz);
      else if (strcmp(k, "F1Tg") == 0)
        fake_set("F1Ac", e->dt, inp->bytes, sz);
    }
    out->result = 0;
    return true;
  }
  return false;
}

static void bind_fake_smc(void) {
  g_test_smc_open = fake_smc_open;
  g_test_smc_close = fake_smc_close;
  g_test_smc_call_raw = fake_smc_call_raw;
  g_test_mode_stabilize_sec = 0.0;
}

static int fail(const char *msg) {
  fprintf(stderr, "ASSERT FAILED: %s\n", msg);
  return 1;
}

#define CHECK(cond, msg)                                                                           \
  do {                                                                                             \
    if (!(cond)) return fail(msg);                                                                 \
  } while (0)

static int run_smc_matrix(void) {
  bind_fake_smc();
  char err[256] = {0};

  /* 1) Apple M5: lowercase F0md */
  fake_reset();
  fake_set_u8("FNum", 1);
  fake_set_u8("F0md", 0);
  fake_set_flt("F0Tg", 1350.0f);
  CHECK(smc_read_fan_count(1) == 1, "m5 fan count");
  CHECK(!smc_is_fan_manual(1, 0), "m5 initial auto");
  CHECK(smc_set_fan_mode(1, 0, true, err, sizeof(err)), "m5 set manual");
  CHECK(smc_is_fan_manual(1, 0), "m5 is manual");
  CHECK(smc_set_fan_mode(1, 0, false, err, sizeof(err)), "m5 set auto");
  CHECK(!smc_is_fan_manual(1, 0), "m5 back auto");

  /* 2) Apple M1/M2 Pro: F0Md/F1Md with delayed readback */
  fake_reset();
  g_fake.stale_reads_after_write = 2;
  fake_set_u8("FNum", 2);
  fake_set_u8("F0Md", 0);
  fake_set_u8("F1Md", 0);
  CHECK(!smc_is_fan_manual(1, 0), "m2 initial auto");
  CHECK(smc_set_fan_mode(1, 0, true, err, sizeof(err)), "m2 f0 manual");
  CHECK(smc_set_fan_mode(1, 1, true, err, sizeof(err)), "m2 f1 manual");
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "m2 both manual");
  CHECK(fake_find("F0Md")->data[0] == 1 && fake_find("F1Md")->data[0] == 1, "m2 raw bytes");

  /* Stuck F0Md must report real switch failure, not key not found */
  fake_reset();
  g_fake.stale_reads_after_write = 9999;
  g_test_direct_window_sec = 0.06;
  fake_set_u8("FNum", 1);
  fake_set_u8("F0Md", 0);
  err[0] = '\0';
  CHECK(!smc_set_fan_mode(1, 0, true, err, sizeof(err)), "stuck m2 must fail");
  CHECK(strstr(err, "failed to switch F0Md") != NULL, "stuck m2 err text");
  CHECK(strstr(err, "key not found") == NULL, "stuck m2 no key-not-found");
  g_test_direct_window_sec = 1.5;

  /* 3) Apple M3/M4: Ftst lock + mode=3 + delayed unlock + all-auto release */
  fake_reset();
  g_fake.lock_with_ftst = true;
  g_fake.unlock_delay_writes = 2;
  fake_set_u8("FNum", 2);
  fake_set_u8("Ftst", 0);
  fake_set_u8("F0Md", 3);
  fake_set_u8("F1Md", 3);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "m4 init auto");
  CHECK(smc_set_fan_mode(1, 0, true, err, sizeof(err)), "m4 f0 manual");
  CHECK(smc_set_fan_mode(1, 1, true, err, sizeof(err)), "m4 f1 manual");
  CHECK(fake_find("Ftst")->data[0] == 1, "m4 ftst unlocked");
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "m4 both manual");

  CHECK(smc_set_fan_mode(1, 0, false, err, sizeof(err)), "m4 f0 auto");
  smc_sync_ftst_if_all_auto(1, 2);
  CHECK(fake_find("Ftst")->data[0] == 1, "m4 ftst stays 1 while f1 manual");
  CHECK(!smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "m4 f0 auto f1 manual");

  CHECK(smc_set_fan_mode(1, 1, false, err, sizeof(err)), "m4 f1 auto");
  smc_sync_ftst_if_all_auto(1, 2);
  CHECK(fake_find("Ftst")->data[0] == 0, "m4 ftst reset to 0");
  CHECK(!smc_is_fan_manual(1, 1), "m4 f1 auto");

  /* 4) Classic Intel Mac: FS! bitmask + fpe2 */
  fake_reset();
  uint8_t fs_zero[2] = {0, 0};
  fake_set_u8("FNum", 2);
  fake_set("FS! ", "{fds", fs_zero, 2);
  fake_set_fpe2("F0Tg", 2000.0);
  double val = 0.0;
  CHECK(!smc_is_fan_manual(1, 0), "intel init auto");
  CHECK(smc_read_key(1, "F0Tg", &val, err, sizeof(err)) && fabs(val - 2000.0) < 1e-6,
        "intel read fpe2");
  CHECK(smc_set_fan_mode(1, 0, true, err, sizeof(err)), "intel f0 manual");
  CHECK(smc_set_fan_mode(1, 1, true, err, sizeof(err)), "intel f1 manual");
  CHECK(fake_find("FS! ")->data[0] == 0 && fake_find("FS! ")->data[1] == 3, "intel FS! 0x0003");
  CHECK(smc_write_key(1, "F0Tg", 3250.5, err, sizeof(err)), "intel write fpe2");
  CHECK(smc_read_key(1, "F0Tg", &val, err, sizeof(err)) && fabs(val - 3250.5) < 1e-6,
        "intel verify fpe2");
  CHECK(smc_set_fan_mode(1, 0, false, err, sizeof(err)), "intel f0 auto");
  CHECK(fake_find("FS! ")->data[1] == 2, "intel FS! 0x0002");
  CHECK(!smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "intel mixed mode");

  /* 5) Fanless MacBook Air: missing FNum -> 0 fans */
  fake_reset();
  CHECK(smc_read_fan_count(1) == 0, "air 0 fans");

  puts("ALL_OK");
  return 0;
}

static int g_pm_clamshell = 0;
static int g_pm_causes_sleep = 0;
static int g_pm_full_wake = 0;
static int g_pm_user_active = 1;

static int fake_read_pm_bool(io_service_t svc, const char *key) {
  if (!svc) return -1;
  if (strcmp(key, "AppleClamshellState") == 0) return g_pm_clamshell;
  if (strcmp(key, "AppleClamshellCausesSleep") == 0) return g_pm_causes_sleep;
  if (strcmp(key, "IOPMUserTriggeredFullWake") == 0) return g_pm_full_wake;
  if (strcmp(key, "IOPMUserIsActive") == 0) return g_pm_user_active;
  return -1;
}

static int run_power_state_machine(const char *state_path) {
  bind_fake_smc();
  g_test_read_pm_bool = fake_read_pm_bool;

  fake_reset();
  fake_set_u8("FNum", 2);
  fake_set_u8("F0md", 1);
  fake_set_u8("F1md", 1);
  fake_set_flt("F0Mn", 1350.0f);
  fake_set_flt("F0Mx", 6250.0f);
  fake_set_flt("F0Tg", 6250.0f);
  fake_set_flt("F1Mn", 1350.0f);
  fake_set_flt("F1Mx", 6750.0f);
  fake_set_flt("F1Tg", 6750.0f);

  /* 1) USB-C wake promoted to FullWake (FullWake=0, UserIsActive=1): must NOT treat as DarkWake */
  g_pm_clamshell = 0;
  g_pm_causes_sleep = 0;
  g_pm_full_wake = 0;
  g_pm_user_active = 1;

  fan_test_daemon_handle_t *h = fan_test_daemon_create(state_path, 1);
  CHECK(h != NULL, "daemon create");
  fan_test_daemon_boot(h);
  CHECK(!fan_test_daemon_is_dark_wake(h), "not dark wake");
  CHECK(!fan_test_daemon_is_suspended(h), "not suspended");
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "boot manual");

  /* 2) Idle display sleep during active session: stay manual */
  g_pm_user_active = 0;
  fan_test_daemon_interest(h);
  CHECK(!fan_test_daemon_is_suspended(h) && smc_is_fan_manual(1, 0), "idle display keeps manual");

  /* 3) Clamshell with external display (CausesSleep=0) stays manual; unplug (CausesSleep=1) -> auto
   */
  g_pm_user_active = 1;
  g_pm_clamshell = 1;
  g_pm_causes_sleep = 0;
  fan_test_daemon_interest(h);
  CHECK(!fan_test_daemon_is_suspended(h) && smc_is_fan_manual(1, 0), "ext clamshell keeps manual");

  g_pm_causes_sleep = 1;
  fan_test_daemon_interest(h);
  CHECK(fan_test_daemon_is_suspended(h) && !smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1),
        "unplug clamshell auto");

  /* Open lid -> restore full speed */
  g_pm_clamshell = 0;
  g_pm_causes_sleep = 0;
  fan_test_daemon_interest(h);
  CHECK(!fan_test_daemon_is_suspended(h) && smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1),
        "lid open restores");

  /* 4) Sleep -> headless DarkWake -> force-release -> user FullWake promotion */
  fan_test_daemon_will_sleep(h);
  CHECK(fan_test_daemon_is_suspended(h) && !smc_is_fan_manual(1, 0), "sleep releases");

  g_pm_full_wake = 0;
  g_pm_user_active = 0;
  fan_test_daemon_powered_on(h);
  CHECK(fan_test_daemon_is_dark_wake(h) && fan_test_daemon_is_suspended(h),
        "dark wake stays suspended");
  CHECK(!smc_is_fan_manual(1, 0), "dark wake auto");

  char err[128] = {0};
  smc_set_fan_mode(1, 0, true, err, sizeof(err));
  fan_test_daemon_powered_on(h);
  CHECK(!smc_is_fan_manual(1, 0), "dark wake force check releases");

  g_pm_user_active = 1;
  fan_test_daemon_interest(h);
  double tg0 = 0.0, tg1 = 0.0;
  CHECK(!fan_test_daemon_is_dark_wake(h) && !fan_test_daemon_is_suspended(h), "full wake promoted");
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "full wake restored manual");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 6250.0) < 1.0, "f0 6250");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 6750.0) < 1.0, "f1 6750");

  /* 5) SIGTERM shutdown releases to auto */
  fan_test_daemon_shutdown(h, "signal-15");
  CHECK(fan_test_daemon_is_suspended(h) && !smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1),
        "shutdown auto");
  fan_test_daemon_destroy(h);

  puts("DAEMON_STATE_MACHINE_OK");
  return 0;
}

static int run_thermal_floor(const char *state_path) {
  bind_fake_smc();
  g_test_read_pm_bool = fake_read_pm_bool;
  g_pm_clamshell = 0;
  g_pm_causes_sleep = 0;
  g_pm_full_wake = 1;
  g_pm_user_active = 1;

  fake_reset();
  fake_set_u8("FNum", 2);
  fake_set_u8("F0md", 1);
  fake_set_u8("F1md", 1);
  fake_set_flt("F0Mn", 1350.0f);
  fake_set_flt("F0Mx", 6250.0f);
  fake_set_flt("F0Tg", 3000.0f);
  fake_set_flt("F1Mn", 1350.0f);
  fake_set_flt("F1Mx", 6750.0f);
  fake_set_flt("F1Tg", 3000.0f);
  fake_set_flt("Tp00", 48.0f);
  fake_set_flt("Tg08", 46.5f);
  fake_set_flt("Tf06", 101.05f); /* calibration constant must be ignored */

  fan_test_daemon_handle_t *h = fan_test_daemon_create(state_path, 1);
  fan_test_daemon_boot(h);

  double tg0 = 0.0, tg1 = 0.0;
  char err[128] = {0};

  /* 1) 48C office temp: ignore Tf06=101.05, hold 3000 floor */
  fan_test_daemon_thermal_tick(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 3000.0) < 1.0, "48C f0 3000");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 3000.0) < 1.0, "48C f1 3000");

  /* 2) Linear 45->63C: 56C boosts >4000; 63C hits full max */
  fake_set_flt("Tp00", 56.0f);
  for (int i = 0; i < 6; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && tg0 > 4000.0 && tg0 < 4700.0,
        "56C linear f0 ~4344");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && tg1 > tg0, "56C f1 > f0");

  fake_set_flt("Tp00", 63.0f);
  for (int i = 0; i < 18; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 6250.0) < 1.0, "63C f0 6250");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 6750.0) < 1.0, "63C f1 6750");

  /* 3) Cooldown to 45C: never below 3000, settles exactly on 3000 */
  fake_set_flt("Tp00", 45.0f);
  for (int i = 0; i < 25; i++) {
    fan_test_daemon_thermal_tick(h);
    CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && tg0 >= 3000.0, "cooldown f0 >= 3000");
    CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && tg1 >= 3000.0, "cooldown f1 >= 3000");
  }
  CHECK(fabs(tg0 - 3000.0) < 1.0 && fabs(tg1 - 3000.0) < 1.0, "cooldown settles at 3000");

  /* 4) External --once writes F0Tg=5200 without touching state.json -> detached */
  smc_write_key(1, "F0Tg", 5200.0, err, sizeof(err));
  fake_set_flt("Tp00", 50.0f);
  fan_test_daemon_thermal_tick(h);
  CHECK(fan_test_daemon_thermal(h)->detached[0], "f0 detached");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 5200.0) < 1.0,
        "f0 stays 5200");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 3000.0) < 1.0,
        "f1 stays 3000");

  /* 5) Switch to --fixed preset (new mtime): 95C triggers zero SMC opens & holds 3000 */
  smc_write_key(1, "F0Tg", 3000.0, err, sizeof(err));
  const char *fixed_json =
      "{\"version\":1,\"updatedAt\":\"2026-11-27T03:25:00.000Z\",\"fans\":{"
      "\"0\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":3000,\"strategy\":\"fixed\"},"
      "\"1\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":3000,\"strategy\":\"fixed\"}}}\n";
  CHECK(atomic_write_bytes(state_path, fixed_json, strlen(fixed_json), 0644, err, sizeof(err)),
        "write fixed state");
  struct timeval tvs[2] = {{2000000000, 0}, {2000000000, 0}};
  utimes(state_path, tvs);
  int before_opens = g_fake.open_count;
  fake_set_flt("Tp00", 95.0f);
  fan_test_daemon_thermal_tick(h);
  CHECK(g_fake.open_count == before_opens, "fixed zero SMC poll");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 3000.0) < 1.0,
        "fixed holds 3000");

  fan_test_daemon_destroy(h);
  puts("THERMAL_FLOOR_LOOP_OK");
  return 0;
}

static int run_thermal_edge(const char *state_path) {
  bind_fake_smc();
  g_test_read_pm_bool = fake_read_pm_bool;
  g_pm_clamshell = 0;
  g_pm_causes_sleep = 0;
  g_pm_full_wake = 1;
  g_pm_user_active = 1;

  fake_reset();
  g_fake.idx_keys[0] = "Tg1C";
  g_fake.idx_keys[1] = "Tf06";
  g_fake.idx_key_count = 2;
  fake_set_u32_be("#KEY", 2);
  fake_set_u8("FNum", 2);
  fake_set_u8("F0md", 1);
  fake_set_u8("F1md", 1);
  fake_set_flt("F0Mn", 1350.0f);
  fake_set_flt("F0Mx", 6250.0f);
  fake_set_flt("F0Tg", 3000.0f);
  fake_set_flt("F1Mn", 1350.0f);
  fake_set_flt("F1Mx", 6750.0f);
  fake_set_flt("F1Tg", 3000.0f);
  fake_set_flt("Tg1C", 11.5f);
  fake_set_flt("Tf06", 101.05f);

  char err[128] = {0};
  double tg0 = 0.0, tg1 = 0.0;

  /* 1) Cold start 11.5C dynamically discovers Tg1C (ignores Tf06), then 94C ramps to max */
  fan_test_daemon_handle_t *h = fan_test_daemon_create(state_path, 1);
  fan_test_daemon_boot(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 3000.0) < 1.0,
        "11.5C boot 3000");
  fake_set_flt("Tg1C", 94.0f);
  for (int i = 0; i < 7; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 6250.0) < 1.0,
        "Tg1C 94C f0 6250");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 6750.0) < 1.0,
        "Tg1C 94C f1 6750");

  /* 2) Under high temp, --once sets Fan 1 back to 3000 -> detached */
  smc_write_key(1, "F1Tg", 3000.0, err, sizeof(err));
  fan_test_daemon_thermal_tick(h);
  CHECK(fan_test_daemon_thermal(h)->detached[1], "f1 detached");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 3000.0) < 1.0,
        "f1 stays 3000");

  /* 3) Persisted update changes only Fan 1 -> sibling Fan 0 is NOT falsely detached */
  smc_write_key(1, "F1Tg", 2500.0, err, sizeof(err));
  const char *upd_json =
      "{\"version\":1,\"updatedAt\":\"2026-11-27T03:31:00.000Z\",\"fans\":{"
      "\"0\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":3000,\"strategy\":\"floor\"},"
      "\"1\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":2500,\"strategy\":\"floor\"}}}\n";
  CHECK(atomic_write_bytes(state_path, upd_json, strlen(upd_json), 0644, err, sizeof(err)),
        "write upd state");
  struct timeval tvs1[2] = {{2000001000, 0}, {2000001000, 0}};
  utimes(state_path, tvs1);
  fake_set_flt("Tg1C", 42.0f);
  for (int i = 0; i < 25; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(!fan_test_daemon_thermal(h)->detached[0], "f0 not detached");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 3000.0) < 1.0,
        "f0 returns 3000");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 2500.0) < 1.0,
        "f1 returns 2500");

  /* 4) Consecutive sensor loss >= MAX_CONSECUTIVE_TEMP_MISSES -> clear EMA & fail-safe auto, then
   * recover */
  fake_del("Tg1C");
  for (int i = 0; i < MAX_CONSECUTIVE_TEMP_MISSES; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(!fan_test_daemon_thermal(h)->has_ema, "ema cleared");
  CHECK(fan_test_daemon_thermal(h)->temp_fail_safe_released, "fail-safe released");
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "fail-safe fans auto");

  fake_set_flt("Tg1C", 42.0f);
  fan_test_daemon_thermal_tick(h);
  CHECK(!fan_test_daemon_thermal(h)->temp_fail_safe_released, "fail-safe recovered");
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "recovered manual");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 3000.0) < 1.0,
        "recovered f0 3000");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 2500.0) < 1.0,
        "recovered f1 2500");
  fan_test_daemon_destroy(h);

  /* 5) All-auto saved state releases manual fans on boot when cool (<= 45C) */
  fake_set_flt("Tg1C", 40.0f);
  const char *auto_json = "{\"version\":1,\"updatedAt\":\"2026-11-27T03:32:00.000Z\",\"fans\":{"
                          "\"0\":{\"mode\":\"auto\"},\"1\":{\"mode\":\"auto\"}}}\n";
  CHECK(atomic_write_bytes(state_path, auto_json, strlen(auto_json), 0644, err, sizeof(err)),
        "write auto state");
  struct timeval tvs2[2] = {{2000002000, 0}, {2000002000, 0}};
  utimes(state_path, tvs2);
  fan_test_daemon_handle_t *h2 = fan_test_daemon_create(state_path, 1);
  fan_test_daemon_boot(h2);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "all auto boot");
  fan_test_daemon_destroy(h2);

  /* 6) R23-B05: corrupt or deleted state.json while floor-managed releases manual fans to auto */
  const char *floor_json =
      "{\"version\":1,\"updatedAt\":\"2026-12-05T00:00:00.000Z\",\"fans\":{"
      "\"0\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":2200,\"strategy\":\"floor\"},"
      "\"1\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":2200,\"strategy\":\"floor\"}}}\n";
  CHECK(atomic_write_bytes(state_path, floor_json, strlen(floor_json), 0644, err, sizeof(err)),
        "write floor state for corrupt test");
  struct timeval tvs3[2] = {{2000003000, 0}, {2000003000, 0}};
  utimes(state_path, tvs3);
  fan_test_daemon_handle_t *h3 = fan_test_daemon_create(state_path, 1);
  fan_test_daemon_boot(h3);
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "floor boot manual before corrupt");
  const char *bad_json = "{corrupt";
  CHECK(atomic_write_bytes(state_path, bad_json, strlen(bad_json), 0644, err, sizeof(err)),
        "write corrupt state");
  struct timeval tvs4[2] = {{2000004000, 0}, {2000004000, 0}};
  utimes(state_path, tvs4);
  fan_test_daemon_thermal_tick(h3);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1),
        "corrupt state releases floor fans to auto");
  fan_test_daemon_destroy(h3);

  CHECK(atomic_write_bytes(state_path, floor_json, strlen(floor_json), 0644, err, sizeof(err)),
        "write floor state for unlink test");
  struct timeval tvs5[2] = {{2000005000, 0}, {2000005000, 0}};
  utimes(state_path, tvs5);
  fan_test_daemon_handle_t *h4 = fan_test_daemon_create(state_path, 1);
  fan_test_daemon_boot(h4);
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "floor boot manual before unlink");
  unlink(state_path);
  fan_test_daemon_thermal_tick(h4);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1),
        "deleted state releases floor fans to auto");
  fan_test_daemon_destroy(h4);

  puts("THERMAL_EDGE_OK");
  return 0;
}

static int run_thermal_auto_boost(const char *state_path) {
  bind_fake_smc();
  g_test_read_pm_bool = fake_read_pm_bool;
  g_pm_clamshell = 0;
  g_pm_causes_sleep = 0;
  g_pm_full_wake = 1;
  g_pm_user_active = 1;

  fake_reset();
  fake_set_u8("FNum", 2);
  fake_set_u8("Ftst", 0);
  fake_set_u8("F0md", 0);
  fake_set_u8("F1md", 0);
  fake_set_flt("F0Mn", 1350.0f);
  fake_set_flt("F0Mx", 6250.0f);
  fake_set_flt("F0Tg", 1350.0f);
  fake_set_flt("F1Mn", 1350.0f);
  fake_set_flt("F1Mx", 6750.0f);
  fake_set_flt("F1Tg", 1350.0f);
  fake_set_flt("Tp00", 39.0f);

  char err[128] = {0};
  double tg0 = 0.0, tg1 = 0.0;

  /* 1) Persisted auto starts cool (39C <= 45C): stays macOS auto */
  const char *auto_json = "{\"version\":1,\"updatedAt\":\"2026-12-06T00:00:00.000Z\",\"fans\":{"
                          "\"0\":{\"mode\":\"auto\"},\"1\":{\"mode\":\"auto\"}}}\n";
  CHECK(atomic_write_bytes(state_path, auto_json, strlen(auto_json), 0644, err, sizeof(err)),
        "write auto state");
  struct timeval tvs0[2] = {{2000010000, 0}, {2000010000, 0}};
  utimes(state_path, tvs0);
  fan_test_daemon_handle_t *h = fan_test_daemon_create(state_path, 1);
  fan_test_daemon_boot(h);
  fan_test_daemon_thermal_tick(h);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "auto 39C stays auto");
  CHECK(!fan_test_daemon_thermal(h)->auto_active[0], "auto_active false at 39C");

  /* 2) Heat to 50C (> 45C default): engages active boost above minRpm */
  fake_set_flt("Tp00", 50.0f);
  for (int i = 0; i < 4; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "auto 50C engages manual boost");
  CHECK(fan_test_daemon_thermal(h)->auto_active[0] && fan_test_daemon_thermal(h)->auto_active[1],
        "auto_active true at 50C");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && tg0 > 1350.0, "auto 50C f0 > min");

  /* 3) Linear 45->63C: 54C midpoint hits ~3800 RPM (50%); 63C immediately hits max */
  fake_set_flt("Tp00", 54.0f);
  for (int i = 0; i < 12; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 3800.0) < 80.0,
        "auto 54C f0 ~3800");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && tg1 > tg0, "auto 54C f1 > f0");

  fake_set_flt("Tp00", 63.0f);
  for (int i = 0; i < 18; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 6250.0) < 1.0,
        "auto 63C f0 max");
  CHECK(smc_read_key(1, "F1Tg", &tg1, err, sizeof(err)) && fabs(tg1 - 6750.0) < 1.0,
        "auto 63C f1 max");

  /* 4) Cooldown into hysteresis band (43.5C in (42C, 45C]): stays active at minRpm */
  fake_set_flt("Tp00", 43.5f);
  for (int i = 0; i < 30; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_is_fan_manual(1, 0) && fan_test_daemon_thermal(h)->auto_active[0],
        "auto 43.5C holds hysteresis");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 1350.0) < 1.0,
        "auto 43.5C holds minRpm");

  /* 5) Cooldown below 42C release threshold (41.5C): releases to macOS auto + Ftst=0 */
  fake_set_flt("Tp00", 41.5f);
  for (int i = 0; i < 12; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "auto 41.5C releases to auto");
  CHECK(!fan_test_daemon_thermal(h)->auto_active[0] && !fan_test_daemon_thermal(h)->auto_active[1],
        "auto_active cleared on release");
  CHECK(fake_find("Ftst")->data[0] == 0, "Ftst reset when all auto released");

  /* 6) Custom boostTempC=60: 55C stays auto, 66C boosts, 56C releases */
  const char *custom_json =
      "{\"version\":1,\"updatedAt\":\"2026-12-06T00:01:00.000Z\",\"boostTempC\":60,\"fans\":{"
      "\"0\":{\"mode\":\"auto\"},\"1\":{\"mode\":\"auto\"}}}\n";
  CHECK(atomic_write_bytes(state_path, custom_json, strlen(custom_json), 0644, err, sizeof(err)),
        "write custom boostTempC state");
  struct timeval tvs1[2] = {{2000011000, 0}, {2000011000, 0}};
  utimes(state_path, tvs1);
  fake_set_flt("Tp00", 55.0f);
  for (int i = 0; i < 6; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "custom 60C holds auto at 55C");

  fake_set_flt("Tp00", 66.0f);
  for (int i = 0; i < 6; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "custom 60C boosts at 66C");

  /* Cooldown to 56C (<= 60 - 3 = 57C): custom threshold releases back to macOS auto */
  fake_set_flt("Tp00", 56.0f);
  for (int i = 0; i < 16; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "custom 60C releases at 56C");
  CHECK(!fan_test_daemon_thermal(h)->auto_active[0] && !fan_test_daemon_thermal(h)->auto_active[1],
        "custom 60C clears auto_active at 56C");

  /* 6b) Explicit dual thresholds boostTempC=50, boostFullTempC=70: 60C midpoint, 70C max */
  const char *dual_json =
      "{\"version\":1,\"updatedAt\":\"2026-12-06T00:01:30.000Z\",\"boostTempC\":50,"
      "\"boostFullTempC\":70,\"fans\":{\"0\":{\"mode\":\"auto\"},\"1\":{\"mode\":\"auto\"}}}\n";
  CHECK(atomic_write_bytes(state_path, dual_json, strlen(dual_json), 0644, err, sizeof(err)),
        "write dual boost state");
  struct timeval tvs1b[2] = {{2000011500, 0}, {2000011500, 0}};
  utimes(state_path, tvs1b);
  fake_set_flt("Tp00", 60.0f);
  for (int i = 0; i < 12; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_is_fan_manual(1, 0) && smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) &&
            fabs(tg0 - 3800.0) < 80.0,
        "dual 50..70 at 60C hits ~3800");
  fake_set_flt("Tp00", 70.0f);
  for (int i = 0; i < 18; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 6250.0) < 1.0,
        "dual 50..70 at 70C hits max");

  /* 6c) Changing ONLY boostFullTempC on disk (50..70 -> 50..85) alongside direct-fallback SMC
   * target change (> 35 RPM delta) reloads without false detach */
  smc_write_key(1, "F0Tg", 4150.0, err, sizeof(err));
  smc_write_key(1, "F1Tg", 4436.0, err, sizeof(err));
  const char *wider_json =
      "{\"version\":1,\"updatedAt\":\"2026-12-06T00:01:45.000Z\",\"boostTempC\":50,"
      "\"boostFullTempC\":85,\"fans\":{\"0\":{\"mode\":\"auto\"},\"1\":{\"mode\":\"auto\"}}}\n";
  CHECK(atomic_write_bytes(state_path, wider_json, strlen(wider_json), 0644, err, sizeof(err)),
        "write wider boostFullTempC state");
  struct timeval tvs1w[2] = {{2000011600, 0}, {2000011600, 0}};
  utimes(state_path, tvs1w);
  fake_set_flt("Tp00", 60.0f);
  for (int i = 0; i < 18; i++)
    fan_test_daemon_thermal_tick(h);
  /* 60C on 50..85 linear curve: ratio = 10/35 = 0.2857 -> F0 = 1350 + 0.2857*4900 = ~2750 */
  CHECK(!fan_test_daemon_thermal(h)->detached[0] && !fan_test_daemon_thermal(h)->detached[1],
        "changing only boostFullTempC does not detach");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && fabs(tg0 - 2750.0) < 80.0,
        "wider 50..85 at 60C drops to ~2750");

  /* Restore legacy custom boostTempC=60 before scenario 7 (--once detach test) */
  CHECK(atomic_write_bytes(state_path, custom_json, strlen(custom_json), 0644, err, sizeof(err)),
        "restore custom 60C state");
  struct timeval tvs1c[2] = {{2000011700, 0}, {2000011700, 0}};
  utimes(state_path, tvs1c);
  fake_set_flt("Tp00", 66.0f);
  for (int i = 0; i < 6; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "custom 60C re-boosts at 66C");

  /* 7) External --once sets Fan 0 back to auto while hot -> detached, stays auto */
  smc_set_fan_mode(1, 0, false, err, sizeof(err));
  fan_test_daemon_thermal_tick(h);
  CHECK(fan_test_daemon_thermal(h)->detached[0], "auto --once detaches f0");
  CHECK(!smc_is_fan_manual(1, 0), "detached f0 stays auto");
  CHECK(smc_is_fan_manual(1, 1), "sibling f1 keeps boosting");

  /* 8) Sensor loss (4 ticks) fail-safe releases active auto fan 1 to auto, recovers when hot */
  fake_del("Tp00");
  for (int i = 0; i < MAX_CONSECUTIVE_TEMP_MISSES; i++)
    fan_test_daemon_thermal_tick(h);
  CHECK(fan_test_daemon_thermal(h)->temp_fail_safe_released, "auto sensor loss fail-safe");
  CHECK(!smc_is_fan_manual(1, 1) && !fan_test_daemon_thermal(h)->auto_active[1],
        "auto sensor loss released f1");

  fake_set_flt("Tp00", 72.0f);
  fan_test_daemon_thermal_tick(h);
  CHECK(!fan_test_daemon_thermal(h)->temp_fail_safe_released, "auto sensor recovery");
  CHECK(smc_is_fan_manual(1, 1) && fan_test_daemon_thermal(h)->auto_active[1],
        "auto recovery re-boosts f1");
  CHECK(!smc_is_fan_manual(1, 0), "detached f0 still respected after recovery");

  /* 9) Corrupt state.json (out-of-range boostTempC OR narrow span) releases active auto fan */
  const char *bad_json = "{\"version\":1,\"boostTempC\":60,\"boostFullTempC\":62,\"fans\":{}}";
  CHECK(atomic_write_bytes(state_path, bad_json, strlen(bad_json), 0644, err, sizeof(err)),
        "write invalid boost span state");
  struct timeval tvs2[2] = {{2000012000, 0}, {2000012000, 0}};
  utimes(state_path, tvs2);
  fan_test_daemon_thermal_tick(h);
  CHECK(!smc_is_fan_manual(1, 1) && !fan_test_daemon_thermal(h)->auto_active[1],
        "corrupt boost span releases active auto fan");
  fan_test_daemon_destroy(h);

  /* 10) Hot boot (80C) with persisted auto immediately boosts on boot */
  CHECK(atomic_write_bytes(state_path, auto_json, strlen(auto_json), 0644, err, sizeof(err)),
        "rewrite auto state for hot boot");
  struct timeval tvs3[2] = {{2000013000, 0}, {2000013000, 0}};
  utimes(state_path, tvs3);
  fake_set_flt("Tp00", 80.0f);
  fan_test_daemon_handle_t *h_hot = fan_test_daemon_create(state_path, 1);
  fan_test_daemon_boot(h_hot);
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1), "hot boot auto immediately boosts");
  CHECK(fan_test_daemon_thermal(h_hot)->auto_active[0], "hot boot sets auto_active");
  CHECK(smc_read_key(1, "F0Tg", &tg0, err, sizeof(err)) && tg0 > 4000.0, "hot boot f0 > 4000");

  /* 11) B1 regression: direct-fallback disk boostTempC + SMC change while hot must NOT detach */
  smc_set_fan_mode(1, 0, false, err, sizeof(err));
  smc_set_fan_mode(1, 1, false, err, sizeof(err));
  const char *raised_json =
      "{\"version\":1,\"updatedAt\":\"2026-12-06T00:02:00.000Z\",\"boostTempC\":85,\"fans\":{"
      "\"0\":{\"mode\":\"auto\"},\"1\":{\"mode\":\"auto\"}}}\n";
  CHECK(atomic_write_bytes(state_path, raised_json, strlen(raised_json), 0644, err, sizeof(err)),
        "write raised boostTempC state");
  struct timeval tvs4[2] = {{2000014000, 0}, {2000014000, 0}};
  utimes(state_path, tvs4);
  fan_test_daemon_thermal_tick(h_hot);
  CHECK(!fan_test_daemon_thermal(h_hot)->detached[0] &&
            !fan_test_daemon_thermal(h_hot)->detached[1],
        "disk boostTempC reload does not falsely detach");
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "raised 85C stays auto at 80C");
  /* Lowering boostTempC back to 45C on disk re-engages active boost (proving not detached) */
  CHECK(atomic_write_bytes(state_path, auto_json, strlen(auto_json), 0644, err, sizeof(err)),
        "restore 45C auto state");
  struct timeval tvs5[2] = {{2000015000, 0}, {2000015000, 0}};
  utimes(state_path, tvs5);
  fan_test_daemon_thermal_tick(h_hot);
  CHECK(!fan_test_daemon_thermal(h_hot)->detached[0] && smc_is_fan_manual(1, 0),
        "re-lowered 45C re-engages boost without false detach");
  fan_test_daemon_destroy(h_hot);

  puts("THERMAL_AUTO_BOOST_OK");
  return 0;
}

static int run_bind_guard(const char *regular_path, const char *symlink_path) {
  thermal_state_t ts;
  thermal_state_init(&ts);
  pthread_mutex_t lk = PTHREAD_MUTEX_INITIALIZER;
  atomic_bool stop = false;
  ipc_server_t srv;
  char err[256] = {0};

  CHECK(!ipc_server_start(&srv, regular_path, "/tmp/unused.json", &ts, &lk, &stop, NULL, NULL, err,
                          sizeof(err)),
        "refuse regular file");
  CHECK(strstr(err, "Refusing") != NULL, "regular file err contains Refusing");
  err[0] = '\0';
  CHECK(!ipc_server_start(&srv, symlink_path, "/tmp/unused.json", &ts, &lk, &stop, NULL, NULL, err,
                          sizeof(err)),
        "refuse symlink");
  CHECK(strstr(err, "Refusing") != NULL, "symlink err contains Refusing");

  pthread_mutex_destroy(&lk);
  puts("GUARD_OK");
  return 0;
}

static int run_dir_guard(const char *mid_symlink_subpath, const char *leaf_symlink_path,
                         const char *ok_dir) {
  char err[256] = {0};
  CHECK(!ensure_dir_secure(mid_symlink_subpath, 0755, err, sizeof(err)),
        "refuse intermediate symlink");
  CHECK(strstr(err, "Refusing") != NULL, "mid symlink err contains Refusing");
  err[0] = '\0';
  CHECK(!ensure_dir_secure(leaf_symlink_path, 0755, err, sizeof(err)), "refuse leaf symlink");
  CHECK(strstr(err, "Refusing") != NULL, "leaf symlink err contains Refusing");
  err[0] = '\0';
  CHECK(ensure_dir_secure(ok_dir, 0755, err, sizeof(err)), "allow normal nested directory");
  puts("DIR_GUARD_OK");
  return 0;
}

typedef struct {
  const char *trace_path;
  thermal_state_t *thermal;
} trace_ctx_t;

static atomic_bool g_mock_stop = false;
static void on_mock_sig(int sig) {
  (void)sig;
  atomic_store(&g_mock_stop, true);
}

static void write_mock_trace(void *ud) {
  trace_ctx_t *tc = (trace_ctx_t *)ud;
  double tg0 = 0.0, tg1 = 0.0;
  smc_read_key_opt(1, "F0Tg", &tg0);
  smc_read_key_opt(1, "F1Tg", &tg1);
  strbuf_t sb;
  sb_init(&sb);
  sb_appendf(&sb, "{\"writes\":%d,\"detached\":[", g_fake.write_count);
  bool first = true;
  for (int i = 0; i < SMC_MAX_FANS; i++) {
    if (!tc->thermal->detached[i]) continue;
    if (!first) sb_append_char(&sb, ',');
    first = false;
    sb_appendf(&sb, "%d", i);
  }
  sb_appendf(&sb,
             "],\"fans\":{\"0\":{\"mode\":\"%s\",\"target\":%.1f},\"1\":{\"mode\":\"%s\","
             "\"target\":%.1f}}}\n",
             smc_is_fan_manual(1, 0) ? "manual" : "auto", tg0,
             smc_is_fan_manual(1, 1) ? "manual" : "auto", tg1);
  (void)atomic_write_bytes(tc->trace_path, sb.data, sb.len, 0644, NULL, 0);
  sb_free(&sb);
}

static int run_mock_ipc(const char *sock_path, const char *state_path, const char *trace_path,
                        bool reject_peer) {
  signal(SIGPIPE, SIG_IGN);
  signal(SIGTERM, on_mock_sig);
  signal(SIGINT, on_mock_sig);

  bind_fake_smc();
  fake_reset();
  g_fake.mirror_tg_to_ac = true;
  fake_set_u8("FNum", 2);
  fake_set_u8("Ftst", 0);
  fake_set_u8("F0Md", 0);
  fake_set_u8("F1Md", 0);
  fake_set_flt("F0Mn", 1350.0f);
  fake_set_flt("F0Mx", 6250.0f);
  fake_set_flt("F0Ac", 1350.0f);
  fake_set_flt("F0Tg", 1350.0f);
  fake_set_flt("F1Mn", 1350.0f);
  fake_set_flt("F1Mx", 6750.0f);
  fake_set_flt("F1Ac", 1350.0f);
  fake_set_flt("F1Tg", 1350.0f);
  const char *env_temp = getenv("FAN_MOCK_IPC_TEMP_C");
  float mock_temp = 38.4f;
  if (env_temp != NULL && env_temp[0] != '\0') {
    float parsed_t = strtof(env_temp, NULL);
    if (isfinite(parsed_t) && parsed_t > 0.0f && parsed_t <= 125.0f) {
      mock_temp = parsed_t;
    }
  }
  fake_set_flt("Tp01", mock_temp);

  thermal_state_t ts;
  thermal_state_init(&ts);
  pthread_mutex_t lk = PTHREAD_MUTEX_INITIALIZER;
  trace_ctx_t tc = {trace_path, &ts};
  g_test_ipc_reject_peer = reject_peer;
  g_test_ipc_on_dispatch = write_mock_trace;
  g_test_ipc_on_dispatch_ud = &tc;
  write_mock_trace(&tc);

  ipc_server_t srv;
  char err[256] = {0};
  if (!ipc_server_start(&srv, sock_path, state_path, &ts, &lk, &g_mock_stop, NULL, NULL, err,
                        sizeof(err))) {
    fprintf(stderr, "mock-ipc start failed: %s\n", err);
    return 1;
  }
  while (!atomic_load(&g_mock_stop)) {
    fan_sleep_sec(0.05);
  }
  ipc_server_stop(&srv);
  pthread_mutex_destroy(&lk);
  return 0;
}

static int run_raw_client(const char *sock_path, const char *payload) {
  signal(SIGPIPE, SIG_IGN);
  int fd = socket(AF_UNIX, SOCK_STREAM, 0);
  if (fd < 0) return 1;
  int nosig = 1;
  (void)setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &nosig, sizeof(nosig));
  struct timeval tv = {3, 0};
  (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
  (void)setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
  struct sockaddr_un addr;
  memset(&addr, 0, sizeof(addr));
  addr.sun_family = AF_UNIX;
  snprintf(addr.sun_path, sizeof(addr.sun_path), "%s", sock_path);
  if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
    fprintf(stderr, "connect failed: %s\n", strerror(errno));
    close(fd);
    return 1;
  }
  if (strcmp(payload, "__EMPTY__") != 0) {
    size_t len = strlen(payload);
    size_t off = 0;
    while (off < len) {
      ssize_t n = send(fd, payload + off, len - off, 0);
      if (n <= 0) break;
      off += (size_t)n;
    }
  }
  (void)shutdown(fd, SHUT_WR);
  char buf[65536];
  size_t total = 0;
  while (total < sizeof(buf) - 1) {
    ssize_t n = recv(fd, buf + total, sizeof(buf) - 1 - total, 0);
    if (n <= 0) break;
    total += (size_t)n;
  }
  close(fd);
  buf[total] = '\0';
  fwrite(buf, 1, total, stdout);
  return 0;
}

static int run_hardening_guards(const char *work_dir) {
  /* 1) idx=10 uses single hex digit FourCC ("FAmd", "FAMn", "FAMx") without 5-byte key collision */
  bind_fake_smc();
  fake_reset();
  fake_set_u8("FNum", 11);
  fake_set_u8("FAmd", 1);
  fake_set_flt("FAMn", 1200.0f);
  fake_set_flt("FAMx", 5000.0f);
  fake_set_flt("FAAc", 2000.0f);
  fake_set_flt("FATg", 2000.0f);
  CHECK(smc_read_fan_count(1) == 11, "11 fan count bounded by SMC_MAX_FANS");
  char err[256] = {0};
  smc_fan_snapshot_t snap10;
  CHECK(smc_read_fan_snapshot(1, 10, &snap10, err, sizeof(err)) &&
            fabs(snap10.min_rpm - 1200.0) < 1.0 && fabs(snap10.max_rpm - 5000.0) < 1.0,
        "idx=10 snapshot distinguishes FAMn and FAMx");
  CHECK(smc_set_fan_mode(1, 10, false, err, sizeof(err)), "set idx=10 auto succeeds");

  /* 1b) Reject non-finite SMC float and NUL byte in JSON string */
  fake_set_flt("F0Ac", NAN);
  double bad_flt = 0.0;
  CHECK(!smc_read_key(1, "F0Ac", &bad_flt, err, sizeof(err)), "reject NaN SMC float");
  char jerr[128] = {0};
  CHECK(json_parse("{\"a\":\"x\\u0000y\"}", 16, jerr, sizeof(jerr)) == NULL,
        "reject \\u0000 in JSON string");

  /* 2) Partial multi-fan hardware rollback via smc_apply_writes failure in ipc.c */
  fake_reset();
  g_fake.mirror_tg_to_ac = true;
  fake_set_u8("FNum", 2);
  fake_set_u8("F0Md", 1);
  fake_set_u8("F1Md", 0);
  fake_set_flt("F0Mn", 1350.0f);
  fake_set_flt("F0Mx", 6250.0f);
  fake_set_flt("F0Ac", 2200.0f);
  fake_set_flt("F0Tg", 2200.0f);
  fake_set_flt("F1Mn", 1350.0f);
  fake_set_flt("F1Mx", 6750.0f);
  fake_set_flt("F1Ac", 1350.0f);
  fake_set_flt("F1Tg", 1350.0f);
  fake_set_flt("Tp01", 55.0f);

  char sock_path[4096], state_path[4096];
  snprintf(sock_path, sizeof(sock_path), "%s/h.sock", work_dir);
  snprintf(state_path, sizeof(state_path), "%s/state.json", work_dir);
  thermal_state_t ts;
  thermal_state_init(&ts);
  pthread_mutex_t lk = PTHREAD_MUTEX_INITIALIZER;
  atomic_bool stop = false;
  atomic_bool suspended = false;
  atomic_bool sleeping = false;
  ipc_server_t srv;
  CHECK(ipc_server_start(&srv, sock_path, state_path, &ts, &lk, &stop, &suspended, &sleeping, err,
                         sizeof(err)),
        "start harden ipc");
  g_fake.fail_write_key = "F1Tg";
  int c_rc = cmd_ipc_client(sock_path,
                            "{\"v\":1,\"op\":\"mutate\",\"persist\":false,\"reattach\":false,"
                            "\"requests\":[{\"fanIndex\":0,\"kind\":\"manual\",\"targetRpm\":4000},"
                            "{\"fanIndex\":1,\"kind\":\"manual\",\"targetRpm\":4000}]}",
                            2000.0, false);
  CHECK(c_rc == 0, "ipc client exits 0 with structured error");
  g_fake.fail_write_key = NULL;
  CHECK(g_fake.write_count >= 4, "fan 0 wrote and rolled back via smc_apply_writes");
  CHECK(smc_is_fan_manual(1, 0), "fan 0 remains manual");
  CHECK(!smc_is_fan_manual(1, 1), "fan 1 rolled back to auto");
  double tg0 = 0.0;
  CHECK(smc_read_key_opt(1, "F0Tg", &tg0) && fabs(tg0 - 2200.0) < 1.0,
        "fan 0 F0Tg rolled back to 2200");

  /* 2b) While daemon is suspended, manual IPC mutate must be refused with zero SMC writes */
  int writes_before_susp = g_fake.write_count;
  atomic_store(&suspended, true);
  int s_rc =
      cmd_ipc_client(sock_path,
                     "{\"v\":1,\"op\":\"mutate\",\"persist\":false,\"reattach\":false,"
                     "\"requests\":[{\"fanIndex\":0,\"kind\":\"manual\",\"targetRpm\":4500}]}",
                     2000.0, false);
  CHECK(s_rc == 0, "suspended manual ipc returns structured error");
  CHECK(g_fake.write_count == writes_before_susp,
        "suspended daemon performs zero SMC writes on manual IPC mutate");
  atomic_store(&suspended, false);

  /* 2c) R2-B1 & no-op regression: 4-miss fail-safe followed by single-fan IPC set or pure boost
   * must preserve sibling fail_safe_released and recover without false detach; unchanged floor
   * boost performs zero SMC writes. */
  pthread_mutex_lock(&lk);
  fake_set_flt("Tp01", 40.0f);
  pthread_mutex_unlock(&lk);
  CHECK(cmd_ipc_client(
            sock_path,
            "{\"v\":1,\"op\":\"mutate\",\"persist\":true,\"requests\":["
            "{\"fanIndex\":0,\"kind\":\"manual\",\"targetRpm\":3000},"
            "{\"fanIndex\":1,\"kind\":\"manual\",\"targetRpm\":3000}],"
            "\"updates\":{\"0\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":3000,"
            "\"strategy\":\"floor\"},\"1\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":3000,"
            "\"strategy\":\"floor\"}}}",
            2000.0, false) == 0,
        "seed 2 floor fans for fail-safe ipc test");
  pthread_mutex_lock(&lk);
  fake_del("Tp01");
  for (int i = 0; i < MAX_CONSECUTIVE_TEMP_MISSES; i++) {
    run_thermal_floor_tick(&ts, state_path);
  }
  CHECK(ts.temp_fail_safe_released && ts.fail_safe_released[0] && ts.fail_safe_released[1],
        "4-miss sets per-fan fail_safe_released");
  CHECK(!smc_is_fan_manual(1, 0) && !smc_is_fan_manual(1, 1), "4-miss releases both floor fans");
  fake_set_flt("Tp01", 40.0f);
  pthread_mutex_unlock(&lk);

  /* Single-fan IPC set on Fan 0 before next tick must NOT cause Fan 1 to detach */
  CHECK(cmd_ipc_client(sock_path,
                       "{\"v\":1,\"op\":\"mutate\",\"persist\":true,\"requests\":["
                       "{\"fanIndex\":0,\"kind\":\"manual\",\"targetRpm\":3500}],"
                       "\"updates\":{\"0\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":3500,"
                       "\"strategy\":\"floor\"}}}",
                       2000.0, false) == 0,
        "single-fan ipc set during fail-safe recovery");
  pthread_mutex_lock(&lk);
  CHECK(!ts.fail_safe_released[0] && ts.fail_safe_released[1],
        "only written fan clears fail_safe_released");
  run_thermal_floor_tick(&ts, state_path);
  CHECK(!ts.detached[1] && !ts.fail_safe_released[1] && smc_is_fan_manual(1, 1),
        "sibling floor fan recovers on next tick without false detach");
  double tg1 = 0.0;
  CHECK(smc_read_key_opt(1, "F1Tg", &tg1) && fabs(tg1 - 3000.0) < 1.0,
        "sibling floor fan restores 3000 RPM");

  /* Trigger 4-miss again, restore sensor, then pure fan boost 55 recovers both floor fans */
  fake_del("Tp01");
  for (int i = 0; i < MAX_CONSECUTIVE_TEMP_MISSES; i++) {
    run_thermal_floor_tick(&ts, state_path);
  }
  CHECK(ts.fail_safe_released[0] && ts.fail_safe_released[1], "second 4-miss fail-safe");
  fake_set_flt("Tp01", 40.0f);
  pthread_mutex_unlock(&lk);
  CHECK(cmd_ipc_client(sock_path,
                       "{\"v\":1,\"op\":\"mutate\",\"persist\":true,\"requests\":[],"
                       "\"boostTempC\":55}",
                       2000.0, false) == 0,
        "pure boost ipc during fail-safe recovery");
  pthread_mutex_lock(&lk);
  CHECK(smc_is_fan_manual(1, 0) && smc_is_fan_manual(1, 1),
        "pure boost ipc immediately restores fail-safe floor fans");
  run_thermal_floor_tick(&ts, state_path);
  CHECK(!ts.detached[0] && !ts.detached[1], "no false detach after pure boost recovery");
  int writes_before_noop = g_fake.write_count;
  pthread_mutex_unlock(&lk);

  /* Cool floor fans already at desired RPM -> changing boostTempC to 58 (valid <= 63-5)
   * persists 58 on disk and performs zero SMC writes */
  CHECK(cmd_ipc_client(sock_path,
                       "{\"v\":1,\"op\":\"mutate\",\"persist\":true,\"requests\":[],"
                       "\"boostTempC\":58}",
                       2000.0, false) == 0,
        "no-op boost ipc succeeds");
  pthread_mutex_lock(&lk);
  CHECK(g_fake.write_count == writes_before_noop,
        "unchanged cool floor boost performs zero SMC writes");
  fan_persisted_state_t noop_st;
  bool noop_exists = false;
  CHECK(read_and_validate_state(state_path, &noop_st, &noop_exists, NULL, 0, NULL, 0) &&
            noop_exists && noop_st.has_boost_temp_c && fabs(noop_st.boost_temp_c - 58.0) < 1e-6,
        "no-op boost ipc actually persisted boostTempC=58");
  pthread_mutex_unlock(&lk);

  ipc_server_stop(&srv);
  pthread_mutex_destroy(&lk);

  /* 3) Ancestor symlink check on read_and_validate_state & cmd_ipc_client */
  char real_dir[4096], sym_parent[4096], deep_state[4096], deep_sock[4096];
  snprintf(real_dir, sizeof(real_dir), "%s/real-anc", work_dir);
  snprintf(sym_parent, sizeof(sym_parent), "%s/sym-anc", work_dir);
  mkdir(real_dir, 0755);
  char sub_dir[4096];
  snprintf(sub_dir, sizeof(sub_dir), "%s/sub", real_dir);
  mkdir(sub_dir, 0755);
  symlink(real_dir, sym_parent);
  snprintf(deep_state, sizeof(deep_state), "%s/sub/state.json", sym_parent);
  snprintf(deep_sock, sizeof(deep_sock), "%s/sub/fan.sock", sym_parent);
  fan_persisted_state_t pst;
  bool exists = false;
  char ecode[64] = {0}, emsg[256] = {0};
  CHECK(
      !read_and_validate_state(deep_state, &pst, &exists, ecode, sizeof(ecode), emsg, sizeof(emsg)),
      "reject ancestor symlink in state");
  CHECK(strcmp(ecode, "STATE_CORRUPT") == 0, "ancestor symlink state code STATE_CORRUPT");
  CHECK(cmd_ipc_client(deep_sock, "{\"v\":1,\"op\":\"ping\"}", 500.0, false) == 0,
        "ancestor symlink ipc returns structured error");

  /* 3b) FIFO state path must fail immediately via O_NONBLOCK without hanging */
  char fifo_state[4096];
  snprintf(fifo_state, sizeof(fifo_state), "%s/state.fifo", work_dir);
  CHECK(mkfifo(fifo_state, 0600) == 0, "create state fifo");
  ecode[0] = '\0';
  emsg[0] = '\0';
  CHECK(
      !read_and_validate_state(fifo_state, &pst, &exists, ecode, sizeof(ecode), emsg, sizeof(emsg)),
      "reject fifo state without blocking");
  CHECK(strcmp(ecode, "STATE_CORRUPT") == 0, "fifo state code STATE_CORRUPT");
  unlink(fifo_state);

  /* 4) cmd_install_daemon rollback preserves fan-daemon.py & prior files on launchctl failure */
  char sup_dir[4096], helper_dst[4096], plist_dst[4096], legacy_py[4096], bad_lc[4096], ok_lc[4096];
  snprintf(sup_dir, sizeof(sup_dir), "%s/sup", work_dir);
  mkdir(sup_dir, 0755);
  snprintf(helper_dst, sizeof(helper_dst), "%s/fan-helper", sup_dir);
  snprintf(plist_dst, sizeof(plist_dst), "%s/com.iyowei.fan.plist", sup_dir);
  snprintf(legacy_py, sizeof(legacy_py), "%s/fan-daemon.py", sup_dir);
  snprintf(bad_lc, sizeof(bad_lc), "%s/bad-launchctl.sh", work_dir);
  snprintf(ok_lc, sizeof(ok_lc), "%s/ok-launchctl.sh", work_dir);
  CHECK(atomic_write_bytes(helper_dst, "OLD_HELPER", 10, 0555, err, sizeof(err)),
        "seed old helper");
  CHECK(atomic_write_bytes(plist_dst, "OLD_PLIST", 9, 0644, err, sizeof(err)), "seed old plist");
  CHECK(atomic_write_bytes(legacy_py, "OLD_PY", 6, 0644, err, sizeof(err)), "seed legacy py");
  char lc_log[4096], retry_cnt[4096], retry_lc[4096];
  snprintf(lc_log, sizeof(lc_log), "%s/launchctl.log", work_dir);
  snprintf(retry_cnt, sizeof(retry_cnt), "%s/retry.cnt", work_dir);
  snprintf(retry_lc, sizeof(retry_lc), "%s/retry-launchctl.sh", work_dir);
  char bad_sh[1024];
  snprintf(bad_sh, sizeof(bad_sh),
           "#!/bin/sh\nif [ \"$1\" = \"print\" ]; then exit 113; fi\nprintf '%%s\\n' \"$1\" >> "
           "'%s'\nif [ \"$1\" = \"bootstrap\" ]; then\n  if grep -q 'NEW_PLIST' \"$3\" "
           "2>/dev/null; then exit 42; fi\nfi\nexit 0\n",
           lc_log);
  char retry_sh[1024];
  snprintf(retry_sh, sizeof(retry_sh),
           "#!/bin/sh\nif [ \"$1\" = \"print\" ]; then exit 113; fi\nif [ \"$1\" = \"bootstrap\" "
           "]; then\n  c=0; [ -f '%s' ] && c=$(cat '%s')\n  c=$((c + 1)); printf '%%s' \"$c\" > "
           "'%s'\n  if [ \"$c\" -lt 3 ]; then echo 'Bootstrap failed: 5: Input/output error' >&2; "
           "exit 5; fi\nfi\nexit 0\n",
           retry_cnt, retry_cnt, retry_cnt);
  const char *ok_sh = "#!/bin/sh\nif [ \"$1\" = \"print\" ]; then exit 113; fi\nexit 0\n";
  CHECK(atomic_write_bytes(bad_lc, bad_sh, strlen(bad_sh), 0755, err, sizeof(err)),
        "write bad launchctl");
  CHECK(atomic_write_bytes(retry_lc, retry_sh, strlen(retry_sh), 0755, err, sizeof(err)),
        "write retry launchctl");
  CHECK(atomic_write_bytes(ok_lc, ok_sh, strlen(ok_sh), 0755, err, sizeof(err)),
        "write ok launchctl");

  CHECK(cmd_install_daemon(plist_dst, "NEW_PLIST", helper_dst, "com.iyowei.fan", bad_lc) != 0,
        "install fails when bootstrap fails");
  FILE *f_log = fopen(lc_log, "rb");
  CHECK(f_log != NULL, "launchctl log exists");
  if (f_log) {
    char lbuf[256] = {0};
    size_t ln = fread(lbuf, 1, sizeof(lbuf) - 1, f_log);
    fclose(f_log);
    CHECK(ln > 0 && strstr(lbuf, "bootout\nenable\nbootstrap\nenable\nbootstrap\n") != NULL,
          "rollback re-bootstraps restored previous plist");
  }
  FILE *f_py = fopen(legacy_py, "rb");
  CHECK(f_py != NULL, "fan-daemon.py preserved on bootstrap failure");
  if (f_py) fclose(f_py);
  char pbuf[32] = {0};
  FILE *f_pl = fopen(plist_dst, "rb");
  CHECK(f_pl != NULL, "old plist restored");
  if (f_pl) {
    size_t pn = fread(pbuf, 1, sizeof(pbuf) - 1, f_pl);
    fclose(f_pl);
    CHECK(pn == 9 && strcmp(pbuf, "OLD_PLIST") == 0, "old plist contents preserved");
  }

  /* 4b) Transient EIO (5) during launchd bootout teardown retries and succeeds transparently */
  CHECK(cmd_install_daemon(plist_dst, "NEW_PLIST", helper_dst, "com.iyowei.fan", retry_lc) == 0,
        "install retries transient bootstrap EIO 5 and succeeds");
  struct stat st_py;
  CHECK(lstat(legacy_py, &st_py) != 0 && errno == ENOENT,
        "fan-daemon.py deleted after retried bootstrap succeeds");

  /* Re-seed legacy_py and verify direct ok_lc path as well */
  CHECK(atomic_write_bytes(legacy_py, "OLD_PY", 6, 0644, err, sizeof(err)), "re-seed legacy py");
  CHECK(cmd_install_daemon(plist_dst, "NEW_PLIST", helper_dst, "com.iyowei.fan", ok_lc) == 0,
        "install succeeds when bootstrap succeeds");
  CHECK(lstat(legacy_py, &st_py) != 0 && errno == ENOENT,
        "fan-daemon.py deleted after bootstrap succeeds");

  /* 5) state.json invalid fan key/entry & unbounded RPM must fail cleanly without UAF or inf */
  char bad_key_path[4096], bad_rpm_path[4096], ec[64] = {0}, em[256] = {0};
  snprintf(bad_key_path, sizeof(bad_key_path), "%s/bad-key-state.json", work_dir);
  snprintf(bad_rpm_path, sizeof(bad_rpm_path), "%s/bad-rpm-state.json", work_dir);
  const char *bad_key_json = "{\"version\":1,\"fans\":{\"bad\":{}}}";
  const char *bad_rpm_json =
      "{\"version\":1,\"fans\":{\"0\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":1e307}}}";
  CHECK(
      atomic_write_bytes(bad_key_path, bad_key_json, strlen(bad_key_json), 0644, err, sizeof(err)),
      "write bad-key state");
  CHECK(
      atomic_write_bytes(bad_rpm_path, bad_rpm_json, strlen(bad_rpm_json), 0644, err, sizeof(err)),
      "write bad-rpm state");
  fan_persisted_state_t parsed_st;
  bool parsed_exists = false;
  CHECK(!read_and_validate_state(bad_key_path, &parsed_st, &parsed_exists, ec, sizeof(ec), em,
                                 sizeof(em)),
        "bad fan key rejected cleanly");
  CHECK(strcmp(ec, "STATE_CORRUPT") == 0 && strstr(em, "bad") != NULL,
        "bad fan key reports key name safely without UAF");
  ec[0] = '\0';
  em[0] = '\0';
  CHECK(!read_and_validate_state(bad_rpm_path, &parsed_st, &parsed_exists, ec, sizeof(ec), em,
                                 sizeof(em)),
        "unbounded 1e307 RPM rejected cleanly");
  CHECK(strcmp(ec, "STATE_CORRUPT") == 0, "unbounded RPM reports STATE_CORRUPT");

  /* 5b) M1 regression: failed read_and_validate_state leaves out strictly zeroed (no partial leak)
   */
  char partial_path[4096];
  snprintf(partial_path, sizeof(partial_path), "%s/partial-corrupt.json", work_dir);
  const char *partial_json =
      "{\"version\":1,\"boostTempC\":55,\"fans\":{\"0\":{\"mode\":\"auto\"},\"bad\":{}}}";
  CHECK(
      atomic_write_bytes(partial_path, partial_json, strlen(partial_json), 0644, err, sizeof(err)),
      "write partial corrupt state");
  parsed_st.has_boost_temp_c = true;
  parsed_st.boost_temp_c = 77.0;
  parsed_st.present[0] = true;
  ec[0] = '\0';
  em[0] = '\0';
  CHECK(!read_and_validate_state(partial_path, &parsed_st, &parsed_exists, ec, sizeof(ec), em,
                                 sizeof(em)),
        "partial corrupt state rejected");
  CHECK(!parsed_st.has_boost_temp_c && !parsed_st.present[0],
        "failed read_and_validate_state zeroes out without partial leak");

  puts("HARDENING_OK");
  return 0;
}

int main(int argc, char **argv) {
  if (argc < 2) return 2;
  const char *cmd = argv[1];
  if (strcmp(cmd, "smc-matrix") == 0) return run_smc_matrix();
  if (strcmp(cmd, "power-state-machine") == 0 && argc == 3) return run_power_state_machine(argv[2]);
  if (strcmp(cmd, "thermal-floor") == 0 && argc == 3) return run_thermal_floor(argv[2]);
  if (strcmp(cmd, "thermal-edge") == 0 && argc == 3) return run_thermal_edge(argv[2]);
  if (strcmp(cmd, "thermal-auto-boost") == 0 && argc == 3) return run_thermal_auto_boost(argv[2]);
  if (strcmp(cmd, "bind-guard") == 0 && argc == 4) return run_bind_guard(argv[2], argv[3]);
  if (strcmp(cmd, "dir-guard") == 0 && argc == 5) return run_dir_guard(argv[2], argv[3], argv[4]);
  if (strcmp(cmd, "mock-ipc") == 0 && argc >= 5) {
    return run_mock_ipc(argv[2], argv[3], argv[4], argc >= 6 && strcmp(argv[5], "1") == 0);
  }
  if (strcmp(cmd, "raw-client") == 0 && argc == 4) return run_raw_client(argv[2], argv[3]);
  if (strcmp(cmd, "hardening-guards") == 0 && argc == 3) return run_hardening_guards(argv[2]);
  fprintf(stderr, "Unknown harness command: %s\n", cmd);
  return 2;
}
