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
  memset(ts->fail_safe_released, 0, sizeof(ts->fail_safe_released));
  memset(ts->has_last_target, 0, sizeof(ts->has_last_target));
  memset(ts->last_targets, 0, sizeof(ts->last_targets));
  memset(ts->detached, 0, sizeof(ts->detached));
  memset(ts->auto_active, 0, sizeof(ts->auto_active));
}

bool is_floor_entry(const fan_persisted_entry_t *e) {
  if (e == NULL || e->mode != FAN_ENTRY_MANUAL) return false;
  if (e->strategy == FAN_STRAT_FIXED) return false;
  if (e->kind == FAN_KIND_PERCENT && e->value >= 100.0) return false;
  return true;
}

bool is_auto_entry(const fan_persisted_entry_t *e) {
  return e != NULL && e->mode == FAN_ENTRY_AUTO;
}

bool is_thermal_managed_entry(const fan_persisted_entry_t *e) {
  return is_floor_entry(e) || is_auto_entry(e);
}

bool state_has_any_floor(const fan_persisted_state_t *cfg) {
  if (cfg == NULL) return false;
  for (int i = 0; i < SMC_MAX_FANS; i++) {
    if (cfg->present[i] && is_floor_entry(&cfg->entries[i])) return true;
  }
  return false;
}

