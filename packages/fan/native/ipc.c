#include "ipc.h"

#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <libgen.h>
#include <math.h>
#include <poll.h>
#include <pwd.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#include "json_mini.h"
#include "smc.h"
#include "state_fs.h"

#ifdef FAN_TEST_BUILD
bool g_test_ipc_reject_peer = false;
void (*g_test_ipc_on_dispatch)(void *ud) = NULL;
void *g_test_ipc_on_dispatch_ud = NULL;
#endif

static void build_ipc_err(strbuf_t *sb, const char *code, const char *reason, const char *msg,
                          const char *path, const char *detail, const char *received, bool has_min,
                          int min_rpm, bool has_max, int max_rpm, bool has_fidx, int fidx,
                          bool has_midx, int midx) {
  sb_append(sb, "{\"ok\":false,\"code\":");
  sb_append_json_str(sb, code);
  sb_append(sb, ",\"reason\":");
  sb_append_json_str(sb, reason);
  sb_append(sb, ",\"message\":");
  sb_append_json_str(sb, msg);
  if (path != NULL) {
    sb_append(sb, ",\"path\":");
    sb_append_json_str(sb, path);
  }
  if (detail != NULL) {
    sb_append(sb, ",\"detail\":");
    sb_append_json_str(sb, detail);
  }
  if (received != NULL) {
    sb_append(sb, ",\"received\":");
    sb_append_json_str(sb, received);
  }
  if (has_min) sb_appendf(sb, ",\"minRpm\":%d", min_rpm);
  if (has_max) sb_appendf(sb, ",\"maxRpm\":%d", max_rpm);
  if (has_fidx) sb_appendf(sb, ",\"fanIndex\":%d", fidx);
  if (has_midx) sb_appendf(sb, ",\"maxIndex\":%d", midx);
  sb_append_char(sb, '}');
}

static void build_simple_err(strbuf_t *sb, const char *code, const char *reason, const char *msg) {
  build_ipc_err(sb, code, reason, msg, NULL, NULL, NULL, false, 0, false, 0, false, 0, false, 0);
}

static void build_boost_temp_err(strbuf_t *sb, const char *reason, const char *msg,
                                 const char *received, bool include_bounds, int min_c, int max_c) {
  sb_append(sb, "{\"ok\":false,\"code\":\"INVALID_TEMPERATURE\",\"reason\":");
  sb_append_json_str(sb, reason);
  sb_append(sb, ",\"message\":");
  sb_append_json_str(sb, msg);
  if (received != NULL) {
    sb_append(sb, ",\"received\":");
    sb_append_json_str(sb, received);
  }
  if (include_bounds) {
    sb_appendf(sb, ",\"minTempC\":%d,\"maxTempC\":%d", min_c, max_c);
  }
  sb_append_char(sb, '}');
}

static void format_temp_clean(char *buf, size_t cap, double val) {
  if (!isfinite(val) || fabs(val) > 1e12) {
    snprintf(buf, cap, "0");
    return;
  }
  double r = floor(val * 10.0 + (val >= 0.0 ? 0.5 : -0.5)) / 10.0;
  if (r == 0.0) r = 0.0;
  if (fabs(r - round(r)) < 1e-6) {
    snprintf(buf, cap, "%lld", (long long)llround(r));
  } else {
    snprintf(buf, cap, "%.1f", r);
  }
}

/* Format raw unnormalized out-of-range temperature without 0.1C rounding or truncation */
static void format_raw_temp(char *buf, size_t cap, double val) {
  if (!isfinite(val)) {
    snprintf(buf, cap, "0");
    return;
  }
  if (val == 0.0) val = 0.0;
  snprintf(buf, cap, "%.15g", val);
}

static void build_boost_range_err(strbuf_t *sb, double start_c, double full_c) {
  double suggested = state_default_boost_full_for_start(start_c);
  char s_buf[32], f_buf[32], sug_buf[32];
  format_temp_clean(s_buf, sizeof(s_buf), start_c);
  format_temp_clean(f_buf, sizeof(f_buf), full_c);
  format_temp_clean(sug_buf, sizeof(sug_buf), suggested);
  char msg[256];
  snprintf(msg, sizeof(msg),
           "起始阈值 (%s°C) 须比满速阈值 (%s°C) 至少低 %d°C, 请同时指定满速温度 (如 fan boost "
           "%s %s)",
           s_buf, f_buf, (int)FAN_MIN_BOOST_SPAN_C, s_buf, sug_buf);
  sb_append(sb, "{\"ok\":false,\"code\":\"INVALID_TEMPERATURE\",\"reason\":\"boost_range_invalid\""
                ",\"message\":");
  sb_append_json_str(sb, msg);
  sb_appendf(sb, ",\"startTempC\":%s,\"fullTempC\":%s,\"minSpanC\":%d}", s_buf, f_buf,
             (int)FAN_MIN_BOOST_SPAN_C);
}

static bool send_all_deadline(int fd, const char *buf, size_t len, double deadline) {
  size_t off = 0;
  while (off < len) {
    double rem = deadline - fan_monotonic_sec();
    if (rem <= 0.0) return false;
    struct pollfd pfd = {fd, POLLOUT, 0};
    int ms = (int)(rem * 1000.0);
    if (ms < 1) ms = 1;
    int pr = poll(&pfd, 1, ms);
    if (pr < 0) {
      if (errno == EINTR) continue;
      return false;
    }
    if (pr == 0) return false;
    ssize_t n = send(fd, buf + off, len - off, 0);
    if (n < 0) {
      if (errno == EINTR) continue;
      return false;
    }
    if (n == 0) return false;
    off += (size_t)n;
  }
  return true;
}

static void send_json_line(int fd, const strbuf_t *sb, double deadline) {
  if (sb->oom || sb->data == NULL) return;
  strbuf_t out;
  sb_init(&out);
  sb_append_mem(&out, sb->data, sb->len);
  sb_append_char(&out, '\n');
  if (!out.oom && out.data != NULL) {
    (void)send_all_deadline(fd, out.data, out.len, deadline);
  }
  sb_free(&out);
}

static bool is_authorized_peer(int fd) {
  uid_t peer_uid = (uid_t)-1;
  gid_t peer_gid = (gid_t)-1;
  if (getpeereid(fd, &peer_uid, &peer_gid) != 0) return false;
  uid_t self_euid = geteuid();
  if (self_euid != 0) {
    return peer_uid == self_euid;
  }
  if (peer_uid == 0) return true;
  struct group *admin_grp = getgrnam("admin");
  if (admin_grp == NULL) return false;
  if (peer_gid == admin_grp->gr_gid) return true;
  struct passwd *pw = getpwuid(peer_uid);
  if (pw == NULL || pw->pw_name == NULL) return false;
  if (admin_grp->gr_mem != NULL) {
    for (char **m = admin_grp->gr_mem; *m != NULL; m++) {
      if (strcmp(*m, pw->pw_name) == 0) return true;
    }
  }
  int stack_groups[64];
  int ngroups = 64;
  if (getgrouplist(pw->pw_name, (int)pw->pw_gid, stack_groups, &ngroups) >= 0) {
    for (int i = 0; i < ngroups; i++) {
      if ((gid_t)stack_groups[i] == admin_grp->gr_gid) return true;
    }
  } else if (ngroups > 64 && ngroups <= 4096) {
    int *dyn = calloc((size_t)ngroups, sizeof(int));
    if (dyn != NULL) {
      int actual = ngroups;
      if (getgrouplist(pw->pw_name, (int)pw->pw_gid, dyn, &actual) >= 0) {
        for (int i = 0; i < actual; i++) {
          if ((gid_t)dyn[i] == admin_grp->gr_gid) {
            free(dyn);
            return true;
          }
        }
      }
      free(dyn);
    }
  }
  return false;
}

