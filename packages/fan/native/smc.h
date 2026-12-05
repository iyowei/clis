/*
 * Native macOS IOKit AppleSMC & IOHID thermal sensor interface.
 * Supports Apple M5 (F*md), M1-M4/T2 (F*Md + Ftst), and classic Intel (FS! ).
 */
#ifndef FAN_SMC_H
#define FAN_SMC_H

#include <IOKit/IOKitLib.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "json_mini.h"

#define SMC_MAX_FANS 16
#define SMC_MAX_TEMP_KEYS 256

void smc_set_abort_flag(const atomic_bool *flag);

typedef struct {
  int index;
  double actual_rpm;
  double target_rpm;
  double min_rpm;
  double max_rpm;
  bool is_manual;
  double percent;
} smc_fan_snapshot_t;

typedef struct {
  char keys[SMC_MAX_TEMP_KEYS][5];
  size_t count;
  bool discovered;
} smc_temp_key_cache_t;

typedef struct {
  int fan_index;
  bool is_manual;
  double target_rpm;
} smc_write_req_t;

uint32_t smc_fourcc(const char *k);
void smc_unfourcc(uint32_t v, char out[5]);

/* Returns 0 on success, 2 if AppleSMC is unavailable or cannot be opened. */
int smc_open(io_connect_t *out_conn, char *err_buf, size_t err_cap);
void smc_close(io_connect_t conn);

int smc_read_fan_count(io_connect_t conn);
bool smc_read_key_opt(io_connect_t conn, const char *key, double *out_val);
bool smc_read_key(io_connect_t conn, const char *key, double *out_val, char *err_buf,
                  size_t err_cap);
bool smc_write_key(io_connect_t conn, const char *key, double val, char *err_buf, size_t err_cap);

bool smc_is_fan_manual(io_connect_t conn, int idx);
bool smc_set_fan_mode(io_connect_t conn, int idx, bool manual, char *err_buf, size_t err_cap);
void smc_sync_ftst_if_all_auto(io_connect_t conn, int count);

bool smc_read_fan_snapshot(io_connect_t conn, int idx, smc_fan_snapshot_t *out, char *err_buf,
                           size_t err_cap);
void smc_wait_state(io_connect_t conn, int idx, bool manual, bool has_target, double target_rpm,
                    double timeout_sec);

bool smc_apply_writes(io_connect_t conn, const smc_write_req_t *reqs, size_t count, char *err_buf,
                      size_t err_cap);
void smc_release_all_manual(io_connect_t conn, char *summary_buf, size_t summary_cap);

void smc_discover_temp_keys(io_connect_t conn, smc_temp_key_cache_t *cache);
bool smc_read_hotspot_temp(io_connect_t conn, smc_temp_key_cache_t *cache, double *out_temp);
bool hid_read_die_temp(double *out_temp);
bool read_best_hotspot_temp(io_connect_t conn, smc_temp_key_cache_t *cache, double *out_temp);

void sb_append_fan_snapshot(strbuf_t *sb, const smc_fan_snapshot_t *f);
void sb_append_fans_array(strbuf_t *sb, const smc_fan_snapshot_t *fans, size_t count);

double fan_monotonic_sec(void);
void fan_sleep_sec(double sec);

/* CLI entrypoint: `fan-helper smc <json-payload>` */
int cmd_smc(const char *json_payload);

#ifdef FAN_TEST_BUILD
#define K_SMC_READ_KEY 5u
#define K_SMC_WRITE_KEY 6u
#define K_SMC_GET_KEY_FROM_INDEX 8u
#define K_SMC_GET_KEY_INFO 9u
#define K_SMC_KEY_NOT_FOUND 132u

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

typedef int (*fan_test_smc_open_fn)(io_connect_t *out_conn, char *err_buf, size_t err_cap);
typedef void (*fan_test_smc_close_fn)(io_connect_t conn);
typedef bool (*fan_test_smc_call_raw_fn)(io_connect_t conn, const smc_key_data_t *inp,
                                         smc_key_data_t *out, char *err_buf, size_t err_cap);

extern fan_test_smc_open_fn g_test_smc_open;
extern fan_test_smc_close_fn g_test_smc_close;
extern fan_test_smc_call_raw_fn g_test_smc_call_raw;
extern double g_test_mode_stabilize_sec;
extern double g_test_direct_window_sec;
#endif

#endif
