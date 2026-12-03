#include "smc.h"

#include <CoreFoundation/CoreFoundation.h>
#include <dlfcn.h>
#include <math.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define K_SMC_HANDLE_YIELD 2u
#ifndef FAN_TEST_BUILD
#define K_SMC_READ_KEY 5u
#define K_SMC_WRITE_KEY 6u
#define K_SMC_GET_KEY_FROM_INDEX 8u
#define K_SMC_GET_KEY_INFO 9u
#define K_SMC_KEY_NOT_FOUND 132u
#endif

#ifdef FAN_TEST_BUILD
fan_test_smc_open_fn g_test_smc_open = NULL;
fan_test_smc_close_fn g_test_smc_close = NULL;
fan_test_smc_call_raw_fn g_test_smc_call_raw = NULL;
double g_test_mode_stabilize_sec = 0.05;
double g_test_direct_window_sec = 1.5;
#define SMC_MODE_STABILIZE_SEC g_test_mode_stabilize_sec
#define SMC_DIRECT_MODE_WINDOW_SEC g_test_direct_window_sec
#else
#define SMC_MODE_STABILIZE_SEC 0.05
#define SMC_DIRECT_MODE_WINDOW_SEC 1.5
#endif
#define SMC_FTST_PROBE_WINDOW_SEC 0.3

#define K_IOHID_EVENT_TYPE_TEMP 15
#define K_IOHID_TEMP_LEVEL_FIELD 983040u

#ifndef FAN_TEST_BUILD
typedef struct {
  uint8_t major;
  uint8_t minor;
  uint8_t build;
  uint8_t reserved;
  uint16_t release;
} smc_vers_t;

typedef struct {
  uint16_t version;
  uint16_t length;
  uint32_t cpu_p_limit;
  uint32_t gpu_p_limit;
  uint32_t mem_p_limit;
} smc_plimit_t;

typedef struct {
  uint32_t data_size;
  uint32_t data_type;
  uint8_t data_attributes;
} smc_key_info_t;

typedef struct {
  uint32_t key;
  smc_vers_t vers;
  smc_plimit_t p_limit_data;
  smc_key_info_t key_info;
  uint8_t result;
  uint8_t status;
  uint8_t data8;
  uint32_t data32;
  uint8_t bytes[32];
} smc_key_data_t;
#endif

_Static_assert(sizeof(smc_key_data_t) == 80, "AppleSMC SMCKeyData must be 80 bytes");
_Static_assert(offsetof(smc_key_data_t, p_limit_data) == 12, "pLimitData offset must be 12");
_Static_assert(offsetof(smc_key_data_t, key_info) == 28, "keyInfo offset must be 28");
_Static_assert(offsetof(smc_key_data_t, result) == 40, "result offset must be 40");
_Static_assert(offsetof(smc_key_data_t, data32) == 44, "data32 offset must be 44");
_Static_assert(offsetof(smc_key_data_t, bytes) == 48, "bytes offset must be 48");

static const char *const SMC_DIE_TEMP_KEYS[] = {
    "Tp00", "Tp01", "Tp04", "Tp05", "Tp08", "Tp09", "Tp0C", "Tp0D", "Te00", "Te04", "Te05", "Tg00",
    "Tg04", "Tg05", "Tg08", "Tg0C", "Tg0D", "TC0D", "TC0E", "TC0F", "TC0P", "TC1C", "TG0D", "TG0P",
};
#define SMC_DIE_TEMP_KEY_COUNT (sizeof(SMC_DIE_TEMP_KEYS) / sizeof(SMC_DIE_TEMP_KEYS[0]))

static const char *const HID_DIE_TOKENS[] = {
    "tdie", "pacc", "eacc", "gpu mtr", "soc mtr",
};

double fan_monotonic_sec(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}

void fan_sleep_sec(double sec) {
  if (sec <= 0.0) return;
  struct timespec req;
  req.tv_sec = (time_t)sec;
  req.tv_nsec = (long)((sec - (double)req.tv_sec) * 1e9);
  if (req.tv_nsec < 0) req.tv_nsec = 0;
  if (req.tv_nsec >= 1000000000L) req.tv_nsec = 999999999L;
  nanosleep(&req, NULL);
}

uint32_t smc_fourcc(const char *k) {
  return ((uint32_t)(uint8_t)k[0] << 24) | ((uint32_t)(uint8_t)k[1] << 16) |
         ((uint32_t)(uint8_t)k[2] << 8) | ((uint32_t)(uint8_t)k[3]);
}

void smc_unfourcc(uint32_t v, char out[5]) {
  out[0] = (char)((v >> 24) & 0xFFu);
  out[1] = (char)((v >> 16) & 0xFFu);
  out[2] = (char)((v >> 8) & 0xFFu);
  out[3] = (char)(v & 0xFFu);
  out[4] = '\0';
}

int smc_open(io_connect_t *out_conn, char *err_buf, size_t err_cap) {
#ifdef FAN_TEST_BUILD
  if (g_test_smc_open != NULL) return g_test_smc_open(out_conn, err_buf, err_cap);
#endif
  CFMutableDictionaryRef matching = IOServiceMatching("AppleSMC");
  if (matching == NULL) {
    if (err_buf != NULL && err_cap > 0)
      snprintf(err_buf, err_cap, "IOServiceMatching(AppleSMC) failed");
    return 2;
  }
  io_service_t svc = IOServiceGetMatchingService(0, matching);
  if (!svc) {
    if (err_buf != NULL && err_cap > 0) snprintf(err_buf, err_cap, "AppleSMC service not found");
    return 2;
  }
  io_connect_t conn = 0;
  kern_return_t kr = IOServiceOpen(svc, mach_task_self(), 0, &conn);
  IOObjectRelease(svc);
  if (kr != KERN_SUCCESS) {
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "IOServiceOpen(AppleSMC) failed: 0x%x", (unsigned)kr);
    }
    return 2;
  }
  *out_conn = conn;
  return 0;
}