typedef enum {
  BOOST_OP_KEEP = 0,
  BOOST_OP_SET,
  BOOST_OP_RESET,
} boost_temp_op_t;

typedef struct {
  smc_write_req_t reqs[SMC_MAX_FANS];
  size_t req_count;
  bool persist;
  bool reattach;
  bool has_update[SMC_MAX_FANS];
  fan_persisted_entry_t updates[SMC_MAX_FANS];
  boost_temp_op_t boost_op;
  double boost_temp_c;
  boost_temp_op_t boost_full_op;
  double boost_full_temp_c;
} validated_mutate_t;

static bool parse_strict_fan_key(const char *k, int *out_idx) {
  if (k == NULL || k[0] == '\0') return false;
  if (k[0] == '0') {
    if (k[1] != '\0') return false;
    *out_idx = 0;
    return true;
  }
  int val = 0;
  for (size_t i = 0; k[i] != '\0'; i++) {
    if (k[i] < '0' || k[i] > '9') return false;
    val = val * 10 + (k[i] - '0');
    if (val >= SMC_MAX_FANS) return false;
  }
  *out_idx = val;
  return true;
}

static bool validate_mutate_payload(const json_val_t *req, validated_mutate_t *out,
                                    strbuf_t *err_sb) {
  memset(out, 0, sizeof(*out));
  const json_val_t *pv = json_obj_get(req, "persist");
  if (pv == NULL || pv->type != JSON_BOOL) {
    build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                     "IPC mutate requires boolean persist");
    return false;
  }
  out->persist = pv->u.b;

  const json_val_t *rv = json_obj_get(req, "reattach");
  if (rv != NULL) {
    if (rv->type != JSON_BOOL || (rv->u.b && out->persist)) {
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                       "IPC mutate reattach flag is invalid");
      return false;
    }
    out->reattach = rv->u.b;
  }

  const json_val_t *btv = json_obj_get(req, "boostTempC");
  if (btv != NULL) {
    if (!out->persist) {
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                       "IPC persist=false must not include boostTempC");
      return false;
    }
    if (btv->type == JSON_NULL) {
      out->boost_op = BOOST_OP_RESET;
    } else {
      double bt = 0.0;
      if (!json_as_double(btv, &bt)) {
        build_boost_temp_err(err_sb, "invalid_boost_temp",
                             "积极散热阈值必须为合法摄氏温度数字 (允许 30-85°C)", NULL, true,
                             (int)FAN_MIN_BOOST_TEMP_C, (int)FAN_MAX_BOOST_TEMP_C);
        return false;
      }
      if (!state_is_valid_boost_temp_c(bt)) {
        char rbuf[64], msg[160];
        format_raw_temp(rbuf, sizeof(rbuf), bt);
        snprintf(msg, sizeof(msg), "积极散热阈值 %s°C 超出允许范围 %d-%d°C", rbuf,
                 (int)FAN_MIN_BOOST_TEMP_C, (int)FAN_MAX_BOOST_TEMP_C);
        build_boost_temp_err(err_sb, "boost_temp_out_of_range", msg, rbuf, true,
                             (int)FAN_MIN_BOOST_TEMP_C, (int)FAN_MAX_BOOST_TEMP_C);
        return false;
      }
      out->boost_op = BOOST_OP_SET;
      out->boost_temp_c = state_normalize_boost_temp_c(bt);
    }
  }

  const json_val_t *bftv = json_obj_get(req, "boostFullTempC");
  if (bftv != NULL) {
    if (!out->persist) {
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                       "IPC persist=false must not include boostFullTempC");
      return false;
    }
    if (bftv->type == JSON_NULL) {
      out->boost_full_op = BOOST_OP_RESET;
    } else {
      double bft = 0.0;
      if (!json_as_double(bftv, &bft)) {
        build_boost_temp_err(err_sb, "invalid_boost_temp",
                             "满速散热阈值必须为合法摄氏温度数字 (允许 35-95°C)", NULL, true,
                             (int)FAN_MIN_BOOST_FULL_TEMP_C, (int)FAN_MAX_BOOST_FULL_TEMP_C);
        return false;
      }
      if (!state_is_valid_boost_full_temp_c(bft)) {
        char rbuf[64], msg[160];
        format_raw_temp(rbuf, sizeof(rbuf), bft);
        snprintf(msg, sizeof(msg), "满速散热阈值 %s°C 超出允许范围 %d-%d°C", rbuf,
                 (int)FAN_MIN_BOOST_FULL_TEMP_C, (int)FAN_MAX_BOOST_FULL_TEMP_C);
        build_boost_temp_err(err_sb, "boost_temp_out_of_range", msg, rbuf, true,
                             (int)FAN_MIN_BOOST_FULL_TEMP_C, (int)FAN_MAX_BOOST_FULL_TEMP_C);
        return false;
      }
      out->boost_full_op = BOOST_OP_SET;
      out->boost_full_temp_c = state_normalize_boost_temp_c(bft);
    }
  }

  bool has_boost_change = out->boost_op != BOOST_OP_KEEP || out->boost_full_op != BOOST_OP_KEEP;
  const json_val_t *arr = json_obj_get(req, "requests");
  if (arr == NULL || arr->type != JSON_ARRAY || arr->u.arr.len > SMC_MAX_FANS ||
      (!has_boost_change && arr->u.arr.len == 0)) {
    build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                     has_boost_change ? "IPC mutate allows at most 16 requests"
                                      : "IPC mutate requires 1..16 requests");
    return false;
  }

  bool seen[SMC_MAX_FANS] = {false};
  bool req_is_manual[SMC_MAX_FANS] = {false};
  static const char *const k_auto[] = {"kind", "fanIndex"};
  static const char *const k_manual[] = {"kind", "fanIndex", "targetRpm"};

  for (size_t i = 0; i < arr->u.arr.len; i++) {
    const json_val_t *item = arr->u.arr.items[i];
    if (item == NULL || item->type != JSON_OBJECT) {
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                       "IPC request entry must be object");
      return false;
    }
    int64_t fidx = -1;
    const json_val_t *fv = json_obj_get(item, "fanIndex");
    if (!json_as_int64(fv, &fidx) || fidx < 0 || fidx >= SMC_MAX_FANS) {
      char msg[128];
      snprintf(msg, sizeof(msg), "无效的风扇编号 %lld", (long long)fidx);
      build_ipc_err(err_sb, "INVALID_FAN_INDEX", "invalid_fan_index", msg, NULL, NULL, NULL, false,
                    0, false, 0, fv != NULL && fv->type == JSON_NUMBER && fv->u.n.is_int, (int)fidx,
                    false, 0);
      return false;
    }
    if (seen[fidx]) {
      char msg[128];
      snprintf(msg, sizeof(msg), "Duplicate fanIndex %lld", (long long)fidx);
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed", msg);
      return false;
    }
    seen[fidx] = true;
    const char *kind = json_as_str(json_obj_get(item, "kind"));
    if (kind == NULL) {
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed", "Unsupported request kind");
      return false;
    }
    out->reqs[out->req_count].fan_index = (int)fidx;
    if (strcmp(kind, "auto") == 0) {
      if (!json_obj_has_only_keys(item, k_auto, 2) || item->u.obj.len != 2) {
        build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                         "Unexpected keys in auto request");
        return false;
      }
      out->reqs[out->req_count].is_manual = false;
      out->reqs[out->req_count].target_rpm = 0.0;
      req_is_manual[fidx] = false;
    } else if (strcmp(kind, "manual") == 0) {
      if (!json_obj_has_only_keys(item, k_manual, 3) || item->u.obj.len != 3) {
        build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                         "Unexpected keys in manual request");
        return false;
      }
      double rpm = 0.0;
      if (!json_as_double(json_obj_get(item, "targetRpm"), &rpm) || rpm <= 0.0) {
        char msg[128], rbuf[64];
        snprintf(rbuf, sizeof(rbuf), "%.2f", rpm);
        snprintf(msg, sizeof(msg), "RPM 必须为正数 (收到 %s)", rbuf);
        build_ipc_err(err_sb, "INVALID_SPEED", "invalid_rpm", msg, NULL, NULL, rbuf, false, 0,
                      false, 0, false, 0, false, 0);
        return false;
      }
      out->reqs[out->req_count].is_manual = true;
      out->reqs[out->req_count].target_rpm = rpm;
      req_is_manual[fidx] = true;
    } else {
      char msg[128];
      snprintf(msg, sizeof(msg), "Unsupported request kind: %s", kind);
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed", msg);
      return false;
    }
    out->req_count++;
  }

  const json_val_t *upds = json_obj_get(req, "updates");
  if (out->persist) {
    if (out->req_count == 0) {
      if (upds != NULL && upds->type != JSON_NULL &&
          (upds->type != JSON_OBJECT || upds->u.obj.len != 0)) {
        build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                         "IPC updates keys must match requests");
        return false;
      }
      return true;
    }
    if (upds == NULL || upds->type != JSON_OBJECT || upds->u.obj.len == 0) {
      build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                       "IPC persist=true requires non-empty updates");
      return false;
    }
    for (size_t i = 0; i < upds->u.obj.len; i++) {
      const char *k = upds->u.obj.entries[i].key;
      int idx = -1;
      if (!parse_strict_fan_key(k, &idx) || !seen[idx]) {
        build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                         "IPC updates keys must match requests");
        return false;
      }
      fan_persisted_entry_t entry;
      if (!parse_persisted_entry_json(upds->u.obj.entries[i].val, &entry)) {
        char msg[128];
        snprintf(msg, sizeof(msg), "Invalid persisted update entry for fan %s", k);
        build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed", msg);
        return false;
      }
      bool entry_manual = (entry.mode == FAN_ENTRY_MANUAL);
      if (entry_manual != req_is_manual[idx]) {
        char msg[128];
        snprintf(msg, sizeof(msg), "Mode mismatch between request and update for fan %s", k);
        build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed", msg);
        return false;
      }
      if (entry.mode == FAN_ENTRY_MANUAL && entry.kind == FAN_KIND_RPM) {
        entry.value = floor(entry.value * 100.0 + 0.5) / 100.0;
      }
      out->has_update[idx] = true;
      out->updates[idx] = entry;
    }
  } else if (upds != NULL && upds->type != JSON_NULL) {
    build_simple_err(err_sb, "DAEMON_FAILED", "daemon_failed",
                     "IPC persist=false must not include updates");
    return false;
  }
  return true;
}