bool state_has_any_thermal_managed(const fan_persisted_state_t *cfg) {
  if (cfg == NULL) return false;
  for (int i = 0; i < SMC_MAX_FANS; i++) {
    if (cfg->present[i] && is_thermal_managed_entry(&cfg->entries[i])) return true;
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

int compute_thermal_boost_rpm(double floor_rpm, double mn, double mx, bool has_temp, double temp_c,
                              double boost_start_c, double boost_full_c) {
  double clamped_floor = floor_rpm;
  if (clamped_floor < mn) clamped_floor = mn;
  if (clamped_floor > mx) clamped_floor = mx;
  double start_c = isfinite(boost_start_c) ? boost_start_c : FAN_DEFAULT_BOOST_TEMP_C;
  if (start_c < FAN_MIN_BOOST_TEMP_C) start_c = FAN_MIN_BOOST_TEMP_C;
  if (start_c > FAN_MAX_BOOST_TEMP_C) start_c = FAN_MAX_BOOST_TEMP_C;
  double full_c =
      isfinite(boost_full_c) ? boost_full_c : state_default_boost_full_for_start(start_c);
  if (full_c > FAN_MAX_BOOST_FULL_TEMP_C) full_c = FAN_MAX_BOOST_FULL_TEMP_C;
  if (full_c < start_c + FAN_MIN_BOOST_SPAN_C - 1e-9) {
    full_c = start_c + FAN_MIN_BOOST_SPAN_C;
  }
  if (!has_temp || !isfinite(temp_c) || mx <= mn || clamped_floor >= mx)
    return (int)(clamped_floor + 0.5);
  if (temp_c <= start_c) return (int)(clamped_floor + 0.5);
  if (temp_c >= full_c) return (int)(mx + 0.5);
  double ratio = (temp_c - start_c) / (full_c - start_c);
  double thermal_rpm = mn + ratio * (mx - mn);
  double target = thermal_rpm > clamped_floor ? thermal_rpm : clamped_floor;
  if (target > mx) target = mx;
  return (int)(target + 0.5);
}

int compute_floor_boost_rpm(double floor_rpm, double mn, double mx, bool has_temp, double temp_c) {
  return compute_thermal_boost_rpm(floor_rpm, mn, mx, has_temp, temp_c, TEMP_BOOST_START,
                                   TEMP_BOOST_FULL);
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

static bool should_release_on_failsafe(const thermal_state_t *ts, const fan_persisted_state_t *cfg,
                                       int idx) {
  if (!cfg->present[idx] || ts->detached[idx]) return false;
  const fan_persisted_entry_t *e = &cfg->entries[idx];
  return is_floor_entry(e) || (is_auto_entry(e) && ts->auto_active[idx]);
}

void run_thermal_floor_tick(thermal_state_t *ts, const char *state_path) {
  bool reloaded[SMC_MAX_FANS] = {false};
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
      if (prev_has_cfg && state_has_any_thermal_managed(&prev_cfg)) {
        io_connect_t rconn = 0;
        if (smc_open(&rconn, NULL, 0) == 0) {
          int rcount = smc_read_fan_count(rconn);
          int released = 0;
          for (int idx = 0; idx < rcount && idx < SMC_MAX_FANS; idx++) {
            if (!should_release_on_failsafe(ts, &prev_cfg, idx)) continue;
            if (smc_is_fan_manual(rconn, idx) && smc_set_fan_mode(rconn, idx, false, NULL, 0)) {
              ts->auto_active[idx] = false;
              ts->has_last_target[idx] = false;
              released++;
            }
          }
          smc_sync_ftst_if_all_auto(rconn, rcount);
          smc_close(rconn);
          fan_log("warning: state file missing or unreadable; released %d thermal-managed "
                  "fan(s) to auto",
                  released);
        }
      }
    }
    bool boost_changed = prev_has_cfg && ts->has_cfg &&
                         (fabs(state_resolve_boost_temp_c(&prev_cfg) -
                               state_resolve_boost_temp_c(&ts->cfg)) > 1e-6 ||
                          fabs(state_resolve_boost_full_temp_c(&prev_cfg) -
                               state_resolve_boost_full_temp_c(&ts->cfg)) > 1e-6);
    for (int i = 0; i < SMC_MAX_FANS; i++) {
      bool p_in = prev_has_cfg && prev_cfg.present[i];
      bool n_in = ts->has_cfg && ts->cfg.present[i];
      if (p_in != n_in ||
          (p_in && n_in && !state_entry_equal(&prev_cfg.entries[i], &ts->cfg.entries[i]))) {
        ts->has_last_target[i] = false;
        ts->detached[i] = false;
        ts->auto_active[i] = false;
        ts->fail_safe_released[i] = false;
        if (n_in) reloaded[i] = true;
      } else if (boost_changed && n_in && !ts->detached[i] &&
                 is_thermal_managed_entry(&ts->cfg.entries[i])) {
        reloaded[i] = true;
      }
    }
  }

  if (!ts->has_cfg || !state_has_any_thermal_managed(&ts->cfg)) {
    ts->has_ema = false;
    ts->temp_miss_count = 0;
    ts->temp_fail_safe_released = false;
    memset(ts->fail_safe_released, 0, sizeof(ts->fail_safe_released));
    memset(ts->auto_active, 0, sizeof(ts->auto_active));
    return;
  }

  io_connect_t conn = 0;
  char err[256] = {0};
  if (smc_open(&conn, err, sizeof(err)) != 0) {
    fan_log("thermal-boost tick error: %s", err);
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
      for (int idx = 0; idx < count && idx < SMC_MAX_FANS; idx++) {
        if (!should_release_on_failsafe(ts, &ts->cfg, idx)) continue;
        if (smc_is_fan_manual(conn, idx)) {
          if (smc_set_fan_mode(conn, idx, false, NULL, 0)) {
            ts->has_last_target[idx] = false;
            ts->auto_active[idx] = false;
            ts->fail_safe_released[idx] = true;
            released++;
          }
        }
      }
      smc_sync_ftst_if_all_auto(conn, count);
      ts->temp_fail_safe_released = true;
      fan_log("warning: temperature sensor unavailable for %d ticks; released %d thermal-managed "
              "fan(s) to auto",
              ts->temp_miss_count, released);
    }
    smc_close(conn);
    return;
  }

  double boost_start = state_resolve_boost_temp_c(&ts->cfg);
  double boost_full = state_resolve_boost_full_temp_c(&ts->cfg);
  double auto_release = boost_start - TEMP_AUTO_HYSTERESIS;
  bool any_auto_released = false;

  for (int idx = 0; idx < count && idx < SMC_MAX_FANS; idx++) {
    if (!ts->cfg.present[idx]) continue;
    const fan_persisted_entry_t *entry = &ts->cfg.entries[idx];
    if (!is_thermal_managed_entry(entry)) continue;

    char kmn[8], kmx[8], ktg[8];
    snprintf(kmn, sizeof(kmn), "F%XMn", idx);
    snprintf(kmx, sizeof(kmx), "F%XMx", idx);
    snprintf(ktg, sizeof(ktg), "F%XTg", idx);
    double mn = 0.0, mx = 0.0;
    if (!smc_read_key(conn, kmn, &mn, NULL, 0) || !smc_read_key(conn, kmx, &mx, NULL, 0)) continue;

    bool cur_manual = smc_is_fan_manual(conn, idx);
    double cur_tg = 0.0;
    bool has_cur_tg = smc_read_key_opt(conn, ktg, &cur_tg);
    bool fan_was_fail_safe = was_fail_safe || ts->fail_safe_released[idx];
    bool skip_detach = fan_was_fail_safe || reloaded[idx];

    if (is_auto_entry(entry)) {
      if (ts->detached[idx]) {
        ts->fail_safe_released[idx] = false;
        continue;
      }

      if (!ts->auto_active[idx]) {
        if (!skip_detach && cur_manual) {
          ts->detached[idx] = true;
          continue;
        }
        if (has_ema && ema_temp > boost_start) {
          int desired =
              compute_thermal_boost_rpm(mn, mn, mx, true, ema_temp, boost_start, boost_full);
          double cur_val = has_cur_tg ? cur_tg : -1.0;
          bool at_edge = (desired <= (int)(mn + 0.5)) || (desired >= (int)(mx + 0.5));
          double deadband = at_edge ? 5.0 : 60.0;
          if (!cur_manual || fabs((double)desired - cur_val) >= deadband) {
            if (smc_set_fan_mode(conn, idx, true, NULL, 0) &&
                smc_write_key(conn, ktg, (double)desired, NULL, 0)) {
              ts->auto_active[idx] = true;
              ts->has_last_target[idx] = true;
              ts->last_targets[idx] = (double)desired;
              ts->fail_safe_released[idx] = false;
            }
          } else {
            ts->auto_active[idx] = true;
            ts->has_last_target[idx] = true;
            ts->last_targets[idx] = round(cur_val);
            ts->fail_safe_released[idx] = false;
          }
        } else if (reloaded[idx] && cur_manual) {
          if (!has_ema || ema_temp <= auto_release) {
            if (smc_set_fan_mode(conn, idx, false, NULL, 0)) {
              ts->auto_active[idx] = false;
              ts->has_last_target[idx] = false;
              ts->fail_safe_released[idx] = false;
              any_auto_released = true;
            }
          } else {
            ts->auto_active[idx] = true;
            ts->has_last_target[idx] = true;
            ts->last_targets[idx] = has_cur_tg ? round(cur_tg) : round(mn);
            ts->fail_safe_released[idx] = false;
          }
        } else {
          ts->fail_safe_released[idx] = false;
        }
        continue;
      }

      double expected = ts->has_last_target[idx] ? ts->last_targets[idx] : mn;
      if (!skip_detach && (!cur_manual || (has_cur_tg && fabs(cur_tg - expected) > 35.0))) {
        ts->detached[idx] = true;
        ts->auto_active[idx] = false;
        ts->has_last_target[idx] = false;
        ts->fail_safe_released[idx] = false;
        continue;
      }

      if (!has_ema || ema_temp <= auto_release) {
        if (!cur_manual || smc_set_fan_mode(conn, idx, false, NULL, 0)) {
          ts->auto_active[idx] = false;
          ts->has_last_target[idx] = false;
          ts->fail_safe_released[idx] = false;
          if (cur_manual) any_auto_released = true;
        }
        continue;
      }

      int desired = compute_thermal_boost_rpm(mn, mn, mx, true, ema_temp, boost_start, boost_full);
      double cur_val = has_cur_tg ? cur_tg : -1.0;
      bool at_edge = (desired <= (int)(mn + 0.5)) || (desired >= (int)(mx + 0.5));
      double deadband = at_edge ? 5.0 : 60.0;
      if (fan_was_fail_safe || !cur_manual || fabs((double)desired - cur_val) >= deadband) {
        if (smc_set_fan_mode(conn, idx, true, NULL, 0) &&
            smc_write_key(conn, ktg, (double)desired, NULL, 0)) {
          ts->has_last_target[idx] = true;
          ts->last_targets[idx] = (double)desired;
          ts->fail_safe_released[idx] = false;
        }
      } else {
        if (reloaded[idx] || !ts->has_last_target[idx]) {
          ts->has_last_target[idx] = true;
          ts->last_targets[idx] = round(cur_val);
        }
        ts->fail_safe_released[idx] = false;
      }
      continue;
    }

    int floor_rpm = resolve_entry_base_rpm(entry, mn, mx);
    if ((double)floor_rpm >= mx - 1.0) continue;

    double expected = ts->has_last_target[idx] ? ts->last_targets[idx] : (double)floor_rpm;

    if (ts->detached[idx]) {
      if (cur_manual && has_cur_tg && fabs(cur_tg - (double)floor_rpm) <= 25.0) {
        ts->detached[idx] = false;
      } else {
        continue;
      }
    } else if (!skip_detach && (!cur_manual || (has_cur_tg && fabs(cur_tg - expected) > 35.0))) {
      ts->detached[idx] = true;
      continue;
    }

    int desired = compute_thermal_boost_rpm((double)floor_rpm, mn, mx, has_ema, ema_temp,
                                            boost_start, boost_full);
    double cur_val = has_cur_tg ? cur_tg : -1.0;
    bool at_edge = (desired <= floor_rpm) || (desired >= (int)(mx + 0.5));
    double deadband = at_edge ? 5.0 : 60.0;
    if (fan_was_fail_safe || !cur_manual || fabs((double)desired - cur_val) >= deadband) {
      if (smc_set_fan_mode(conn, idx, true, NULL, 0) &&
          smc_write_key(conn, ktg, (double)desired, NULL, 0)) {
        ts->has_last_target[idx] = true;
        ts->last_targets[idx] = (double)desired;
        ts->fail_safe_released[idx] = false;
      }
    } else {
      if (reloaded[idx] || !ts->has_last_target[idx]) {
        ts->has_last_target[idx] = true;
        ts->last_targets[idx] = round(cur_val);
      }
      ts->fail_safe_released[idx] = false;
    }
  }
  if (any_auto_released) smc_sync_ftst_if_all_auto(conn, count);
  smc_close(conn);
}