void smc_close(io_connect_t conn) {
#ifdef FAN_TEST_BUILD
  if (g_test_smc_close != NULL) {
    g_test_smc_close(conn);
    return;
  }
#endif
  if (conn != 0) IOServiceClose(conn);
}

static bool smc_call_raw(io_connect_t conn, const smc_key_data_t *inp, smc_key_data_t *out,
                         char *err_buf, size_t err_cap) {
#ifdef FAN_TEST_BUILD
  if (g_test_smc_call_raw != NULL) {
    memset(out, 0, sizeof(*out));
    return g_test_smc_call_raw(conn, inp, out, err_buf, err_cap);
  }
#endif
  memset(out, 0, sizeof(*out));
  size_t out_sz = sizeof(*out);
  kern_return_t kr =
      IOConnectCallStructMethod(conn, K_SMC_HANDLE_YIELD, inp, sizeof(*inp), out, &out_sz);
  if (kr != KERN_SUCCESS) {
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "IOConnectCallStructMethod failed: 0x%x", (unsigned)kr);
    }
    return false;
  }
  return true;
}

static bool smc_key_info_opt(io_connect_t conn, const char *k, char dt_out[5], uint32_t *sz_out,
                             char *err_buf, size_t err_cap) {
  smc_key_data_t inp;
  memset(&inp, 0, sizeof(inp));
  inp.key = smc_fourcc(k);
  inp.data8 = K_SMC_GET_KEY_INFO;
  smc_key_data_t out;
  if (!smc_call_raw(conn, &inp, &out, err_buf, err_cap)) return false;
  if (out.result == K_SMC_KEY_NOT_FOUND || out.key_info.data_size == 0 ||
      out.key_info.data_size > 32) {
    return false;
  }
  if (out.result != 0) {
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "SMC error result=%u for key=%s", (unsigned)out.result, k);
    }
    return false;
  }
  smc_unfourcc(out.key_info.data_type, dt_out);
  *sz_out = out.key_info.data_size;
  return true;
}

static const atomic_bool *g_smc_abort_flag = NULL;

void smc_set_abort_flag(const atomic_bool *flag) {
  g_smc_abort_flag = flag;
}

static bool smc_is_aborted(void) {
  return g_smc_abort_flag != NULL && atomic_load(g_smc_abort_flag);
}

static bool decode_smc_bytes(const char *k, const char *dt, uint32_t sz, const uint8_t *raw,
                             double *out_val, char *err_buf, size_t err_cap) {
  if (strcmp(dt, "flt ") == 0 && sz == 4) {
    float f = 0.0f;
    memcpy(&f, raw, 4);
    if (!isfinite(f)) {
      if (err_buf != NULL && err_cap > 0) {
        snprintf(err_buf, err_cap, "Non-finite SMC float value for key=%s", k);
      }
      return false;
    }
    *out_val = (double)f;
    return true;
  }
  if (strcmp(dt, "fpe2") == 0 && sz == 2) {
    uint16_t u = (uint16_t)(((uint16_t)raw[0] << 8) | raw[1]);
    *out_val = (double)u / 4.0;
    return true;
  }
  if (strcmp(dt, "sp78") == 0 && sz == 2) {
    int16_t s = (int16_t)(((uint16_t)raw[0] << 8) | raw[1]);
    *out_val = (double)s / 256.0;
    return true;
  }
  if ((strcmp(dt, "ui8 ") == 0 || strcmp(dt, "flag") == 0) && sz == 1) {
    *out_val = (double)raw[0];
    return true;
  }
  if ((strcmp(dt, "ui16") == 0 || strcmp(dt, "hex_") == 0 || strcmp(dt, "{fds") == 0 ||
       strcmp(dt, "[ui8") == 0) &&
      (sz == 1 || sz == 2)) {
    uint32_t u = (sz == 1) ? raw[0] : (uint32_t)(((uint32_t)raw[0] << 8) | raw[1]);
    *out_val = (double)u;
    return true;
  }
  if (strcmp(dt, "ui32") == 0 && sz == 4) {
    uint32_t u =
        ((uint32_t)raw[0] << 24) | ((uint32_t)raw[1] << 16) | ((uint32_t)raw[2] << 8) | raw[3];
    *out_val = (double)u;
    return true;
  }
  if (err_buf != NULL && err_cap > 0) {
    snprintf(err_buf, err_cap, "Unsupported SMC read type %s for %s", dt, k);
  }
  return false;
}