static int clamp_rpm_to_int(double v) {
  if (!isfinite(v)) return 0;
  if (v > 1000000.0) return 1000000;
  if (v < -1000000.0) return -1000000;
  return (int)llround(v);
}

static void build_speed_out_of_range(strbuf_t *sb, double rpm, double mn, double mx) {
  int r_int = clamp_rpm_to_int(rpm);
  int mn_int = clamp_rpm_to_int(mn);
  int mx_int = clamp_rpm_to_int(mx);
  char msg[160], rec[32];
  snprintf(rec, sizeof(rec), "%d", r_int);
  snprintf(msg, sizeof(msg), "目标转速 %d RPM 超出允许范围 %d-%d", r_int, mn_int, mx_int);
  build_ipc_err(sb, "INVALID_SPEED", "speed_out_of_range", msg, NULL, NULL, rec, true, mn_int, true,
                mx_int, false, 0, false, 0);
}

static void handle_mutate(ipc_server_t *srv, const json_val_t *req, strbuf_t *resp) {
  validated_mutate_t v;
  if (!validate_mutate_payload(req, &v, resp)) return;

  if (pthread_mutex_lock(srv->smc_lock) != 0) {
    build_simple_err(resp, "SMC_UNAVAILABLE", "smc_timeout", "守护 SMC 锁争用超时");
    return;
  }

  io_connect_t conn = 0;
  bool conn_open = false;
  bool success = false;
  fan_persisted_state_t existing;
  fan_persisted_state_t merged;
  memset(&existing, 0, sizeof(existing));
  memset(&merged, 0, sizeof(merged));
  smc_fan_snapshot_t after[SMC_MAX_FANS];
  int count = 0;
  double temp_c = 0.0;
  bool has_temp = false;

  bool is_sleeping = srv->sleeping_flag != NULL && atomic_load(srv->sleeping_flag);
  bool is_suspended = srv->suspended_flag != NULL && atomic_load(srv->suspended_flag);
  bool wants_manual = false;
  for (size_t i = 0; i < v.req_count; i++) {
    if (v.reqs[i].is_manual) {
      wants_manual = true;
      break;
    }
  }
  if (is_sleeping) {
    build_simple_err(resp, "DAEMON_FAILED", "daemon_suspended",
                     "系统正在进入睡眠, 守护已暂停写入, 请待唤醒后重试");
    goto cleanup;
  }
  if (is_suspended && wants_manual) {
    build_simple_err(resp, "DAEMON_FAILED", "daemon_suspended",
                     "系统处于合盖或后台唤醒暂停态, 拒绝手动锁速以维持系统自动散热");
    goto cleanup;
  }

  bool existing_loaded = false;
  if (v.persist) {
    char ec[64] = {0}, em[512] = {0};
    if (!read_and_validate_state(srv->state_path, &existing, &existing_loaded, ec, sizeof(ec), em,
                                 sizeof(em))) {
      build_ipc_err(resp, ec[0] ? ec : "STATE_CORRUPT", "state_corrupt",
                    em[0] ? em : "状态文件异常", srv->state_path, NULL, NULL, false, 0, false, 0,
                    false, 0, false, 0);
      goto cleanup;
    }
  } else if (v.reattach) {
    bool ex_exists = false;
    if (read_and_validate_state(srv->state_path, &existing, &ex_exists, NULL, 0, NULL, 0) &&
        ex_exists) {
      existing_loaded = true;
    } else {
      memset(&existing, 0, sizeof(existing));
    }
  }

  merged = existing;
  if (v.persist) {
    format_utc_iso8601(merged.updated_at);
    for (int i = 0; i < SMC_MAX_FANS; i++) {
      if (v.has_update[i]) {
        merged.present[i] = true;
        merged.entries[i] = v.updates[i];
      }
    }
    double prev_resolved_full = state_resolve_boost_full_temp_c(&existing);
    if (v.boost_op == BOOST_OP_SET) {
      merged.has_boost_temp_c = true;
      merged.boost_temp_c = v.boost_temp_c;
    } else if (v.boost_op == BOOST_OP_RESET) {
      merged.has_boost_temp_c = false;
      merged.boost_temp_c = 0.0;
    }
    if (v.boost_full_op == BOOST_OP_SET) {
      merged.has_boost_full_temp_c = true;
      merged.boost_full_temp_c = v.boost_full_temp_c;
    } else if (v.boost_full_op == BOOST_OP_RESET) {
      merged.has_boost_full_temp_c = false;
      merged.boost_full_temp_c = 0.0;
    } else if (v.boost_op == BOOST_OP_SET && !merged.has_boost_full_temp_c &&
               fabs(prev_resolved_full - FAN_DEFAULT_BOOST_FULL_TEMP_C) > 1e-6) {
      /* Preserve legacy @iyowei/fan@1.8.0 derived full temp when only updating start temp */
      merged.has_boost_full_temp_c = true;
      merged.boost_full_temp_c = prev_resolved_full;
    }
    if (v.boost_op != BOOST_OP_KEEP || v.boost_full_op != BOOST_OP_KEEP) {
      double target_start =
          merged.has_boost_temp_c ? merged.boost_temp_c : FAN_DEFAULT_BOOST_TEMP_C;
      double target_full =
          merged.has_boost_full_temp_c ? merged.boost_full_temp_c : FAN_DEFAULT_BOOST_FULL_TEMP_C;
      if (target_full < target_start + FAN_MIN_BOOST_SPAN_C - 1e-9) {
        build_boost_range_err(resp, target_start, target_full);
        goto cleanup;
      }
    }
  }

  if (srv->mock_smc) {
    /* Self-test mock hardware mode (2 fans, 1200..6000 RPM) without touching AppleSMC */
    count = 2;
    after[0] = (smc_fan_snapshot_t){0, 2400.0, 2400.0, 1200.0, 6000.0, false, 25.0};
    after[1] = (smc_fan_snapshot_t){1, 2400.0, 2400.0, 1200.0, 6000.0, false, 25.0};
    for (size_t i = 0; i < v.req_count; i++) {
      int idx = v.reqs[i].fan_index;
      if (idx < 0 || idx >= 2) {
        char msg[128];
        snprintf(msg, sizeof(msg), "无效的风扇编号 %d (可用范围: 0..1)", idx);
        build_ipc_err(resp, "INVALID_FAN_INDEX", "invalid_fan_index", msg, NULL, NULL, NULL, false,
                      0, false, 0, true, idx, true, 1);
        goto cleanup;
      }
      if (v.reqs[i].is_manual) {
        if (v.reqs[i].target_rpm < 1199.0 || v.reqs[i].target_rpm > 6001.0) {
          build_speed_out_of_range(resp, v.reqs[i].target_rpm, 1200.0, 6000.0);
          goto cleanup;
        }
        after[idx].is_manual = true;
        after[idx].target_rpm = v.reqs[i].target_rpm;
        after[idx].actual_rpm = v.reqs[i].target_rpm;
        after[idx].percent = (after[idx].actual_rpm - 1200.0) / 4800.0 * 100.0;
      }
    }
    if (v.persist) {
      char werr[256] = {0};
      if (!write_persisted_state_atomic(srv->state_path, &merged, werr, sizeof(werr))) {
        char msg[384];
        snprintf(msg, sizeof(msg), "写入持久化状态失败: %s (已回滚硬件风扇状态)", werr);
        build_simple_err(resp, "DAEMON_FAILED", "daemon_failed", msg);
        goto cleanup;
      }
    }
    has_temp = true;
    temp_c = 52.5;
    success = true;
    goto cleanup;
  }

  char err[256] = {0};
  if (smc_open(&conn, err, sizeof(err)) != 0) {
    build_ipc_err(resp, "SMC_COMMAND_FAILED", "smc_command_failed", err, NULL, err, NULL, false, 0,
                  false, 0, false, 0, false, 0);
    goto cleanup;
  }
  conn_open = true;

  count = smc_read_fan_count(conn);
  if (count <= 0) {
    build_simple_err(resp, "SMC_UNAVAILABLE", "no_fans", "未检测到受控风扇");
    goto cleanup;
  }

  has_temp =
      read_best_hotspot_temp(conn, srv->thermal ? &srv->thermal->temp_cache : NULL, &temp_c) &&
      temp_c > 0.0 && temp_c <= 125.0;
  double eff_boost = state_resolve_boost_temp_c(v.persist ? &merged : &existing);
  double eff_full = state_resolve_boost_full_temp_c(v.persist ? &merged : &existing);

  smc_write_req_t bounded[SMC_MAX_FANS];
  smc_write_req_t prev[SMC_MAX_FANS];
  bool auto_boosted[SMC_MAX_FANS] = {false};
  size_t write_count = 0;

  if (v.req_count > 0) {
    for (size_t i = 0; i < v.req_count; i++) {
      int idx = v.reqs[i].fan_index;
      if (idx < 0 || idx >= count) {
        char msg[128];
        snprintf(msg, sizeof(msg), "无效的风扇编号 %d (可用范围: 0..%d)", idx, count - 1);
        build_ipc_err(resp, "INVALID_FAN_INDEX", "invalid_fan_index", msg, NULL, NULL, NULL, false,
                      0, false, 0, true, idx, true, count - 1);
        goto cleanup;
      }
      smc_fan_snapshot_t psnap;
      if (!smc_read_fan_snapshot(conn, idx, &psnap, err, sizeof(err))) {
        char msg[320];
        snprintf(msg, sizeof(msg), "AppleSMC 写入失败: %s", err);
        build_ipc_err(resp, "SMC_COMMAND_FAILED", "smc_command_failed", msg, NULL, err, NULL, false,
                      0, false, 0, false, 0, false, 0);
        goto cleanup;
      }
      prev[i].fan_index = idx;
      prev[i].is_manual = psnap.is_manual;
      prev[i].target_rpm = psnap.target_rpm;

      double mn = psnap.min_rpm, mx = psnap.max_rpm;
      const fan_persisted_entry_t *pe = NULL;
      if (v.persist && v.has_update[idx]) {
        pe = &v.updates[idx];
      } else if (v.reattach && existing.present[idx]) {
        pe = &existing.entries[idx];
      }

      if (!v.reqs[i].is_manual) {
        if (!is_suspended && has_temp && pe != NULL && is_auto_entry(pe) && temp_c > eff_boost) {
          int desired = compute_thermal_boost_rpm(mn, mn, mx, true, temp_c, eff_boost, eff_full);
          bounded[i].fan_index = idx;
          bounded[i].is_manual = true;
          bounded[i].target_rpm = (double)desired;
          auto_boosted[idx] = true;
        } else {
          bounded[i] = v.reqs[i];
        }
        continue;
      }
      double rpm = v.reqs[i].target_rpm;
      if (rpm < mn - 1.0 || rpm > mx + 1.0) {
        build_speed_out_of_range(resp, rpm, mn, mx);
        goto cleanup;
      }
      if (v.persist && v.has_update[idx] && v.updates[idx].mode == FAN_ENTRY_MANUAL &&
          v.updates[idx].kind == FAN_KIND_RPM) {
        double uval = v.updates[idx].value;
        if (uval < mn - 1.0 || uval > mx + 1.0) {
          build_speed_out_of_range(resp, uval, mn, mx);
          goto cleanup;
        }
        if (uval < mn) uval = mn;
        if (uval > mx) uval = mx;
        v.updates[idx].value = floor(uval * 100.0 + 0.5) / 100.0;
        merged.entries[idx].value = v.updates[idx].value;
      }
      double clamped = rpm < mn ? mn : (rpm > mx ? mx : rpm);
      if (!is_suspended && has_temp && pe != NULL && is_floor_entry(pe) && temp_c > eff_boost) {
        int desired = compute_thermal_boost_rpm(clamped, mn, mx, true, temp_c, eff_boost, eff_full);
        if ((double)desired > clamped) clamped = (double)desired;
      }
      bounded[i].fan_index = idx;
      bounded[i].is_manual = true;
      bounded[i].target_rpm = clamped;
    }
    write_count = v.req_count;
  } else if (!is_suspended && has_temp) {
    for (int idx = 0; idx < count && idx < SMC_MAX_FANS; idx++) {
      if (!merged.present[idx] || !is_thermal_managed_entry(&merged.entries[idx])) continue;
      if (srv->thermal != NULL && srv->thermal->detached[idx]) continue;
      smc_fan_snapshot_t psnap;
      if (!smc_read_fan_snapshot(conn, idx, &psnap, err, sizeof(err))) continue;
      const fan_persisted_entry_t *pe = &merged.entries[idx];
      bool fan_fail_safe = srv->thermal != NULL && (srv->thermal->temp_fail_safe_released ||
                                                    srv->thermal->fail_safe_released[idx]);
      if (is_auto_entry(pe)) {
        bool was_auto_active = srv->thermal != NULL && srv->thermal->auto_active[idx];
        if (temp_c > eff_boost) {
          if (!psnap.is_manual || was_auto_active) {
            int desired = compute_thermal_boost_rpm(psnap.min_rpm, psnap.min_rpm, psnap.max_rpm,
                                                    true, temp_c, eff_boost, eff_full);
            if (!psnap.is_manual || fabs(psnap.target_rpm - (double)desired) >= 1.0) {
              prev[write_count] = (smc_write_req_t){idx, psnap.is_manual, psnap.target_rpm};
              bounded[write_count] = (smc_write_req_t){idx, true, (double)desired};
              auto_boosted[idx] = true;
              write_count++;
            }
          }
        } else if (was_auto_active && psnap.is_manual &&
                   temp_c <= eff_boost - TEMP_AUTO_HYSTERESIS) {
          prev[write_count] = (smc_write_req_t){idx, psnap.is_manual, psnap.target_rpm};
          bounded[write_count] = (smc_write_req_t){idx, false, 0.0};
          auto_boosted[idx] = false;
          write_count++;
        } else if (was_auto_active && psnap.is_manual) {
          int desired = (int)(psnap.min_rpm + 0.5);
          if (fabs(psnap.target_rpm - (double)desired) >= 1.0) {
            prev[write_count] = (smc_write_req_t){idx, psnap.is_manual, psnap.target_rpm};
            bounded[write_count] = (smc_write_req_t){idx, true, (double)desired};
            auto_boosted[idx] = true;
            write_count++;
          }
        }
      } else if (is_floor_entry(pe) && (psnap.is_manual || fan_fail_safe)) {
        int base_rpm = resolve_entry_base_rpm(pe, psnap.min_rpm, psnap.max_rpm);
        int desired = compute_thermal_boost_rpm((double)base_rpm, psnap.min_rpm, psnap.max_rpm,
                                                true, temp_c, eff_boost, eff_full);
        if (!psnap.is_manual || fabs(psnap.target_rpm - (double)desired) >= 1.0) {
          prev[write_count] = (smc_write_req_t){idx, psnap.is_manual, psnap.target_rpm};
          bounded[write_count] = (smc_write_req_t){idx, true, (double)desired};
          write_count++;
        }
      }
    }
  }

  if (write_count > 0 && !smc_apply_writes(conn, bounded, write_count, err, sizeof(err))) {
    char rberr[256] = {0};
    bool rb_ok = smc_apply_writes(conn, prev, write_count, rberr, sizeof(rberr));
    char msg[600];
    if (rb_ok) {
      snprintf(msg, sizeof(msg), "AppleSMC 写入失败: %s (已回滚硬件风扇状态)", err);
    } else {
      snprintf(msg, sizeof(msg), "AppleSMC 写入失败: %s (硬件回滚失败: %s)", err, rberr);
    }
    build_ipc_err(resp, "SMC_COMMAND_FAILED", "smc_command_failed", msg, NULL, err, NULL, false, 0,
                  false, 0, false, 0, false, 0);
    goto cleanup;
  }

  for (int i = 0; i < count; i++) {
    if (!smc_read_fan_snapshot(conn, i, &after[i], err, sizeof(err))) {
      char rberr[256] = {0};
      bool rb_ok =
          write_count == 0 || smc_apply_writes(conn, prev, write_count, rberr, sizeof(rberr));
      char msg[600];
      if (rb_ok) {
        snprintf(msg, sizeof(msg), "AppleSMC 读取失败: %s (已回滚硬件风扇状态)", err);
      } else {
        snprintf(msg, sizeof(msg), "AppleSMC 读取失败: %s (硬件回滚失败: %s)", err, rberr);
      }
      build_ipc_err(resp, "SMC_COMMAND_FAILED", "smc_command_failed", msg, NULL, err, NULL, false,
                    0, false, 0, false, 0, false, 0);
      goto cleanup;
    }
  }

  if (v.persist) {
    char werr[256] = {0};
    if (!write_persisted_state_atomic(srv->state_path, &merged, werr, sizeof(werr))) {
      char rberr[256] = {0};
      bool rb_ok =
          write_count == 0 || smc_apply_writes(conn, prev, write_count, rberr, sizeof(rberr));
      char msg[600];
      if (rb_ok) {
        snprintf(msg, sizeof(msg), "写入持久化状态失败: %s (已回滚硬件风扇状态)", werr);
      } else {
        snprintf(msg, sizeof(msg), "写入持久化状态失败: %s (硬件转速已改变但回滚失败: %s)", werr,
                 rberr);
      }
      build_simple_err(resp, "DAEMON_FAILED", "daemon_failed", msg);
      goto cleanup;
    }
    if (srv->thermal != NULL) {
      int64_t mns = 0;
      srv->thermal->has_mtime = stat_mtime_ns(srv->state_path, &mns);
      srv->thermal->mtime_ns = mns;
      srv->thermal->has_cfg = true;
      srv->thermal->cfg = merged;
      if (has_temp) {
        srv->thermal->has_ema = true;
        srv->thermal->ema_temp = temp_c;
        srv->thermal->temp_miss_count = 0;
        srv->thermal->temp_fail_safe_released = false;
      }
      for (size_t i = 0; i < write_count; i++) {
        int fidx = bounded[i].fan_index;
        srv->thermal->detached[fidx] = false;
        srv->thermal->fail_safe_released[fidx] = false;
        srv->thermal->auto_active[fidx] = auto_boosted[fidx];
        if (bounded[i].is_manual) {
          srv->thermal->has_last_target[fidx] = true;
          srv->thermal->last_targets[fidx] = bounded[i].target_rpm;
        } else {
          srv->thermal->has_last_target[fidx] = false;
        }
      }
    }
  } else if (srv->thermal != NULL) {
    if (v.reattach) {
      if (existing_loaded) {
        int64_t mns = 0;
        srv->thermal->has_mtime = stat_mtime_ns(srv->state_path, &mns);
        srv->thermal->mtime_ns = mns;
        srv->thermal->has_cfg = true;
        srv->thermal->cfg = existing;
      }
      if (has_temp) {
        srv->thermal->has_ema = true;
        srv->thermal->ema_temp = temp_c;
        srv->thermal->temp_miss_count = 0;
        srv->thermal->temp_fail_safe_released = false;
      }
    }
    for (size_t i = 0; i < write_count; i++) {
      int fidx = bounded[i].fan_index;
      srv->thermal->fail_safe_released[fidx] = false;
      if (v.reattach) {
        srv->thermal->detached[fidx] = false;
        srv->thermal->auto_active[fidx] = auto_boosted[fidx];
        if (bounded[i].is_manual) {
          srv->thermal->has_last_target[fidx] = true;
          srv->thermal->last_targets[fidx] = bounded[i].target_rpm;
        } else {
          srv->thermal->has_last_target[fidx] = false;
        }
      } else {
        srv->thermal->detached[fidx] = true;
        srv->thermal->auto_active[fidx] = false;
        srv->thermal->has_last_target[fidx] = false;
      }
    }
  }
  success = true;

cleanup:
  if (conn_open) smc_close(conn);
  pthread_mutex_unlock(srv->smc_lock);
  if (!success) return;

  sb_append(resp, "{\"ok\":true,\"fans\":");
  sb_append_fans_array(resp, after, (size_t)count);
  sb_appendf(resp, ",\"didPersist\":%s", v.persist ? "true" : "false");
  if (has_temp) {
    sb_append(resp, ",\"hotspotTempC\":");
    sb_append_json_num_1dp(resp, temp_c);
  }
  if (v.persist) {
    sb_append(resp, ",\"persisted\":");
    serialize_persisted_state(&merged, resp, false);
  }
  sb_append_char(resp, '}');
}

