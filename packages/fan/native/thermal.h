/*
 * Thermal boost curve (floor + active auto), asymmetric EMA filtering, sensor-loss fail-safe,
 * and --once detached fan tracking for the macOS LaunchDaemon.
 */
#ifndef FAN_THERMAL_H
#define FAN_THERMAL_H

#include <stdbool.h>
#include <stdint.h>

#include "smc.h"
#include "state_fs.h"

#define THERMAL_POLL_SEC 2.5
#define TEMP_BOOST_START FAN_DEFAULT_BOOST_TEMP_C
#define TEMP_BOOST_FULL FAN_DEFAULT_BOOST_FULL_TEMP_C
#define TEMP_AUTO_HYSTERESIS 3.0
#define MAX_CONSECUTIVE_TEMP_MISSES 4

typedef struct {
  bool has_mtime;
  int64_t mtime_ns;
  bool has_cfg;
  fan_persisted_state_t cfg;
  smc_temp_key_cache_t temp_cache;
  bool has_ema;
  double ema_temp;
  int temp_miss_count;
  bool temp_fail_safe_released;
  bool fail_safe_released[SMC_MAX_FANS];
  bool has_last_target[SMC_MAX_FANS];
  double last_targets[SMC_MAX_FANS];
  bool detached[SMC_MAX_FANS];
  bool auto_active[SMC_MAX_FANS];
} thermal_state_t;

void thermal_state_init(thermal_state_t *ts);
void thermal_state_reset_runtime(thermal_state_t *ts);

bool is_floor_entry(const fan_persisted_entry_t *e);
bool is_auto_entry(const fan_persisted_entry_t *e);
bool is_thermal_managed_entry(const fan_persisted_entry_t *e);
bool state_has_any_floor(const fan_persisted_state_t *cfg);
bool state_has_any_thermal_managed(const fan_persisted_state_t *cfg);
int resolve_entry_base_rpm(const fan_persisted_entry_t *e, double mn, double mx);
int compute_thermal_boost_rpm(double floor_rpm, double mn, double mx, bool has_temp, double temp_c,
                              double boost_start_c, double boost_full_c);
int compute_floor_boost_rpm(double floor_rpm, double mn, double mx, bool has_temp, double temp_c);
bool update_ema_temp(thermal_state_t *ts, bool has_raw, double raw_temp, double *out_ema);

void run_thermal_floor_tick(thermal_state_t *ts, const char *state_path);

#endif