static bool encode_smc_bytes(const char *k, const char *dt, uint32_t sz, double val,
                             uint8_t out_bytes[32], char *err_buf, size_t err_cap) {
  memset(out_bytes, 0, 32);
  if (strcmp(dt, "flt ") == 0 && sz == 4) {
    float f = (float)val;
    memcpy(out_bytes, &f, 4);
    return true;
  }
  if (strcmp(dt, "fpe2") == 0 && sz == 2) {
    long long scaled = llround(val * 4.0);
    if (scaled < 0) scaled = 0;
    if (scaled > 0xFFFF) scaled = 0xFFFF;
    uint16_t u = (uint16_t)scaled;
    out_bytes[0] = (uint8_t)(u >> 8);
    out_bytes[1] = (uint8_t)(u & 0xFFu);
    return true;
  }
  if (strcmp(dt, "sp78") == 0 && sz == 2) {
    int16_t s = (int16_t)llround(val * 256.0);
    uint16_t u = (uint16_t)s;
    out_bytes[0] = (uint8_t)(u >> 8);
    out_bytes[1] = (uint8_t)(u & 0xFFu);
    return true;
  }
  if ((strcmp(dt, "ui8 ") == 0 || strcmp(dt, "flag") == 0) && sz == 1) {
    out_bytes[0] = (uint8_t)((long long)val & 0xFF);
    return true;
  }
  if ((strcmp(dt, "ui16") == 0 || strcmp(dt, "hex_") == 0 || strcmp(dt, "{fds") == 0 ||
       strcmp(dt, "[ui8") == 0) &&
      (sz == 1 || sz == 2)) {
    uint32_t u = (uint32_t)((long long)val);
    if (sz == 1) {
      out_bytes[0] = (uint8_t)(u & 0xFFu);
    } else {
      out_bytes[0] = (uint8_t)((u >> 8) & 0xFFu);
      out_bytes[1] = (uint8_t)(u & 0xFFu);
    }
    return true;
  }
  if (strcmp(dt, "ui32") == 0 && sz == 4) {
    uint32_t u = (uint32_t)((long long)val);
    out_bytes[0] = (uint8_t)((u >> 24) & 0xFFu);
    out_bytes[1] = (uint8_t)((u >> 16) & 0xFFu);
    out_bytes[2] = (uint8_t)((u >> 8) & 0xFFu);
    out_bytes[3] = (uint8_t)(u & 0xFFu);
    return true;
  }
  if (err_buf != NULL && err_cap > 0) {
    snprintf(err_buf, err_cap, "Unsupported SMC write type %s for %s", dt, k);
  }
  return false;
}

bool smc_read_key_opt(io_connect_t conn, const char *key, double *out_val) {
  char dt[5];
  uint32_t sz = 0;
  if (!smc_key_info_opt(conn, key, dt, &sz, NULL, 0)) return false;
  smc_key_data_t inp;
  memset(&inp, 0, sizeof(inp));
  inp.key = smc_fourcc(key);
  inp.key_info.data_size = sz;
  inp.data8 = K_SMC_READ_KEY;
  smc_key_data_t out;
  if (!smc_call_raw(conn, &inp, &out, NULL, 0)) return false;
  if (out.result != 0) return false;
  return decode_smc_bytes(key, dt, sz, out.bytes, out_val, NULL, 0);
}

bool smc_read_key(io_connect_t conn, const char *key, double *out_val, char *err_buf,
                  size_t err_cap) {
  char dt[5];
  uint32_t sz = 0;
  if (!smc_key_info_opt(conn, key, dt, &sz, err_buf, err_cap)) {
    if (err_buf != NULL && err_cap > 0 && err_buf[0] == '\0') {
      snprintf(err_buf, err_cap, "SMC error result=%u for key=%s", K_SMC_KEY_NOT_FOUND, key);
    }
    return false;
  }
  smc_key_data_t inp;
  memset(&inp, 0, sizeof(inp));
  inp.key = smc_fourcc(key);
  inp.key_info.data_size = sz;
  inp.data8 = K_SMC_READ_KEY;
  smc_key_data_t out;
  if (!smc_call_raw(conn, &inp, &out, err_buf, err_cap)) return false;
  if (out.result != 0) {
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "SMC error result=%u for key=%s", (unsigned)out.result, key);
    }
    return false;
  }
  return decode_smc_bytes(key, dt, sz, out.bytes, out_val, err_buf, err_cap);
}

bool smc_write_key(io_connect_t conn, const char *key, double val, char *err_buf, size_t err_cap) {
  char dt[5];
  uint32_t sz = 0;
  if (!smc_key_info_opt(conn, key, dt, &sz, err_buf, err_cap)) {
    if (err_buf != NULL && err_cap > 0 && err_buf[0] == '\0') {
      snprintf(err_buf, err_cap, "SMC error result=%u for key=%s", K_SMC_KEY_NOT_FOUND, key);
    }
    return false;
  }
  smc_key_data_t inp;
  memset(&inp, 0, sizeof(inp));
  inp.key = smc_fourcc(key);
  inp.key_info.data_size = sz;
  inp.data8 = K_SMC_WRITE_KEY;
  if (!encode_smc_bytes(key, dt, sz, val, inp.bytes, err_buf, err_cap)) return false;
  smc_key_data_t out;
  if (!smc_call_raw(conn, &inp, &out, err_buf, err_cap)) return false;
  if (out.result != 0) {
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "SMC error result=%u for key=%s", (unsigned)out.result, key);
    }
    return false;
  }
  return true;
}

int smc_read_fan_count(io_connect_t conn) {
  double v = 0.0;
  if (!smc_read_key_opt(conn, "FNum", &v)) return 0;
  int n = (int)v;
  if (n < 0) return 0;
  if (n > SMC_MAX_FANS) return SMC_MAX_FANS;
  return n;
}