static void dispatch_request(ipc_server_t *srv, const json_val_t *req, strbuf_t *resp) {
  static const char *const k_top[] = {"v",       "op",       "requests",   "persist",
                                      "updates", "reattach", "boostTempC", "boostFullTempC"};
  if (req == NULL || req->type != JSON_OBJECT) {
    build_simple_err(resp, "DAEMON_FAILED", "daemon_failed", "IPC payload must be JSON object");
    return;
  }
  if (!json_obj_has_only_keys(req, k_top, 8)) {
    build_simple_err(resp, "DAEMON_FAILED", "daemon_failed",
                     "IPC payload contains disallowed keys");
    return;
  }
  int64_t ver = 0;
  if (!json_as_int64(json_obj_get(req, "v"), &ver) || ver != IPC_PROTOCOL_VERSION) {
    build_simple_err(resp, "DAEMON_FAILED", "daemon_failed", "Unsupported IPC protocol version");
    return;
  }
  const char *op = json_as_str(json_obj_get(req, "op"));
  if (op == NULL) {
    build_simple_err(resp, "DAEMON_FAILED", "daemon_failed", "Unsupported IPC op");
    return;
  }
  if (strcmp(op, "ping") == 0) {
    static const char *const k_ping[] = {"v", "op"};
    if (!json_obj_has_only_keys(req, k_ping, 2) || req->u.obj.len != 2) {
      build_simple_err(resp, "DAEMON_FAILED", "daemon_failed", "Unexpected keys in ping request");
      return;
    }
    sb_appendf(resp, "{\"ok\":true,\"v\":%d,\"pid\":%d}", IPC_PROTOCOL_VERSION, (int)getpid());
    return;
  }
  if (strcmp(op, "mutate") == 0) {
    handle_mutate(srv, req, resp);
    return;
  }
  char msg[128];
  snprintf(msg, sizeof(msg), "Unsupported IPC op: %s", op);
  build_simple_err(resp, "DAEMON_FAILED", "daemon_failed", msg);
}

