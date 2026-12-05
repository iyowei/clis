#include "thermal.h"

#include <math.h>
#include <stdio.h>
#include <string.h>

void thermal_state_init(thermal_state_t *ts) {
  memset(ts, 0, sizeof(*ts));
}

void thermal_state_reset_runtime(thermal_state_t *ts) {
  ts->has_ema = false;
  ts->ema_temp = 0.0;
  ts->temp_miss_count = 0;
  ts->temp_fail_safe_released = false;
  memset(ts->has_last_target, 0, sizeof(ts->has_last_target));
  memset(ts->last_targets, 0, sizeof(ts->last_targets));
  memset(ts->detached, 0, sizeof(ts->detached));
}

bool is_floor_entry(const fan_persisted_entry_t *e) {
  if (e == NULL || e->mode != FAN_ENTRY_MANUAL) return false;
  if (e->strategy == FAN_STRAT_FIXED) return false;
  if (e->kind == FAN_KIND_PERCENT && e->value >= 100.0) return false;
  return true;
}

bool state_has_any_floor(const fan_persisted_state_t *cfg) {
  if (cfg == NULL) return false;
  for (int i = 0; i < SMC_MAX_FANS; i++) {
    if (cfg->present[i] && is_floor_entry(&cfg->entries[i])) return true;
  }
  return false;
}

int resolve_entry_base_rpm(const fan_persisted_entry_t *e, double mn, double mx) {
  if (e->kind == FAN_KIND_PERCENT) {
    double pct = e->value;
    if (pct < 0.0) pct = 0.0;
    if (pct > 100.0) pct = 100.0;
    return (int)(mn + (pct / 100.0) * (mx - mn) + 0.5);
  }
  double val = e->value;
  if (val < mn) val = mn;
  if (val > mx) val = mx;
  return (int)(val + 0.5);
}

int compute_floor_boost_rpm(double floor_rpm, double mn, double mx, bool has_temp, double temp_c) {
  double clamped_floor = floor_rpm;
  if (clamped_floor < mn) clamped_floor = mn;
  if (clamped_floor > mx) clamped_floor = mx;
  if (!has_temp || mx <= mn || clamped_floor >= mx) return (int)(clamped_floor + 0.5);
  if (temp_c <= TEMP_BOOST_START) return (int)(clamped_floor + 0.5);
  if (temp_c >= TEMP_BOOST_FULL) return (int)(mx + 0.5);
  double x = (temp_c - TEMP_BOOST_START) / (TEMP_BOOST_FULL - TEMP_BOOST_START);
  double ratio = 0.35 * x + 0.65 * (x * x);
  double thermal_rpm = mn + ratio * (mx - mn);
  double target = thermal_rpm > clamped_floor ? thermal_rpm : clamped_floor;
  if (target > mx) target = mx;
  return (int)(target + 0.5);
}

bool update_ema_temp(thermal_state_t *ts, bool has_raw, double raw_temp, double *out_ema) {
  if (!has_raw) {
    ts->temp_miss_count++;
    if (ts->temp_miss_count >= MAX_CONSECUTIVE_TEMP_MISSES) {
      ts->has_ema = false;
      return false;
    }
    if (ts->has_ema && out_ema != NULL) *out_ema = ts->ema_temp;
    return ts->has_ema;
  }
  ts->temp_miss_count = 0;
  ts->temp_fail_safe_released = false;
  if (!ts->has_ema) {
    ts->ema_temp = raw_temp;
    ts->has_ema = true;
  } else if (raw_temp > ts->ema_temp) {
    ts->ema_temp = ts->ema_temp + 0.55 * (raw_temp - ts->ema_temp);
  } else {
    ts->ema_temp = ts->ema_temp + 0.25 * (raw_temp - ts->ema_temp);
  }
  if (out_ema != NULL) *out_ema = ts->ema_temp;
  return true;
}