static bool resolve_mode_key(io_connect_t conn, int idx, char out_key[8]) {
  char dt[5];
  uint32_t sz = 0;
  snprintf(out_key, 8, "F%Xmd", idx);
  if (smc_key_info_opt(conn, out_key, dt, &sz, NULL, 0)) return true;
  snprintf(out_key, 8, "F%XMd", idx);
  if (smc_key_info_opt(conn, out_key, dt, &sz, NULL, 0)) return true;
  out_key[0] = '\0';
  return false;
}

bool smc_is_fan_manual(io_connect_t conn, int idx) {
  char mk[8];
  if (resolve_mode_key(conn, idx, mk)) {
    double md = 0.0;
    if (smc_read_key_opt(conn, mk, &md) && (int)md == 1) return true;
  }
  double mask = 0.0;
  if (smc_read_key_opt(conn, "FS! ", &mask) && (((int)mask) & (1 << idx)) != 0) {
    return true;
  }
  return false;
}

static bool wait_direct_mode_manual(io_connect_t conn, const char *mk, double timeout_sec,
                                    char *err_buf, size_t err_cap) {
  double deadline = fan_monotonic_sec() + timeout_sec;
  while (fan_monotonic_sec() < deadline) {
    if (smc_is_aborted()) return false;
    if (!smc_write_key(conn, mk, 1.0, err_buf, err_cap)) return false;
    for (int i = 0; i < 5; i++) {
      if (smc_is_aborted()) return false;
      double cur = 0.0;
      if (smc_read_key_opt(conn, mk, &cur) && (int)cur == 1) {
        fan_sleep_sec(SMC_MODE_STABILIZE_SEC);
        double recheck = 0.0;
        if (smc_read_key_opt(conn, mk, &recheck) && (int)recheck == 1) {
          return true;
        }
      }
      if (fan_monotonic_sec() >= deadline) break;
      fan_sleep_sec(0.025);
    }
  }
  return false;
}

static bool unlock_and_write_mode_manual(io_connect_t conn, const char *mk, char *err_buf,
                                         size_t err_cap) {
  char dt[5];
  uint32_t sz = 0;
  if (!smc_key_info_opt(conn, "Ftst", dt, &sz, NULL, 0)) return false;
  if (!smc_write_key(conn, "Ftst", 1.0, err_buf, err_cap)) return false;
  double deadline = fan_monotonic_sec() + 8.0;
  char last_err[256] = {0};
  while (fan_monotonic_sec() < deadline) {
    if (smc_is_aborted()) {
      if (err_buf != NULL && err_cap > 0)
        snprintf(err_buf, err_cap, "SMC unlock aborted for power/shutdown");
      return false;
    }
    char tmp_err[256] = {0};
    if (smc_write_key(conn, mk, 1.0, tmp_err, sizeof(tmp_err))) {
      double cur = 0.0;
      if (smc_read_key_opt(conn, mk, &cur) && (int)cur == 1) {
        fan_sleep_sec(SMC_MODE_STABILIZE_SEC * 2.0);
        double recheck = 0.0;
        if (smc_read_key_opt(conn, mk, &recheck) && (int)recheck == 1) return true;
      }
    } else if (tmp_err[0] != '\0') {
      snprintf(last_err, sizeof(last_err), "%s", tmp_err);
    }
    fan_sleep_sec(0.1);
  }
  if (last_err[0] != '\0' && err_buf != NULL && err_cap > 0) {
    snprintf(err_buf, err_cap, "%s", last_err);
    return false;
  }
  double final_v = 0.0;
  return smc_read_key_opt(conn, mk, &final_v) && (int)final_v == 1;
}