static void handle_connection(ipc_server_t *srv, int cfd) {
  int nosig = 1;
  (void)setsockopt(cfd, SOL_SOCKET, SO_NOSIGPIPE, &nosig, sizeof(nosig));
  double deadline = fan_monotonic_sec() + IPC_CONN_TIMEOUT_SEC;
  strbuf_t resp;
  sb_init(&resp);

  if (
#ifdef FAN_TEST_BUILD
      g_test_ipc_reject_peer ||
#endif
      !is_authorized_peer(cfd)) {
    build_simple_err(&resp, "PERMISSION_DENIED", "ipc_unauthorized", "未授权的本地 IPC 调用方");
    send_json_line(cfd, &resp, deadline);
    sb_free(&resp);
    return;
  }

  char buf[MAX_IPC_REQUEST_BYTES + 1];
  size_t total = 0;
  bool got_nl = false;
  while (true) {
    double rem = deadline - fan_monotonic_sec();
    if (rem <= 0.0) {
      build_simple_err(&resp, "DAEMON_FAILED", "daemon_failed", "IPC request timed out");
      send_json_line(cfd, &resp, fan_monotonic_sec() + 0.5);
      sb_free(&resp);
      return;
    }
    struct pollfd pfd = {cfd, POLLIN, 0};
    int ms = (int)(rem * 1000.0);
    if (ms < 1) ms = 1;
    int pr = poll(&pfd, 1, ms);
    if (pr < 0) {
      if (errno == EINTR) continue;
      sb_free(&resp);
      return;
    }
    if (pr == 0) {
      build_simple_err(&resp, "DAEMON_FAILED", "daemon_failed", "IPC request timed out");
      send_json_line(cfd, &resp, fan_monotonic_sec() + 0.5);
      sb_free(&resp);
      return;
    }
    char chunk[4096];
    ssize_t n = recv(cfd, chunk, sizeof(chunk), 0);
    if (n < 0) {
      if (errno == EINTR) continue;
      sb_free(&resp);
      return;
    }
    if (n == 0) break;
    if (total + (size_t)n > MAX_IPC_REQUEST_BYTES) {
      build_simple_err(&resp, "DAEMON_FAILED", "daemon_failed", "IPC request exceeds maximum size");
      send_json_line(cfd, &resp, fan_monotonic_sec() + 0.5);
      sb_free(&resp);
      return;
    }
    memcpy(buf + total, chunk, (size_t)n);
    total += (size_t)n;
    if (memchr(chunk, '\n', (size_t)n) != NULL) {
      got_nl = true;
      break;
    }
  }
  (void)got_nl;
  buf[total] = '\0';
  char *nl = strchr(buf, '\n');
  if (nl != NULL) *nl = '\0';
  size_t rlen = strlen(buf);
  while (rlen > 0 && (buf[rlen - 1] == '\r' || buf[rlen - 1] == ' ' || buf[rlen - 1] == '\t')) {
    buf[--rlen] = '\0';
  }
  const char *start = buf;
  while (*start == ' ' || *start == '\t')
    start++;

  if (*start == '\0') {
    build_simple_err(&resp, "DAEMON_FAILED", "daemon_failed", "Empty IPC request");
  } else {
    char perr[128] = {0};
    json_val_t *parsed = json_parse(start, strlen(start), perr, sizeof(perr));
    if (parsed == NULL) {
      build_simple_err(&resp, "DAEMON_FAILED", "daemon_failed", "Invalid JSON IPC request");
    } else {
      dispatch_request(srv, parsed, &resp);
      json_free(parsed);
#ifdef FAN_TEST_BUILD
      if (g_test_ipc_on_dispatch != NULL) g_test_ipc_on_dispatch(g_test_ipc_on_dispatch_ud);
#endif
    }
  }
  send_json_line(cfd, &resp, fan_monotonic_sec() + 2.0);
  sb_free(&resp);
}