void run_thermal_floor_tick(thermal_state_t *ts, const char *state_path) {
  int64_t cur_mtime = 0;
  bool cur_has_mtime = stat_mtime_ns(state_path, &cur_mtime);
  if (cur_has_mtime != ts->has_mtime || (cur_has_mtime && cur_mtime != ts->mtime_ns)) {
    fan_persisted_state_t prev_cfg = ts->cfg;
    bool prev_has_cfg = ts->has_cfg;
    ts->has_mtime = cur_has_mtime;
    ts->mtime_ns = cur_mtime;
    fan_persisted_state_t next_cfg;
    bool exists = false;
    if (cur_has_mtime &&
        read_and_validate_state(state_path, &next_cfg, &exists, NULL, 0, NULL, 0) && exists) {
      ts->cfg = next_cfg;
      ts->has_cfg = true;
    } else {
      memset(&ts->cfg, 0, sizeof(ts->cfg));
      ts->has_cfg = false;
      if (prev_has_cfg && state_has_any_floor(&prev_cfg)) {
        io_connect_t rconn = 0;
        if (smc_open(&rconn, NULL, 0) == 0) {
          int rcount = smc_read_fan_count(rconn);
          int released = 0;
          for (int idx = 0; idx < rcount && idx < SMC_MAX_FANS; idx++) {
            if (!prev_cfg.present[idx] || !is_floor_entry(&prev_cfg.entries[idx]) ||
                ts->detached[idx]) {
              continue;
            }
            if (smc_is_fan_manual(rconn, idx) && smc_set_fan_mode(rconn, idx, false, NULL, 0)) {
              released++;
            }
          }
          smc_sync_ftst_if_all_auto(rconn, rcount);
          smc_close(rconn);
          fan_log("warning: state file missing or unreadable; released %d floor-managed "
                  "fan(s) to auto",
                  released);
        }
      }
    }
    for (int i = 0; i < SMC_MAX_FANS; i++) {
      bool p_in = prev_has_cfg && prev_cfg.present[i];
      bool n_in = ts->has_cfg && ts->cfg.present[i];
      if (p_in != n_in ||
          (p_in && n_in && !state_entry_equal(&prev_cfg.entries[i], &ts->cfg.entries[i]))) {
        ts->has_last_target[i] = false;
        ts->detached[i] = false;
      }
    }
  }

  if (!ts->has_cfg || !state_has_any_floor(&ts->cfg)) {
    ts->has_ema = false;
    ts->temp_miss_count = 0;
    ts->temp_fail_safe_released = false;
    return;
  }

  io_connect_t conn = 0;
  char err[256] = {0};
  if (smc_open(&conn, err, sizeof(err)) != 0) {
    fan_log("thermal-floor tick error: %s", err);
    return;
  }

  int count = smc_read_fan_count(conn);
  double raw_temp = 0.0;
  bool has_raw = read_best_hotspot_temp(conn, &ts->temp_cache, &raw_temp);
  bool was_fail_safe = ts->temp_fail_safe_released;
  double ema_temp = 0.0;
  bool has_ema = update_ema_temp(ts, has_raw, raw_temp, &ema_temp);

  if (!has_raw && ts->temp_miss_count >= MAX_CONSECUTIVE_TEMP_MISSES) {
    if (!was_fail_safe) {
      int released = 0;
      for (int idx = 0; idx < count; idx++) {
        if (!ts->cfg.present[idx] || !is_floor_entry(&ts->cfg.entries[idx]) || ts->detached[idx]) {
          continue;
        }
        if (smc_is_fan_manual(conn, idx)) {
          if (smc_set_fan_mode(conn, idx, false, NULL, 0)) {
            ts->has_last_target[idx] = false;
            released++;
          }
        }
      }
      smc_sync_ftst_if_all_auto(conn, count);
      ts->temp_fail_safe_released = true;
      fan_log("warning: temperature sensor unavailable for %d ticks; released %d floor-managed "
              "fan(s) to auto",
              ts->temp_miss_count, released);
    }
    smc_close(conn);
    return;
  }

  for (int idx = 0; idx < count; idx++) {
    if (!ts->cfg.present[idx] || !is_floor_entry(&ts->cfg.entries[idx])) continue;
    char kmn[8], kmx[8], ktg[8];
    snprintf(kmn, sizeof(kmn), "F%XMn", idx);
    snprintf(kmx, sizeof(kmx), "F%XMx", idx);
    snprintf(ktg, sizeof(ktg), "F%XTg", idx);
    double mn = 0.0, mx = 0.0;
    if (!smc_read_key(conn, kmn, &mn, NULL, 0) || !smc_read_key(conn, kmx, &mx, NULL, 0)) continue;
    int floor_rpm = resolve_entry_base_rpm(&ts->cfg.entries[idx], mn, mx);
    if ((double)floor_rpm >= mx - 1.0) continue;

    bool cur_manual = smc_is_fan_manual(conn, idx);
    double cur_tg = 0.0;
    bool has_cur_tg = smc_read_key_opt(conn, ktg, &cur_tg);
    double expected = ts->has_last_target[idx] ? ts->last_targets[idx] : (double)floor_rpm;

    if (ts->detached[idx]) {
      if (cur_manual && has_cur_tg && fabs(cur_tg - (double)floor_rpm) <= 25.0) {
        ts->detached[idx] = false;
      } else {
        continue;
      }
    } else if (!was_fail_safe && (!cur_manual || (has_cur_tg && fabs(cur_tg - expected) > 35.0))) {
      ts->detached[idx] = true;
      continue;
    }

    int desired = compute_floor_boost_rpm((double)floor_rpm, mn, mx, has_ema, ema_temp);
    double cur_val = has_cur_tg ? cur_tg : -1.0;
    bool at_edge = (desired <= floor_rpm) || (desired >= (int)(mx + 0.5));
    double deadband = at_edge ? 5.0 : 60.0;
    if (was_fail_safe || !cur_manual || fabs((double)desired - cur_val) >= deadband) {
      if (smc_set_fan_mode(conn, idx, true, NULL, 0) &&
          smc_write_key(conn, ktg, (double)desired, NULL, 0)) {
        ts->has_last_target[idx] = true;
        ts->last_targets[idx] = (double)desired;
      }
    } else if (!ts->has_last_target[idx]) {
      ts->has_last_target[idx] = true;
      ts->last_targets[idx] = round(cur_val);
    }
  }
  smc_close(conn);
}