bool smc_set_fan_mode(io_connect_t conn, int idx, bool manual, char *err_buf, size_t err_cap) {
  char mk[8];
  bool has_mk = resolve_mode_key(conn, idx, mk);
  char dt[5];
  uint32_t sz = 0;
  bool has_fs = smc_key_info_opt(conn, "FS! ", dt, &sz, NULL, 0);
  bool has_ftst = smc_key_info_opt(conn, "Ftst", dt, &sz, NULL, 0);

  if (manual) {
    if (has_mk) {
      bool wrote = false;
      char first_err[256] = {0};
      double cur_md = 0.0;
      bool has_cur = smc_read_key_opt(conn, mk, &cur_md);
      bool locked_by_thermal = has_ftst && has_cur && (int)cur_md == 3;
      if (!locked_by_thermal) {
        double window = has_ftst ? SMC_FTST_PROBE_WINDOW_SEC : SMC_DIRECT_MODE_WINDOW_SEC;
        wrote = wait_direct_mode_manual(conn, mk, window, first_err, sizeof(first_err));
      }
      if (!wrote && has_ftst) {
        char unlock_err[256] = {0};
        if (unlock_and_write_mode_manual(conn, mk, unlock_err, sizeof(unlock_err))) {
          wrote = true;
        } else if (unlock_err[0] != '\0' && first_err[0] == '\0') {
          snprintf(first_err, sizeof(first_err), "%s", unlock_err);
        }
      }
      if (wrote) return true;
      if (!has_fs) {
        if (err_buf != NULL && err_cap > 0) {
          if (first_err[0] != '\0') {
            snprintf(err_buf, err_cap, "%s", first_err);
          } else {
            double after = -1.0;
            bool ok_after = smc_read_key_opt(conn, mk, &after);
            snprintf(err_buf, err_cap,
                     "SMC failed to switch %s to manual mode for fan %d (readback=%s%.0f)", mk, idx,
                     ok_after ? "" : "none/", ok_after ? after : 0.0);
          }
        }
        return false;
      }
    }
    if (has_fs) {
      double mask = 0.0;
      if (!smc_read_key(conn, "FS! ", &mask, err_buf, err_cap)) return false;
      return smc_write_key(conn, "FS! ", (double)(((int)mask) | (1 << idx)), err_buf, err_cap);
    }
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "SMC fan mode key not found for fan %d (tried F%dmd, F%dMd, FS! )",
               idx, idx, idx);
    }
    return false;
  }

  bool handled = false;
  if (has_mk) {
    handled = true;
    double deadline = fan_monotonic_sec() + 0.6;
    while (fan_monotonic_sec() < deadline) {
      double cur = 0.0;
      if (!smc_read_key_opt(conn, mk, &cur) || (int)cur != 1) break;
      if (!smc_write_key(conn, mk, 0.0, err_buf, err_cap)) return false;
      double recheck = 0.0;
      if (!smc_read_key_opt(conn, mk, &recheck) || (int)recheck != 1) break;
      fan_sleep_sec(0.025);
    }
  }
  if (has_fs) {
    handled = true;
    double mask = 0.0;
    if (!smc_read_key(conn, "FS! ", &mask, err_buf, err_cap)) return false;
    int next_mask = ((int)mask) & ~(1 << idx);
    if (next_mask != (int)mask) {
      if (!smc_write_key(conn, "FS! ", (double)next_mask, err_buf, err_cap)) return false;
    }
  }
  if (!handled) {
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "SMC fan mode key not found for fan %d (tried F%dmd, F%dMd, FS! )",
               idx, idx, idx);
    }
    return false;
  }
  return true;
}

void smc_sync_ftst_if_all_auto(io_connect_t conn, int count) {
  char dt[5];
  uint32_t sz = 0;
  if (!smc_key_info_opt(conn, "Ftst", dt, &sz, NULL, 0)) return;
  for (int i = 0; i < count; i++) {
    if (smc_is_fan_manual(conn, i)) return;
  }
  double cur = 0.0;
  if (smc_read_key_opt(conn, "Ftst", &cur) && (int)cur != 0) {
    smc_write_key(conn, "Ftst", 0.0, NULL, 0);
  }
}

bool smc_read_fan_snapshot(io_connect_t conn, int idx, smc_fan_snapshot_t *out, char *err_buf,
                           size_t err_cap) {
  char key[8];
  double mn = 0.0, mx = 0.0, ac = 0.0, tg = 0.0;
  snprintf(key, sizeof(key), "F%XMn", idx);
  if (!smc_read_key(conn, key, &mn, err_buf, err_cap)) return false;
  snprintf(key, sizeof(key), "F%XMx", idx);
  if (!smc_read_key(conn, key, &mx, err_buf, err_cap)) return false;
  snprintf(key, sizeof(key), "F%XAc", idx);
  if (!smc_read_key(conn, key, &ac, err_buf, err_cap)) return false;
  snprintf(key, sizeof(key), "F%XTg", idx);
  if (!smc_read_key_opt(conn, key, &tg)) tg = ac;
  bool manual = smc_is_fan_manual(conn, idx);
  double span = mx - mn;
  double pct = 0.0;
  if (span > 0.0) {
    pct = (ac - mn) / span * 100.0;
    if (pct < 0.0) pct = 0.0;
    if (pct > 100.0) pct = 100.0;
  }
  out->index = idx;
  out->actual_rpm = ac;
  out->target_rpm = tg;
  out->min_rpm = mn;
  out->max_rpm = mx;
  out->is_manual = manual;
  out->percent = pct;
  return true;
}

void smc_wait_state(io_connect_t conn, int idx, bool manual, bool has_target, double target_rpm,
                    double timeout_sec) {
  double deadline = fan_monotonic_sec() + timeout_sec;
  while (fan_monotonic_sec() < deadline) {
    if (smc_is_aborted()) return;
    smc_fan_snapshot_t snap;
    if (smc_read_fan_snapshot(conn, idx, &snap, NULL, 0)) {
      if (snap.is_manual == manual && (!has_target || fabs(snap.target_rpm - target_rpm) < 5.0)) {
        return;
      }
    }
    fan_sleep_sec(0.05);
  }
}

bool smc_apply_writes(io_connect_t conn, const smc_write_req_t *reqs, size_t count, char *err_buf,
                      size_t err_cap) {
  int fan_count = smc_read_fan_count(conn);
  bool saw_auto = false;
  for (size_t i = 0; i < count; i++) {
    int idx = reqs[i].fan_index;
    if (!reqs[i].is_manual) {
      if (!smc_set_fan_mode(conn, idx, false, err_buf, err_cap)) return false;
      saw_auto = true;
      smc_wait_state(conn, idx, false, false, 0.0, 1.0);
    } else {
      char key[8];
      snprintf(key, sizeof(key), "F%XTg", idx);
      if (!smc_set_fan_mode(conn, idx, true, err_buf, err_cap)) return false;
      if (!smc_write_key(conn, key, reqs[i].target_rpm, err_buf, err_cap)) return false;
      smc_wait_state(conn, idx, true, true, reqs[i].target_rpm, 1.0);
    }
  }
  if (saw_auto) smc_sync_ftst_if_all_auto(conn, fan_count);
  return true;
}