static void *ipc_server_thread(void *arg) {
  ipc_server_t *srv = (ipc_server_t *)arg;
  while (!atomic_load(srv->stop_flag)) {
    struct pollfd pfd = {srv->listen_fd, POLLIN, 0};
    int pr = poll(&pfd, 1, 250);
    if (pr < 0) {
      if (errno == EINTR) continue;
      break;
    }
    if (pr == 0) continue;
    int cfd = accept(srv->listen_fd, NULL, NULL);
    if (cfd < 0) {
      if (errno == EINTR || errno == EAGAIN) continue;
      break;
    }
    handle_connection(srv, cfd);
    shutdown(cfd, SHUT_WR);
    close(cfd);
  }
  if (srv->listen_fd >= 0) {
    close(srv->listen_fd);
    srv->listen_fd = -1;
  }
  struct stat st;
  if (lstat(srv->socket_path, &st) == 0 && !S_ISLNK(st.st_mode) && S_ISSOCK(st.st_mode)) {
    (void)unlink(srv->socket_path);
  }
  return NULL;
}

bool ipc_server_start(ipc_server_t *srv, const char *socket_path, const char *state_path,
                      thermal_state_t *thermal, pthread_mutex_t *smc_lock, atomic_bool *stop_flag,
                      atomic_bool *suspended_flag, atomic_bool *sleeping_flag, char *err_buf,
                      size_t err_cap) {
  memset(srv, 0, sizeof(*srv));
  srv->listen_fd = -1;
  snprintf(srv->socket_path, sizeof(srv->socket_path), "%s", socket_path);
  snprintf(srv->state_path, sizeof(srv->state_path), "%s", state_path);
  srv->thermal = thermal;
  srv->smc_lock = smc_lock;
  srv->stop_flag = stop_flag;
  srv->suspended_flag = suspended_flag;
  srv->sleeping_flag = sleeping_flag;

  if (parent_or_self_is_symlink(socket_path)) {
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "Refusing symlink IPC socket path: %s", socket_path);
    return false;
  }
  char parent_tmp[4096];
  snprintf(parent_tmp, sizeof(parent_tmp), "%s", socket_path);
  char *parent = dirname(parent_tmp);
  if (!ensure_dir_secure(parent, 0755, err_buf, err_cap)) return false;

  struct stat st;
  if (lstat(socket_path, &st) == 0) {
    if (!S_ISSOCK(st.st_mode)) {
      if (err_buf && err_cap)
        snprintf(err_buf, err_cap, "Refusing non-socket path: %s", socket_path);
      return false;
    }
    (void)unlink(socket_path);
  }

  struct sockaddr_un addr;
  memset(&addr, 0, sizeof(addr));
  addr.sun_family = AF_UNIX;
  if (strlen(socket_path) >= sizeof(addr.sun_path)) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "IPC socket path too long: %s", socket_path);
    return false;
  }
  snprintf(addr.sun_path, sizeof(addr.sun_path), "%s", socket_path);

  int fd = socket(AF_UNIX, SOCK_STREAM, 0);
  if (fd < 0) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "socket() failed: %s", strerror(errno));
    return false;
  }

  mode_t old_mask = umask(0177);
  int brc = bind(fd, (struct sockaddr *)&addr, sizeof(addr));
  int berrno = errno;
  umask(old_mask);
  if (brc != 0) {
    close(fd);
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "bind(%s) failed: %s", socket_path, strerror(berrno));
    return false;
  }

  if (geteuid() == 0) {
    struct group *admin_grp = getgrnam("admin");
    if (admin_grp != NULL) {
      (void)chown(socket_path, 0, admin_grp->gr_gid);
      (void)chmod(socket_path, 0660);
    } else {
      (void)chown(socket_path, 0, 0);
      (void)chmod(socket_path, 0600);
    }
  } else {
    (void)chmod(socket_path, 0600);
  }

  if (listen(fd, 8) != 0) {
    int lerrno = errno;
    close(fd);
    (void)unlink(socket_path);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "listen() failed: %s", strerror(lerrno));
    return false;
  }

  srv->listen_fd = fd;
  if (pthread_create(&srv->thread, NULL, ipc_server_thread, srv) != 0) {
    close(fd);
    srv->listen_fd = -1;
    (void)unlink(socket_path);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "pthread_create() failed");
    return false;
  }
  srv->started = true;
  return true;
}