void smc_release_all_manual(io_connect_t conn, char *summary_buf, size_t summary_cap) {
  if (summary_buf != NULL && summary_cap > 0) summary_buf[0] = '\0';
  int count = smc_read_fan_count(conn);
  size_t pos = 0;
  for (int idx = 0; idx < count; idx++) {
    if (smc_is_fan_manual(conn, idx)) {
      if (smc_set_fan_mode(conn, idx, false, NULL, 0) && summary_buf != NULL &&
          pos + 16 < summary_cap) {
        int written =
            snprintf(summary_buf + pos, summary_cap - pos, "%sF%d=auto", pos > 0 ? ", " : "", idx);
        if (written > 0) {
          size_t adv = (size_t)written;
          pos = (adv < summary_cap - pos) ? (pos + adv) : (summary_cap - 1);
        }
      }
    }
  }
  smc_sync_ftst_if_all_auto(conn, count);
}

static bool key_in_cache(const smc_temp_key_cache_t *c, const char *k) {
  for (size_t i = 0; i < c->count; i++) {
    if (strcmp(c->keys[i], k) == 0) return true;
  }
  return false;
}

static void add_key_to_cache(smc_temp_key_cache_t *c, const char *k) {
  if (c->count >= SMC_MAX_TEMP_KEYS || key_in_cache(c, k)) return;
  memcpy(c->keys[c->count], k, 4);
  c->keys[c->count][4] = '\0';
  c->count++;
}

static bool is_die_temp_prefix(const char *name) {
  return (name[0] == 'T' &&
          (name[1] == 'p' || name[1] == 'e' || name[1] == 'g' || name[1] == 'C' || name[1] == 'G'));
}

void smc_discover_temp_keys(io_connect_t conn, smc_temp_key_cache_t *cache) {
  cache->count = 0;
  cache->discovered = true;
  double total_d = 0.0;
  if (smc_read_key_opt(conn, "#KEY", &total_d) && total_d > 0.0) {
    int total = (int)total_d;
    if (total > 4096) total = 4096;
    for (int idx = 0; idx < total; idx++) {
      smc_key_data_t q, out;
      memset(&q, 0, sizeof(q));
      q.data8 = K_SMC_GET_KEY_FROM_INDEX;
      q.data32 = (uint32_t)idx;
      if (!smc_call_raw(conn, &q, &out, NULL, 0) || out.result != 0 || out.key == 0) continue;
      char name[5];
      smc_unfourcc(out.key, name);
      if (!is_die_temp_prefix(name) || key_in_cache(cache, name)) continue;
      char dt[5];
      uint32_t sz = 0;
      if (smc_key_info_opt(conn, name, dt, &sz, NULL, 0) &&
          (strcmp(dt, "flt ") == 0 || strcmp(dt, "sp78") == 0)) {
        add_key_to_cache(cache, name);
      }
    }
  }
  for (size_t i = 0; i < SMC_DIE_TEMP_KEY_COUNT; i++) {
    const char *cand = SMC_DIE_TEMP_KEYS[i];
    if (key_in_cache(cache, cand)) continue;
    char dt[5];
    uint32_t sz = 0;
    if (smc_key_info_opt(conn, cand, dt, &sz, NULL, 0) &&
        (strcmp(dt, "flt ") == 0 || strcmp(dt, "sp78") == 0)) {
      add_key_to_cache(cache, cand);
    }
  }
}

bool smc_read_hotspot_temp(io_connect_t conn, smc_temp_key_cache_t *cache, double *out_temp) {
  bool found = false;
  double best = 0.0;
  if (cache != NULL) {
    if (!cache->discovered) smc_discover_temp_keys(conn, cache);
    for (size_t i = 0; i < cache->count; i++) {
      double val = 0.0;
      if (smc_read_key_opt(conn, cache->keys[i], &val) && val >= 0.0 && val <= 125.0) {
        if (!found || val > best) {
          best = val;
          found = true;
        }
      }
    }
  } else {
    for (size_t i = 0; i < SMC_DIE_TEMP_KEY_COUNT; i++) {
      double val = 0.0;
      if (smc_read_key_opt(conn, SMC_DIE_TEMP_KEYS[i], &val) && val >= 0.0 && val <= 125.0) {
        if (!found || val > best) {
          best = val;
          found = true;
        }
      }
    }
    if (!found) {
      smc_temp_key_cache_t tmp;
      memset(&tmp, 0, sizeof(tmp));
      smc_discover_temp_keys(conn, &tmp);
      for (size_t i = 0; i < tmp.count; i++) {
        double val = 0.0;
        if (smc_read_key_opt(conn, tmp.keys[i], &val) && val >= 0.0 && val <= 125.0) {
          if (!found || val > best) {
            best = val;
            found = true;
          }
        }
      }
    }
  }
  if (found && out_temp != NULL) *out_temp = best;
  return found;
}

typedef void *(*hid_create_fn)(CFAllocatorRef);
typedef CFArrayRef (*hid_copy_services_fn)(void *);
typedef CFTypeRef (*hid_copy_prop_fn)(void *, CFStringRef);
typedef void *(*hid_copy_event_fn)(void *, int64_t, int32_t, int64_t);
typedef double (*hid_event_float_fn)(void *, uint32_t);