void ipc_server_stop(ipc_server_t *srv) {
  if (!srv->started) return;
  atomic_store(srv->stop_flag, true);
  pthread_join(srv->thread, NULL);
  srv->started = false;
}

static int print_client_fail(const char *code, const char *reason, const char *msg,
                             const char *path, const char *detail) {
  strbuf_t sb;
  sb_init(&sb);
  build_ipc_err(&sb, code, reason, msg, path, detail, NULL, false, 0, false, 0, false, 0, false, 0);
  if (!sb.oom && sb.data != NULL) fwrite(sb.data, 1, sb.len, stdout);
  sb_free(&sb);
  return 0;
}

int cmd_ipc_client(const char *socket_path, const char *payload_text, double timeout_ms,
                   bool require_root) {
  double timeout_sec = timeout_ms / 1000.0;
  if (!isfinite(timeout_sec) || timeout_sec < 0.05) timeout_sec = 0.05;
  if (timeout_sec > 300.0) timeout_sec = 300.0;

  char bad_ancestor[4096] = {0};
  if (path_has_symlink_ancestor(socket_path, bad_ancestor, sizeof(bad_ancestor))) {
    char msg[512];
    const char *bad = bad_ancestor[0] != '\0' ? bad_ancestor : socket_path;
    snprintf(msg, sizeof(msg), "拒绝不可信的 IPC 路径或符号链接祖先目录: %s", bad);
    return print_client_fail("PERMISSION_DENIED", "ipc_untrusted", msg, bad, "symlink ancestor");
  }

  char parent_buf[4096];
  snprintf(parent_buf, sizeof(parent_buf), "%s", socket_path);
  char *parent = dirname(parent_buf);

  struct stat pst;
  if (lstat(parent, &pst) != 0) {
    char msg[512];
    if (errno == ENOENT) {
      snprintf(msg, sizeof(msg), "IPC 目录不存在: %s", parent);
      return print_client_fail("DAEMON_FAILED", "ipc_unavailable", msg, parent, NULL);
    }
    snprintf(msg, sizeof(msg), "无法访问 IPC 目录: %s", strerror(errno));
    return print_client_fail("DAEMON_FAILED", "ipc_unavailable", msg, parent, strerror(errno));
  }
  if (S_ISLNK(pst.st_mode) || !S_ISDIR(pst.st_mode)) {
    char msg[512];
    snprintf(msg, sizeof(msg), "拒绝不可信的 IPC 父目录 (符号链接或非目录): %s", parent);
    return print_client_fail("PERMISSION_DENIED", "ipc_untrusted", msg, parent,
                             "symlink or non-dir parent");
  }
  if (require_root && (pst.st_uid != 0 || (pst.st_mode & 0002) != 0)) {
    char msg[512];
    snprintf(msg, sizeof(msg), "拒绝非 root 或全局可写的 IPC 父目录: %s", parent);
    return print_client_fail("PERMISSION_DENIED", "ipc_untrusted", msg, parent,
                             "untrusted parent ownership/mode");
  }

  struct stat sst;
  if (lstat(socket_path, &sst) != 0) {
    char msg[512];
    if (errno == ENOENT) {
      snprintf(msg, sizeof(msg), "IPC 套接字不存在: %s", socket_path);
      return print_client_fail("DAEMON_FAILED", "ipc_unavailable", msg, socket_path, NULL);
    }
    snprintf(msg, sizeof(msg), "无法访问 IPC 套接字: %s", strerror(errno));
    return print_client_fail("DAEMON_FAILED", "ipc_unavailable", msg, socket_path, strerror(errno));
  }
  if (S_ISLNK(sst.st_mode) || !S_ISSOCK(sst.st_mode)) {
    char msg[512];
    snprintf(msg, sizeof(msg), "拒绝不可信的 IPC 路径 (符号链接或非套接字): %s", socket_path);
    return print_client_fail("PERMISSION_DENIED", "ipc_untrusted", msg, socket_path,
                             "symlink or non-socket");
  }
  if (require_root && (sst.st_uid != 0 || (sst.st_mode & 0002) != 0)) {
    char msg[512];
    snprintf(msg, sizeof(msg), "拒绝非 root 或全局可写的 IPC 套接字: %s", socket_path);
    return print_client_fail("PERMISSION_DENIED", "ipc_untrusted", msg, socket_path,
                             "untrusted socket ownership/mode");
  }

  struct sockaddr_un addr;
  memset(&addr, 0, sizeof(addr));
  addr.sun_family = AF_UNIX;
  if (strlen(socket_path) >= sizeof(addr.sun_path)) {
    return print_client_fail("DAEMON_FAILED", "ipc_unavailable", "IPC 套接字路径过长", socket_path,
                             "path too long");
  }
  snprintf(addr.sun_path, sizeof(addr.sun_path), "%s", socket_path);

  int fd = socket(AF_UNIX, SOCK_STREAM, 0);
  if (fd < 0) {
    return print_client_fail("DAEMON_FAILED", "ipc_unavailable", "无法创建 Unix Socket",
                             socket_path, strerror(errno));
  }
  int nosig = 1;
  (void)setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &nosig, sizeof(nosig));

  struct timeval tv;
  tv.tv_sec = (time_t)timeout_sec;
  tv.tv_usec = (suseconds_t)((timeout_sec - (double)tv.tv_sec) * 1e6);
  (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
  (void)setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));

  if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
    int ce = errno;
    close(fd);
    char msg[512];
    if (ce == EACCES || ce == EPERM) {
      snprintf(msg, sizeof(msg), "无权限访问本地守护 IPC 套接字 (%s): %s", socket_path,
               strerror(ce));
      return print_client_fail("PERMISSION_DENIED", "ipc_unauthorized", msg, socket_path,
                               strerror(ce));
    }
    snprintf(msg, sizeof(msg), "无法连接本地守护 IPC (%s): %s", socket_path, strerror(ce));
    return print_client_fail("DAEMON_FAILED", "ipc_unavailable", msg, socket_path, strerror(ce));
  }

  if (require_root) {
    uid_t peuid = (uid_t)-1;
    gid_t pegid = (gid_t)-1;
    if (getpeereid(fd, &peuid, &pegid) != 0 || peuid != 0) {
      close(fd);
      char msg[512];
      snprintf(msg, sizeof(msg), "IPC 对端进程非 root, 拒绝发送写指令: %s", socket_path);
      return print_client_fail("PERMISSION_DENIED", "ipc_untrusted", msg, socket_path,
                               "peer is not root");
    }
  }

  double deadline = fan_monotonic_sec() + timeout_sec;
  strbuf_t send_sb;
  sb_init(&send_sb);
  sb_append(&send_sb, payload_text);
  sb_append_char(&send_sb, '\n');
  if (send_sb.oom || send_sb.data == NULL) {
    sb_free(&send_sb);
    close(fd);
    return print_client_fail("DAEMON_FAILED", "ipc_unavailable",
                             "发送本地守护 IPC 请求失败 (内存不足)", socket_path, "out of memory");
  }
  bool write_ok = send_all_deadline(fd, send_sb.data, send_sb.len, deadline);
  int write_errno = errno;
  sb_free(&send_sb);

  char rbuf[65536];
  size_t rtotal = 0;
  while (rtotal < sizeof(rbuf) - 1) {
    double rem = deadline - fan_monotonic_sec();
    if (rem <= 0.0) {
      close(fd);
      return print_client_fail("DAEMON_FAILED", "ipc_unavailable", "本地守护 IPC 响应超时",
                               socket_path, "timeout");
    }
    struct pollfd pfd = {fd, POLLIN, 0};
    int ms = (int)(rem * 1000.0);
    if (ms < 1) ms = 1;
    int pr = poll(&pfd, 1, ms);
    if (pr < 0) {
      if (errno == EINTR) continue;
      break;
    }
    if (pr == 0) {
      close(fd);
      return print_client_fail("DAEMON_FAILED", "ipc_unavailable", "本地守护 IPC 响应超时",
                               socket_path, "timeout");
    }
    ssize_t n = recv(fd, rbuf + rtotal, sizeof(rbuf) - 1 - rtotal, 0);
    if (n < 0) {
      if (errno == EINTR) continue;
      break;
    }
    if (n == 0) break;
    rtotal += (size_t)n;
    if (memchr(rbuf, '\n', rtotal) != NULL) break;
  }
  close(fd);

  rbuf[rtotal] = '\0';
  char *nl = strchr(rbuf, '\n');
  if (nl != NULL) *nl = '\0';
  if (rbuf[0] == '\0') {
    if (!write_ok) {
      return print_client_fail("DAEMON_FAILED", "ipc_unavailable", "发送本地守护 IPC 请求失败",
                               socket_path, strerror(write_errno));
    }
    return print_client_fail("DAEMON_FAILED", "ipc_unavailable", "本地守护 IPC 返回为空",
                             socket_path, "empty response");
  }
  fwrite(rbuf, 1, strlen(rbuf), stdout);
  return 0;
}