static bool str_contains_ci(const char *hay, const char *needle) {
  size_t nlen = strlen(needle);
  if (nlen == 0) return true;
  for (const char *p = hay; *p != '\0'; p++) {
    size_t i = 0;
    while (i < nlen && p[i] != '\0') {
      char a = p[i];
      if (a >= 'A' && a <= 'Z') a = (char)(a - 'A' + 'a');
      if (a != needle[i]) break;
      i++;
    }
    if (i == nlen) return true;
  }
  return false;
}

bool hid_read_die_temp(double *out_temp) {
#ifdef FAN_TEST_BUILD
  if (g_test_smc_call_raw != NULL) return false;
#endif
  static bool loaded = false;
  static hid_create_fn fn_create = NULL;
  static hid_copy_services_fn fn_copy_svcs = NULL;
  static hid_copy_prop_fn fn_copy_prop = NULL;
  static hid_copy_event_fn fn_copy_event = NULL;
  static hid_event_float_fn fn_event_float = NULL;

  if (!loaded) {
    loaded = true;
    void *h = dlopen("/System/Library/Frameworks/IOKit.framework/IOKit", RTLD_LAZY);
    if (h != NULL) {
      fn_create = (hid_create_fn)dlsym(h, "IOHIDEventSystemClientCreate");
      fn_copy_svcs = (hid_copy_services_fn)dlsym(h, "IOHIDEventSystemClientCopyServices");
      fn_copy_prop = (hid_copy_prop_fn)dlsym(h, "IOHIDServiceClientCopyProperty");
      fn_copy_event = (hid_copy_event_fn)dlsym(h, "IOHIDServiceClientCopyEvent");
      fn_event_float = (hid_event_float_fn)dlsym(h, "IOHIDEventGetFloatValue");
    }
  }
  if (!fn_create || !fn_copy_svcs || !fn_copy_prop || !fn_copy_event || !fn_event_float) {
    return false;
  }
  void *client = fn_create(kCFAllocatorDefault);
  if (client == NULL) return false;
  CFArrayRef svcs = fn_copy_svcs(client);
  bool found = false;
  double best = 0.0;
  if (svcs != NULL) {
    CFIndex n = CFArrayGetCount(svcs);
    for (CFIndex i = 0; i < n; i++) {
      void *sc = (void *)CFArrayGetValueAtIndex(svcs, i);
      CFTypeRef prop = fn_copy_prop(sc, CFSTR("Product"));
      char name[128] = {0};
      if (prop != NULL) {
        if (CFGetTypeID(prop) == CFStringGetTypeID()) {
          CFStringGetCString((CFStringRef)prop, name, sizeof(name), kCFStringEncodingUTF8);
        }
        CFRelease(prop);
      }
      if (name[0] == '\0') continue;
      bool match = false;
      for (size_t t = 0; t < sizeof(HID_DIE_TOKENS) / sizeof(HID_DIE_TOKENS[0]); t++) {
        if (str_contains_ci(name, HID_DIE_TOKENS[t])) {
          match = true;
          break;
        }
      }
      if (!match) continue;
      void *ev = fn_copy_event(sc, K_IOHID_EVENT_TYPE_TEMP, 0, 0);
      if (ev == NULL) continue;
      double val = fn_event_float(ev, K_IOHID_TEMP_LEVEL_FIELD);
      CFRelease(ev);
      if (isfinite(val) && val >= 0.0 && val <= 125.0) {
        if (!found || val > best) {
          best = val;
          found = true;
        }
      }
    }
    CFRelease(svcs);
  }
  CFRelease(client);
  if (found && out_temp != NULL) *out_temp = best;
  return found;
}

bool read_best_hotspot_temp(io_connect_t conn, smc_temp_key_cache_t *cache, double *out_temp) {
  if (smc_read_hotspot_temp(conn, cache, out_temp)) return true;
  return hid_read_die_temp(out_temp);
}

void sb_append_fan_snapshot(strbuf_t *sb, const smc_fan_snapshot_t *f) {
  sb_appendf(sb, "{\"index\":%d,\"actualRpm\":", f->index);
  sb_append_json_num_1dp(sb, f->actual_rpm);
  sb_append(sb, ",\"targetRpm\":");
  sb_append_json_num_1dp(sb, f->target_rpm);
  sb_append(sb, ",\"minRpm\":");
  sb_append_json_num_1dp(sb, f->min_rpm);
  sb_append(sb, ",\"maxRpm\":");
  sb_append_json_num_1dp(sb, f->max_rpm);
  sb_append(sb, ",\"mode\":");
  sb_append_json_str(sb, f->is_manual ? "manual" : "auto");
  sb_append(sb, ",\"percent\":");
  sb_append_json_num_1dp(sb, f->percent);
  sb_append_char(sb, '}');
}

void sb_append_fans_array(strbuf_t *sb, const smc_fan_snapshot_t *fans, size_t count) {
  sb_append_char(sb, '[');
  for (size_t i = 0; i < count; i++) {
    if (i > 0) sb_append_char(sb, ',');
    sb_append_fan_snapshot(sb, &fans[i]);
  }
  sb_append_char(sb, ']');
}

int cmd_smc(const char *json_payload) {
  char err[256] = {0};
  json_val_t *req = json_parse(json_payload, strlen(json_payload), err, sizeof(err));
  if (req == NULL || req->type != JSON_OBJECT) {
    fprintf(stderr, "Invalid SMC payload: %s\n", err[0] ? err : "expected object");
    json_free(req);
    return 1;
  }
  const char *op = json_as_str(json_obj_get(req, "op"));
  if (op == NULL || (strcmp(op, "read") != 0 && strcmp(op, "write") != 0)) {
    fprintf(stderr, "Invalid SMC op\n");
    json_free(req);
    return 1;
  }
  const json_val_t *inc_v = json_obj_get(req, "includeTemp");
  bool include_temp = (inc_v != NULL && inc_v->type == JSON_BOOL && inc_v->u.b);

  smc_write_req_t wreqs[SMC_MAX_FANS];
  size_t wcount = 0;
  if (strcmp(op, "write") == 0) {
    const json_val_t *arr = json_obj_get(req, "requests");
    if (arr == NULL || arr->type != JSON_ARRAY || arr->u.arr.len > SMC_MAX_FANS) {
      fprintf(stderr, "Invalid SMC write requests\n");
      json_free(req);
      return 1;
    }
    for (size_t i = 0; i < arr->u.arr.len; i++) {
      const json_val_t *item = arr->u.arr.items[i];
      int64_t idx = -1;
      const char *kind = json_as_str(json_obj_get(item, "kind"));
      if (!json_as_int64(json_obj_get(item, "fanIndex"), &idx) || idx < 0 || idx >= SMC_MAX_FANS ||
          kind == NULL) {
        fprintf(stderr, "Invalid SMC write request item\n");
        json_free(req);
        return 1;
      }
      wreqs[wcount].fan_index = (int)idx;
      if (strcmp(kind, "auto") == 0) {
        wreqs[wcount].is_manual = false;
        wreqs[wcount].target_rpm = 0.0;
      } else if (strcmp(kind, "manual") == 0) {
        double tg = 0.0;
        if (!json_as_double(json_obj_get(item, "targetRpm"), &tg) || tg <= 0.0) {
          fprintf(stderr, "Invalid targetRpm in write request\n");
          json_free(req);
          return 1;
        }
        wreqs[wcount].is_manual = true;
        wreqs[wcount].target_rpm = tg;
      } else {
        fprintf(stderr, "Unsupported request kind: %s\n", kind);
        json_free(req);
        return 1;
      }
      wcount++;
    }
  }
  json_free(req);

  io_connect_t conn = 0;
  int open_rc = smc_open(&conn, err, sizeof(err));
  if (open_rc != 0) {
    fprintf(stderr, "%s\n", err);
    return open_rc;
  }

  int fcount = smc_read_fan_count(conn);
  if (wcount > 0) {
    smc_write_req_t bounded[SMC_MAX_FANS];
    smc_write_req_t prev[SMC_MAX_FANS];
    for (size_t i = 0; i < wcount; i++) {
      int idx = wreqs[i].fan_index;
      if (idx < 0 || idx >= fcount) {
        smc_close(conn);
        fprintf(stderr, "Invalid fan index %d (available: 0..%d)\n", idx,
                fcount > 0 ? fcount - 1 : 0);
        return 1;
      }
      smc_fan_snapshot_t psnap;
      if (!smc_read_fan_snapshot(conn, idx, &psnap, err, sizeof(err))) {
        smc_close(conn);
        fprintf(stderr, "%s\n", err);
        return 1;
      }
      prev[i].fan_index = idx;
      prev[i].is_manual = psnap.is_manual;
      prev[i].target_rpm = psnap.target_rpm;
      bounded[i] = wreqs[i];
      if (wreqs[i].is_manual) {
        double mn = psnap.min_rpm, mx = psnap.max_rpm, rpm = wreqs[i].target_rpm;
        if (rpm < mn - 1.0 || rpm > mx + 1.0) {
          smc_close(conn);
          fprintf(stderr, "Target RPM %.0f out of allowed range %.0f-%.0f\n", rpm, mn, mx);
          return 1;
        }
        bounded[i].target_rpm = rpm < mn ? mn : (rpm > mx ? mx : rpm);
      }
    }
    if (!smc_apply_writes(conn, bounded, wcount, err, sizeof(err))) {
      (void)smc_apply_writes(conn, prev, wcount, NULL, 0);
      smc_close(conn);
      fprintf(stderr, "%s\n", err);
      return 1;
    }
  }

  smc_fan_snapshot_t snaps[SMC_MAX_FANS];
  for (int i = 0; i < fcount; i++) {
    if (!smc_read_fan_snapshot(conn, i, &snaps[i], err, sizeof(err))) {
      smc_close(conn);
      fprintf(stderr, "%s\n", err);
      return 1;
    }
  }

  double temp_c = 0.0;
  bool has_temp = include_temp && read_best_hotspot_temp(conn, NULL, &temp_c);
  smc_close(conn);

  strbuf_t sb;
  sb_init(&sb);
  if (include_temp) {
    sb_append(&sb, "{\"fans\":");
    sb_append_fans_array(&sb, snaps, (size_t)fcount);
    sb_append(&sb, ",\"hotspotTempC\":");
    if (has_temp) {
      sb_append_json_num_1dp(&sb, temp_c);
    } else {
      sb_append(&sb, "null");
    }
    sb_append_char(&sb, '}');
  } else {
    sb_append_fans_array(&sb, snaps, (size_t)fcount);
  }
  if (!sb.oom && sb.data != NULL) {
    fwrite(sb.data, 1, sb.len, stdout);
  }
  sb_free(&sb);
  return 0;
}
