#include "state_fs.h"

#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <libgen.h>
#include <mach-o/dyld.h>
#include <math.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

void fan_log(const char *fmt, ...) {
  time_t now = time(NULL);
  struct tm lt;
  localtime_r(&now, &lt);
  char ts[32];
  strftime(ts, sizeof(ts), "%Y-%m-%d %H:%M:%S", &lt);
  fprintf(stdout, "[%s] ", ts);
  va_list ap;
  va_start(ap, fmt);
  vfprintf(stdout, fmt, ap);
  va_end(ap);
  fputc('\n', stdout);
  fflush(stdout);
}

bool path_is_symlink(const char *path) {
  if (path == NULL || path[0] == '\0') return false;
  struct stat st;
  return lstat(path, &st) == 0 && S_ISLNK(st.st_mode);
}

static void get_parent_dir(const char *path, char *out, size_t out_cap) {
  if (path == NULL || path[0] == '\0') {
    snprintf(out, out_cap, ".");
    return;
  }
  char tmp[4096];
  snprintf(tmp, sizeof(tmp), "%s", path);
  char *d = dirname(tmp);
  snprintf(out, out_cap, "%s", d != NULL ? d : ".");
}

bool path_has_symlink_ancestor(const char *path, char *bad_path, size_t bad_cap) {
  if (path == NULL || path[0] == '\0') return false;
  char cur[4096];
  size_t len = strlen(path);
  if (len >= sizeof(cur)) {
    if (bad_path != NULL && bad_cap > 0) snprintf(bad_path, bad_cap, "%s", path);
    return true;
  }
  memcpy(cur, path, len + 1);
  for (size_t i = 1; i <= len; i++) {
    if (cur[i] == '/' || cur[i] == '\0') {
      char saved = cur[i];
      cur[i] = '\0';
      if (cur[0] != '\0') {
        struct stat st;
        if (lstat(cur, &st) == 0 && S_ISLNK(st.st_mode)) {
          bool is_sys_link =
              (strcmp(cur, "/var") == 0 || strcmp(cur, "/tmp") == 0 || strcmp(cur, "/etc") == 0);
          if (!is_sys_link) {
            if (bad_path != NULL && bad_cap > 0) snprintf(bad_path, bad_cap, "%s", cur);
            return true;
          }
        }
      }
      cur[i] = saved;
    }
  }
  return false;
}

bool parent_or_self_is_symlink(const char *path) {
  return path_has_symlink_ancestor(path, NULL, 0);
}

bool ensure_dir_secure(const char *dir, mode_t mode, char *err_buf, size_t err_cap) {
  if (dir == NULL || dir[0] == '\0') return false;
  char cur[4096];
  size_t len = strlen(dir);
  if (len >= sizeof(cur)) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "Path too long: %s", dir);
    return false;
  }
  memcpy(cur, dir, len + 1);
  while (len > 1 && cur[len - 1] == '/')
    cur[--len] = '\0';

  /* Check target directory itself is not a symlink */
  if (path_is_symlink(cur)) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "Refusing symlink path: %s", cur);
    return false;
  }

  for (size_t i = 1; i <= len; i++) {
    if (cur[i] == '/' || cur[i] == '\0') {
      char saved = cur[i];
      cur[i] = '\0';
      if (cur[0] != '\0') {
        struct stat st;
        if (lstat(cur, &st) == 0) {
          if (S_ISLNK(st.st_mode)) {
            /* Allow standard macOS root symlinks like /var -> /private/var, /tmp -> /private/tmp */
            bool is_sys_link =
                (strcmp(cur, "/var") == 0 || strcmp(cur, "/tmp") == 0 || strcmp(cur, "/etc") == 0);
            if (!is_sys_link) {
              if (err_buf && err_cap)
                snprintf(err_buf, err_cap, "Refusing symlink directory: %s", cur);
              return false;
            }
          }
        } else if (errno == ENOENT) {
          if (mkdir(cur, mode) != 0) {
            if (errno != EEXIST) {
              if (err_buf && err_cap)
                snprintf(err_buf, err_cap, "mkdir(%s) failed: %s", cur, strerror(errno));
              return false;
            }
            /* Re-verify on EEXIST race: reject symlink or non-directory */
            if (lstat(cur, &st) != 0 || S_ISLNK(st.st_mode) || !S_ISDIR(st.st_mode)) {
              if (err_buf && err_cap)
                snprintf(err_buf, err_cap, "Refusing symlink or non-directory on race: %s", cur);
              return false;
            }
          }
        }
      }
      cur[i] = saved;
    }
  }
  int dir_fd = open(cur, O_RDONLY | O_DIRECTORY | O_NOFOLLOW);
  if (dir_fd < 0) {
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "Refusing non-directory or symlink: %s", cur);
    return false;
  }
  struct stat st;
  if (fstat(dir_fd, &st) != 0 || !S_ISDIR(st.st_mode)) {
    close(dir_fd);
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "Refusing non-directory or symlink: %s", cur);
    return false;
  }
  if (geteuid() == 0) {
    (void)fchown(dir_fd, 0, 0);
  }
  (void)fchmod(dir_fd, mode);
  close(dir_fd);
  return true;
}

static bool write_all_fd(int fd, const void *buf, size_t len) {
  const uint8_t *p = (const uint8_t *)buf;
  size_t off = 0;
  while (off < len) {
    ssize_t n = write(fd, p + off, len - off);
    if (n < 0) {
      if (errno == EINTR) continue;
      return false;
    }
    off += (size_t)n;
  }
  return true;
}

bool atomic_write_bytes(const char *path, const void *buf, size_t len, mode_t mode, char *err_buf,
                        size_t err_cap) {
  if (parent_or_self_is_symlink(path)) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "Refusing symlink path: %s", path);
    return false;
  }
  char parent[4096];
  get_parent_dir(path, parent, sizeof(parent));
  if (!ensure_dir_secure(parent, 0755, err_buf, err_cap)) return false;

  uint8_t rnd[6];
  arc4random_buf(rnd, sizeof(rnd));
  char tmp[4200];
  snprintf(tmp, sizeof(tmp), "%s.tmp.%d.%02x%02x%02x%02x%02x%02x", path, (int)getpid(), rnd[0],
           rnd[1], rnd[2], rnd[3], rnd[4], rnd[5]);

  int fd = open(tmp, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, mode);
  if (fd < 0) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "open(%s) failed: %s", tmp, strerror(errno));
    return false;
  }
  bool ok = write_all_fd(fd, buf, len) && fsync(fd) == 0;
  int saved_errno = errno;
  if (ok && geteuid() == 0) {
    (void)fchown(fd, 0, 0);
  }
  if (ok) {
    (void)fchmod(fd, mode);
  }
  if (close(fd) != 0 && ok) {
    ok = false;
    saved_errno = errno;
  }
  if (!ok) {
    unlink(tmp);
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "write(%s) failed: %s", tmp, strerror(saved_errno));
    return false;
  }
  if (rename(tmp, path) != 0) {
    saved_errno = errno;
    unlink(tmp);
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "rename(%s -> %s) failed: %s", tmp, path, strerror(saved_errno));
    return false;
  }
  return true;
}

bool stat_mtime_ns(const char *path, int64_t *out_ns) {
  struct stat st;
  if (lstat(path, &st) != 0 || S_ISLNK(st.st_mode)) return false;
  if (out_ns != NULL) {
    *out_ns = (int64_t)st.st_mtimespec.tv_sec * 1000000000LL + (int64_t)st.st_mtimespec.tv_nsec;
  }
  return true;
}

bool parse_persisted_entry_json(const json_val_t *v, fan_persisted_entry_t *out) {
  if (v == NULL || v->type != JSON_OBJECT) return false;
  const char *mode = json_as_str(json_obj_get(v, "mode"));
  if (mode == NULL) return false;
  memset(out, 0, sizeof(*out));
  if (strcmp(mode, "auto") == 0) {
    static const char *const k_auto[] = {"mode"};
    if (!json_obj_has_only_keys(v, k_auto, 1)) return false;
    out->mode = FAN_ENTRY_AUTO;
    return true;
  }
  if (strcmp(mode, "manual") != 0) return false;
  static const char *const k_manual[] = {"mode", "kind", "value", "strategy"};
  if (!json_obj_has_only_keys(v, k_manual, 4)) return false;

  const char *kind = json_as_str(json_obj_get(v, "kind"));
  double val = 0.0;
  if (kind == NULL || !json_as_double(json_obj_get(v, "value"), &val)) return false;
  const json_val_t *sv = json_obj_get(v, "strategy");
  if (sv != NULL && sv->type != JSON_NULL) {
    const char *s = json_as_str(sv);
    if (s == NULL) return false;
    if (strcmp(s, "floor") == 0)
      out->strategy = FAN_STRAT_FLOOR;
    else if (strcmp(s, "fixed") == 0)
      out->strategy = FAN_STRAT_FIXED;
    else
      return false;
  } else {
    out->strategy = FAN_STRAT_UNSET;
  }
  if (strcmp(kind, "percent") == 0) {
    if (val < 0.0 || val > 100.0) return false;
    out->mode = FAN_ENTRY_MANUAL;
    out->kind = FAN_KIND_PERCENT;
    out->value = val;
    return true;
  }
  if (strcmp(kind, "rpm") == 0) {
    if (!isfinite(val) || val <= 0.0 || val > 100000.0) return false;
    out->mode = FAN_ENTRY_MANUAL;
    out->kind = FAN_KIND_RPM;
    out->value = val;
    return true;
  }
  return false;
}

bool state_is_valid_boost_temp_c(double temp_c) {
  return isfinite(temp_c) && temp_c >= FAN_MIN_BOOST_TEMP_C && temp_c <= FAN_MAX_BOOST_TEMP_C;
}

bool state_is_valid_boost_full_temp_c(double temp_c) {
  return isfinite(temp_c) && temp_c >= FAN_MIN_BOOST_FULL_TEMP_C &&
         temp_c <= FAN_MAX_BOOST_FULL_TEMP_C;
}

double state_normalize_boost_temp_c(double temp_c) {
  if (!isfinite(temp_c)) return FAN_DEFAULT_BOOST_TEMP_C;
  return floor(temp_c * 10.0 + 0.5) / 10.0;
}

double state_default_boost_full_for_start(double start_c) {
  double eff = state_is_valid_boost_temp_c(start_c) ? state_normalize_boost_temp_c(start_c)
                                                    : FAN_DEFAULT_BOOST_TEMP_C;
  if (eff <= FAN_DEFAULT_BOOST_FULL_TEMP_C - FAN_MIN_BOOST_SPAN_C + 1e-9) {
    return FAN_DEFAULT_BOOST_FULL_TEMP_C;
  }
  double shifted = state_normalize_boost_temp_c(eff + FAN_DEFAULT_BOOST_SPAN_C);
  return shifted > FAN_MAX_BOOST_FULL_TEMP_C ? FAN_MAX_BOOST_FULL_TEMP_C : shifted;
}

double state_resolve_boost_temp_c(const fan_persisted_state_t *st) {
  if (st != NULL && st->has_boost_temp_c && state_is_valid_boost_temp_c(st->boost_temp_c)) {
    return st->boost_temp_c;
  }
  return FAN_DEFAULT_BOOST_TEMP_C;
}

double state_resolve_boost_full_temp_c(const fan_persisted_state_t *st) {
  double start_c = state_resolve_boost_temp_c(st);
  if (st != NULL && st->has_boost_full_temp_c &&
      state_is_valid_boost_full_temp_c(st->boost_full_temp_c) &&
      st->boost_full_temp_c >= start_c + FAN_MIN_BOOST_SPAN_C - 1e-9) {
    return st->boost_full_temp_c;
  }
  return state_default_boost_full_for_start(start_c);
}

bool state_entry_equal(const fan_persisted_entry_t *a, const fan_persisted_entry_t *b) {
  if (a->mode != b->mode) return false;
  if (a->mode != FAN_ENTRY_MANUAL) return true;
  return a->kind == b->kind && fabs(a->value - b->value) < 1e-6 && a->strategy == b->strategy;
}

static bool parse_canonical_fan_key(const char *k, int *out_idx) {
  if (k == NULL || k[0] == '\0') return false;
  if (strcmp(k, "0") == 0) {
    *out_idx = 0;
    return true;
  }
  if (k[0] < '1' || k[0] > '9') return false;
  int v = 0;
  for (const char *p = k; *p != '\0'; p++) {
    if (*p < '0' || *p > '9') return false;
    v = v * 10 + (*p - '0');
    if (v >= SMC_MAX_FANS) return false;
  }
  *out_idx = v;
  return true;
}

bool read_and_validate_state(const char *state_path, fan_persisted_state_t *out, bool *out_exists,
                             char *err_code, size_t err_code_cap, char *err_msg,
                             size_t err_msg_cap) {
  memset(out, 0, sizeof(*out));
  if (out_exists != NULL) *out_exists = false;
  char bad_link[4096] = {0};
  if (path_has_symlink_ancestor(state_path, bad_link, sizeof(bad_link))) {
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg) {
      snprintf(err_msg, err_msg_cap, "持久化路径或祖先目录不得为符号链接: %s",
               bad_link[0] != '\0' ? bad_link : state_path);
    }
    return false;
  }
  int fd = open(state_path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK);
  if (fd < 0) {
    if (errno == ENOENT) return true;
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg) {
      if (errno == ELOOP) {
        snprintf(err_msg, err_msg_cap, "持久化状态文件不得为符号链接: %s", state_path);
      } else {
        snprintf(err_msg, err_msg_cap, "无法读取持久化状态: %s (%s)", state_path, strerror(errno));
      }
    }
    return false;
  }
  struct stat st;
  if (fstat(fd, &st) != 0) {
    int e = errno;
    close(fd);
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg)
      snprintf(err_msg, err_msg_cap, "无法读取持久化状态: %s (%s)", state_path, strerror(e));
    return false;
  }
  if (!S_ISREG(st.st_mode)) {
    close(fd);
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg) snprintf(err_msg, err_msg_cap, "持久化状态文件非常规文件: %s", state_path);
    return false;
  }
  if (out_exists != NULL) *out_exists = true;
  if (st.st_size <= 0 || st.st_size > 65536) {
    close(fd);
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg) snprintf(err_msg, err_msg_cap, "持久化状态文件损坏 (大小异常): %s", state_path);
    return false;
  }
  FILE *fp = fdopen(fd, "rb");
  if (fp == NULL) {
    close(fd);
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg) snprintf(err_msg, err_msg_cap, "无法打开持久化状态: %s", state_path);
    return false;
  }
  size_t sz = (size_t)st.st_size;
  char *buf = malloc(sz + 1);
  if (buf == NULL) {
    fclose(fp);
    return false;
  }
  size_t n = fread(buf, 1, sz, fp);
  fclose(fp);
  buf[n] = '\0';

  char perr[128] = {0};
  json_val_t *root = json_parse(buf, n, perr, sizeof(perr));
  free(buf);
  if (root == NULL || root->type != JSON_OBJECT) {
    json_free(root);
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg) snprintf(err_msg, err_msg_cap, "持久化状态文件损坏 (非合法 JSON): %s", state_path);
    return false;
  }
  int64_t ver = 0;
  const json_val_t *fans = json_obj_get(root, "fans");
  if (!json_as_int64(json_obj_get(root, "version"), &ver) || ver != 1 || fans == NULL ||
      fans->type != JSON_OBJECT) {
    json_free(root);
    if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
    if (err_msg) snprintf(err_msg, err_msg_cap, "持久化状态版本或字段不合法: %s", state_path);
    return false;
  }
  fan_persisted_state_t tmp;
  memset(&tmp, 0, sizeof(tmp));
  const char *ua = json_as_str(json_obj_get(root, "updatedAt"));
  if (ua != NULL) snprintf(tmp.updated_at, sizeof(tmp.updated_at), "%s", ua);

  const json_val_t *bt = json_obj_get(root, "boostTempC");
  if (bt != NULL) {
    double bt_val = 0.0;
    if (!json_as_double(bt, &bt_val) || !state_is_valid_boost_temp_c(bt_val)) {
      json_free(root);
      if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
      if (err_msg) snprintf(err_msg, err_msg_cap, "持久化状态中 boostTempC 不合法: %s", state_path);
      return false;
    }
    tmp.has_boost_temp_c = true;
    tmp.boost_temp_c = state_normalize_boost_temp_c(bt_val);
  }

  const json_val_t *bft = json_obj_get(root, "boostFullTempC");
  if (bft != NULL) {
    double bft_val = 0.0;
    double eff_start = tmp.has_boost_temp_c ? tmp.boost_temp_c : FAN_DEFAULT_BOOST_TEMP_C;
    if (!json_as_double(bft, &bft_val) || !state_is_valid_boost_full_temp_c(bft_val)) {
      json_free(root);
      if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
      if (err_msg)
        snprintf(err_msg, err_msg_cap, "持久化状态中 boostFullTempC 不合法: %s", state_path);
      return false;
    }
    double norm_full = state_normalize_boost_temp_c(bft_val);
    if (norm_full < eff_start + FAN_MIN_BOOST_SPAN_C - 1e-9) {
      json_free(root);
      if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
      if (err_msg)
        snprintf(err_msg, err_msg_cap, "持久化状态中 boostFullTempC 必须比起始阈值至少高 5°C: %s",
                 state_path);
      return false;
    }
    tmp.has_boost_full_temp_c = true;
    tmp.boost_full_temp_c = norm_full;
  }

  for (size_t i = 0; i < fans->u.obj.len; i++) {
    const char *k = fans->u.obj.entries[i].key;
    int idx = -1;
    fan_persisted_entry_t entry;
    if (!parse_canonical_fan_key(k, &idx) ||
        !parse_persisted_entry_json(fans->u.obj.entries[i].val, &entry)) {
      if (err_code) snprintf(err_code, err_code_cap, "STATE_CORRUPT");
      if (err_msg)
        snprintf(err_msg, err_msg_cap, "持久化状态中风扇 %s 条目不合法: %s", k, state_path);
      json_free(root);
      return false;
    }
    tmp.present[idx] = true;
    tmp.entries[idx] = entry;
  }
  json_free(root);
  *out = tmp;
  return true;
}

void format_utc_iso8601(char out[64]) {
  time_t now = time(NULL);
  struct tm gm;
  gmtime_r(&now, &gm);
  strftime(out, 64, "%Y-%m-%dT%H:%M:%SZ", &gm);
}

static void sb_append_clean_num(strbuf_t *sb, double v) {
  if (!isfinite(v) || fabs(v) > 1e12) {
    sb_append(sb, "0");
    return;
  }
  double r = floor(v * 100.0 + (v >= 0.0 ? 0.5 : -0.5)) / 100.0;
  if (!isfinite(r)) {
    sb_append(sb, "0");
    return;
  }
  if (fabs(r - round(r)) < 1e-9) {
    sb_appendf(sb, "%lld", (long long)llround(r));
  } else if (fabs(r * 10.0 - round(r * 10.0)) < 1e-9) {
    sb_appendf(sb, "%.1f", r);
  } else {
    sb_appendf(sb, "%.2f", r);
  }
}

void serialize_persisted_state(const fan_persisted_state_t *st, strbuf_t *sb, bool pretty) {
  bool emit_boost = st->has_boost_temp_c && state_is_valid_boost_temp_c(st->boost_temp_c);
  bool emit_full =
      st->has_boost_full_temp_c && state_is_valid_boost_full_temp_c(st->boost_full_temp_c);
  if (pretty) {
    sb_append(sb, "{\n  \"version\": 1,\n  \"updatedAt\": ");
    sb_append_json_str(sb, st->updated_at);
    if (emit_boost) {
      sb_append(sb, ",\n  \"boostTempC\": ");
      sb_append_clean_num(sb, state_normalize_boost_temp_c(st->boost_temp_c));
    }
    if (emit_full) {
      sb_append(sb, ",\n  \"boostFullTempC\": ");
      sb_append_clean_num(sb, state_normalize_boost_temp_c(st->boost_full_temp_c));
    }
    sb_append(sb, ",\n  \"fans\": {");
    bool first = true;
    for (int i = 0; i < SMC_MAX_FANS; i++) {
      if (!st->present[i]) continue;
      const fan_persisted_entry_t *e = &st->entries[i];
      sb_append(sb, first ? "\n" : ",\n");
      first = false;
      sb_appendf(sb, "    \"%d\": {\n      \"mode\": ", i);
      sb_append_json_str(sb, e->mode == FAN_ENTRY_MANUAL ? "manual" : "auto");
      if (e->mode == FAN_ENTRY_MANUAL) {
        sb_append(sb, ",\n      \"kind\": ");
        sb_append_json_str(sb, e->kind == FAN_KIND_PERCENT ? "percent" : "rpm");
        sb_append(sb, ",\n      \"value\": ");
        sb_append_clean_num(sb, e->value);
        if (e->strategy != FAN_STRAT_UNSET) {
          sb_append(sb, ",\n      \"strategy\": ");
          sb_append_json_str(sb, e->strategy == FAN_STRAT_FIXED ? "fixed" : "floor");
        }
      }
      sb_append(sb, "\n    }");
    }
    sb_append(sb, first ? "}\n}\n" : "\n  }\n}\n");
    return;
  }

  sb_append(sb, "{\"version\":1,\"updatedAt\":");
  sb_append_json_str(sb, st->updated_at);
  if (emit_boost) {
    sb_append(sb, ",\"boostTempC\":");
    sb_append_clean_num(sb, state_normalize_boost_temp_c(st->boost_temp_c));
  }
  if (emit_full) {
    sb_append(sb, ",\"boostFullTempC\":");
    sb_append_clean_num(sb, state_normalize_boost_temp_c(st->boost_full_temp_c));
  }
  sb_append(sb, ",\"fans\":{");
  bool first = true;
  for (int i = 0; i < SMC_MAX_FANS; i++) {
    if (!st->present[i]) continue;
    const fan_persisted_entry_t *e = &st->entries[i];
    if (!first) sb_append_char(sb, ',');
    first = false;
    sb_appendf(sb, "\"%d\":{\"mode\":", i);
    sb_append_json_str(sb, e->mode == FAN_ENTRY_MANUAL ? "manual" : "auto");
    if (e->mode == FAN_ENTRY_MANUAL) {
      sb_append(sb, ",\"kind\":");
      sb_append_json_str(sb, e->kind == FAN_KIND_PERCENT ? "percent" : "rpm");
      sb_append(sb, ",\"value\":");
      sb_append_clean_num(sb, e->value);
      if (e->strategy != FAN_STRAT_UNSET) {
        sb_append(sb, ",\"strategy\":");
        sb_append_json_str(sb, e->strategy == FAN_STRAT_FIXED ? "fixed" : "floor");
      }
    }
    sb_append_char(sb, '}');
  }
  sb_append(sb, "}}");
}

bool write_persisted_state_atomic(const char *state_path, const fan_persisted_state_t *st,
                                  char *err_buf, size_t err_cap) {
  strbuf_t sb;
  sb_init(&sb);
  serialize_persisted_state(st, &sb, true);
  if (sb.oom || sb.data == NULL) {
    sb_free(&sb);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "out of memory serializing state");
    return false;
  }
  bool ok = atomic_write_bytes(state_path, sb.data, sb.len, 0644, err_buf, err_cap);
  sb_free(&sb);
  return ok;
}

static int run_child_quiet(const char *bin, char *const argv[], bool capture_err, char *err_buf,
                           size_t err_cap) {
  posix_spawn_file_actions_t fa;
  posix_spawn_file_actions_init(&fa);
  int devnull = open("/dev/null", O_WRONLY);
  int pipefd[2] = {-1, -1};
  if (devnull >= 0) posix_spawn_file_actions_adddup2(&fa, devnull, STDOUT_FILENO);
  if (capture_err && pipe(pipefd) == 0) {
    posix_spawn_file_actions_addclose(&fa, pipefd[0]);
    posix_spawn_file_actions_adddup2(&fa, pipefd[1], STDERR_FILENO);
  } else if (devnull >= 0) {
    posix_spawn_file_actions_adddup2(&fa, devnull, STDERR_FILENO);
  }

  pid_t pid = 0;
  int rc = posix_spawn(&pid, bin, &fa, NULL, argv, environ);
  posix_spawn_file_actions_destroy(&fa);
  if (devnull >= 0) close(devnull);
  if (pipefd[1] >= 0) close(pipefd[1]);
  if (rc != 0) {
    if (pipefd[0] >= 0) close(pipefd[0]);
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "posix_spawn(%s) failed: %s", bin, strerror(rc));
    return -1;
  }
  if (pipefd[0] >= 0) {
    size_t off = 0;
    if (err_buf != NULL && err_cap > 1) {
      while (off + 1 < err_cap) {
        ssize_t n = read(pipefd[0], err_buf + off, err_cap - 1 - off);
        if (n <= 0) break;
        off += (size_t)n;
      }
      err_buf[off] = '\0';
    }
    close(pipefd[0]);
  }
  int status = 0;
  while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {
  }
  return WIFEXITED(status) ? WEXITSTATUS(status) : 1;
}

static bool copy_self_binary(const char *dest_path, char *err_buf, size_t err_cap) {
  char self_raw[4096];
  uint32_t sz = sizeof(self_raw);
  if (_NSGetExecutablePath(self_raw, &sz) != 0) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "_NSGetExecutablePath failed");
    return false;
  }
  char self_real[4096];
  if (realpath(self_raw, self_real) == NULL) {
    snprintf(self_real, sizeof(self_real), "%s", self_raw);
  }
  struct stat src_st, dst_st;
  if (stat(self_real, &src_st) != 0 || src_st.st_size <= 0 || src_st.st_size > 16 * 1024 * 1024) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "Cannot stat self binary: %s", self_real);
    return false;
  }
  if (lstat(dest_path, &dst_st) == 0 && !S_ISLNK(dst_st.st_mode) &&
      dst_st.st_dev == src_st.st_dev && dst_st.st_ino == src_st.st_ino) {
    if (geteuid() == 0) (void)chown(dest_path, 0, 0);
    (void)chmod(dest_path, 0555);
    return true;
  }
  FILE *fp = fopen(self_real, "rb");
  if (fp == NULL) {
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "Cannot read self binary: %s", strerror(errno));
    return false;
  }
  size_t blen = (size_t)src_st.st_size;
  uint8_t *buf = malloc(blen);
  if (buf == NULL) {
    fclose(fp);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "out of memory reading self binary");
    return false;
  }
  size_t got = fread(buf, 1, blen, fp);
  fclose(fp);
  if (got != blen) {
    free(buf);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "short read of self binary");
    return false;
  }
  bool ok = atomic_write_bytes(dest_path, buf, blen, 0555, err_buf, err_cap);
  free(buf);
  return ok;
}

static void remove_if_regular_non_symlink(const char *path) {
  if (path == NULL || path[0] == '\0') return;
  if (path_has_symlink_ancestor(path, NULL, 0)) return;
  struct stat st;
  if (lstat(path, &st) == 0 && !S_ISLNK(st.st_mode) && !S_ISDIR(st.st_mode)) {
    (void)unlink(path);
  }
}

int cmd_write_state(const char *state_path, const char *content) {
  char err[512] = {0};
  if (!atomic_write_bytes(state_path, content, strlen(content), 0644, err, sizeof(err))) {
    fprintf(stderr, "%s\n", err);
    return 1;
  }
  return 0;
}

static bool read_optional_regular_file(const char *path, uint8_t **out_buf, size_t *out_len,
                                       bool *out_existed, char *err_buf, size_t err_cap) {
  *out_buf = NULL;
  *out_len = 0;
  *out_existed = false;
  if (path_has_symlink_ancestor(path, NULL, 0)) {
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "Refusing symlink path: %s", path);
    return false;
  }
  int fd = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK);
  if (fd < 0) {
    if (errno == ENOENT) return true;
    if (err_buf && err_cap) {
      if (errno == ELOOP) {
        snprintf(err_buf, err_cap, "Refusing symlink at: %s", path);
      } else {
        snprintf(err_buf, err_cap, "open(%s) failed: %s", path, strerror(errno));
      }
    }
    return false;
  }
  struct stat st;
  if (fstat(fd, &st) != 0) {
    int e = errno;
    close(fd);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "fstat(%s) failed: %s", path, strerror(e));
    return false;
  }
  if (!S_ISREG(st.st_mode)) {
    close(fd);
    if (err_buf && err_cap)
      snprintf(err_buf, err_cap, "Refusing symlink or directory at: %s", path);
    return false;
  }
  if (st.st_size < 0 || st.st_size > 16 * 1024 * 1024) {
    close(fd);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "File size out of bounds: %s", path);
    return false;
  }
  FILE *fp = fdopen(fd, "rb");
  if (fp == NULL) {
    int e = errno;
    close(fd);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "fdopen(%s) failed: %s", path, strerror(e));
    return false;
  }
  size_t sz = (size_t)st.st_size;
  uint8_t *buf = sz > 0 ? malloc(sz) : NULL;
  if (sz > 0 && buf == NULL) {
    fclose(fp);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "out of memory reading backup %s", path);
    return false;
  }
  size_t got = sz > 0 ? fread(buf, 1, sz, fp) : 0;
  fclose(fp);
  if (got != sz) {
    free(buf);
    if (err_buf && err_cap) snprintf(err_buf, err_cap, "short read backing up %s", path);
    return false;
  }
  *out_buf = buf;
  *out_len = sz;
  *out_existed = true;
  return true;
}

static void restore_optional_regular_file(const char *path, bool existed, const uint8_t *buf,
                                          size_t len, mode_t mode) {
  if (existed) {
    (void)atomic_write_bytes(path, buf != NULL ? buf : (const uint8_t *)"", len, mode, NULL, 0);
  } else {
    remove_if_regular_non_symlink(path);
  }
}

static bool launchd_service_loaded(const char *launchctl_bin, const char *domain_target) {
  char *print_argv[] = {(char *)launchctl_bin, "print", (char *)domain_target, NULL};
  return run_child_quiet(launchctl_bin, print_argv, false, NULL, 0) == 0;
}

static void wait_launchd_unloaded(const char *launchctl_bin, const char *domain_target,
                                  double timeout_sec) {
  double deadline = fan_monotonic_sec() + timeout_sec;
  while (launchd_service_loaded(launchctl_bin, domain_target)) {
    if (fan_monotonic_sec() >= deadline) break;
    fan_sleep_sec(0.1);
  }
}

static int bootstrap_daemon_with_retry(const char *launchctl_bin, const char *domain_target,
                                       const char *plist_path, char *lerr, size_t lerr_cap) {
  char *enable_argv[] = {(char *)launchctl_bin, "enable", (char *)domain_target, NULL};
  char *bootstrap_argv[] = {(char *)launchctl_bin, "bootstrap", "system", (char *)plist_path, NULL};
  char *bootout_argv[] = {(char *)launchctl_bin, "bootout", (char *)domain_target, NULL};
  char *bootout_plist_argv[] = {(char *)launchctl_bin, "bootout", "system", (char *)plist_path,
                                NULL};
  char *kickstart_argv[] = {(char *)launchctl_bin, "kickstart", "-k", (char *)domain_target, NULL};

  int rc = 1;
  for (int attempt = 0; attempt < 6; attempt++) {
    (void)run_child_quiet(launchctl_bin, enable_argv, false, NULL, 0);
    if (lerr != NULL && lerr_cap > 0) lerr[0] = '\0';
    rc = run_child_quiet(launchctl_bin, bootstrap_argv, true, lerr, lerr_cap);
    if (rc == 0) return 0;
    if (rc == 37) {
      if (run_child_quiet(launchctl_bin, kickstart_argv, false, NULL, 0) == 0) return 0;
    }
    bool transient_eio = (rc == 5 || (lerr != NULL && strstr(lerr, "Input/output error") != NULL));
    if (!transient_eio || attempt == 5) break;
    if (launchd_service_loaded(launchctl_bin, domain_target)) {
      (void)run_child_quiet(launchctl_bin, bootout_argv, false, NULL, 0);
      wait_launchd_unloaded(launchctl_bin, domain_target, 1.5);
      if (launchd_service_loaded(launchctl_bin, domain_target)) {
        (void)run_child_quiet(launchctl_bin, bootout_plist_argv, false, NULL, 0);
        wait_launchd_unloaded(launchctl_bin, domain_target, 1.5);
      }
    }
    fan_sleep_sec(0.2 * (double)(attempt + 1));
  }
  return rc;
}

int cmd_install_daemon(const char *plist_path, const char *plist_body, const char *dest_helper_path,
                       const char *label, const char *launchctl_bin) {
  char err[512] = {0};
  uint8_t *prev_helper = NULL;
  size_t prev_helper_len = 0;
  bool prev_helper_existed = false;
  uint8_t *prev_plist = NULL;
  size_t prev_plist_len = 0;
  bool prev_plist_existed = false;

  if (!read_optional_regular_file(dest_helper_path, &prev_helper, &prev_helper_len,
                                  &prev_helper_existed, err, sizeof(err)) ||
      !read_optional_regular_file(plist_path, &prev_plist, &prev_plist_len, &prev_plist_existed,
                                  err, sizeof(err))) {
    free(prev_helper);
    free(prev_plist);
    fprintf(stderr, "%s\n", err);
    return 1;
  }

  if (!copy_self_binary(dest_helper_path, err, sizeof(err))) {
    free(prev_helper);
    free(prev_plist);
    fprintf(stderr, "%s\n", err);
    return 1;
  }

  char domain_target[256];
  snprintf(domain_target, sizeof(domain_target), "system/%s", label);
  bool was_loaded = launchd_service_loaded(launchctl_bin, domain_target);
  char *bootout_argv[] = {(char *)launchctl_bin, "bootout", domain_target, NULL};
  (void)run_child_quiet(launchctl_bin, bootout_argv, false, NULL, 0);
  wait_launchd_unloaded(launchctl_bin, domain_target, 5.0);
  if (prev_plist_existed && launchd_service_loaded(launchctl_bin, domain_target)) {
    char *bootout_plist_argv[] = {(char *)launchctl_bin, "bootout", "system", (char *)plist_path,
                                  NULL};
    (void)run_child_quiet(launchctl_bin, bootout_plist_argv, false, NULL, 0);
    wait_launchd_unloaded(launchctl_bin, domain_target, 2.0);
  }
  if (was_loaded) {
    /* Give launchd a short grace window to release its domain slot after process exit. */
    fan_sleep_sec(0.15);
  }

  if (!atomic_write_bytes(plist_path, plist_body, strlen(plist_body), 0644, err, sizeof(err))) {
    restore_optional_regular_file(dest_helper_path, prev_helper_existed, prev_helper,
                                  prev_helper_len, 0555);
    if (prev_plist_existed && was_loaded) {
      (void)bootstrap_daemon_with_retry(launchctl_bin, domain_target, plist_path, NULL, 0);
    }
    free(prev_helper);
    free(prev_plist);
    fprintf(stderr, "%s\n", err);
    return 1;
  }

  char lerr[512] = {0};
  int rc =
      bootstrap_daemon_with_retry(launchctl_bin, domain_target, plist_path, lerr, sizeof(lerr));
  if (rc != 0) {
    restore_optional_regular_file(plist_path, prev_plist_existed, prev_plist, prev_plist_len, 0644);
    restore_optional_regular_file(dest_helper_path, prev_helper_existed, prev_helper,
                                  prev_helper_len, 0555);
    if (prev_plist_existed) {
      /* Re-bootstrap restored previous plist (including legacy fan-daemon.py) so daemon stays
       * active. */
      wait_launchd_unloaded(launchctl_bin, domain_target, 2.0);
      (void)bootstrap_daemon_with_retry(launchctl_bin, domain_target, plist_path, NULL, 0);
    }
    free(prev_helper);
    free(prev_plist);
    fprintf(stderr, "%s\n", lerr[0] != '\0' ? lerr : "launchctl bootstrap failed");
    return rc > 0 ? rc : 1;
  }

  free(prev_helper);
  free(prev_plist);

  /* Clean up legacy Python daemon script ONLY after launchctl bootstrap succeeds. */
  char support_dir[4096];
  get_parent_dir(dest_helper_path, support_dir, sizeof(support_dir));
  char legacy_py[4200];
  snprintf(legacy_py, sizeof(legacy_py), "%s/fan-daemon.py", support_dir);
  if (strcmp(legacy_py, dest_helper_path) != 0) {
    remove_if_regular_non_symlink(legacy_py);
  }
  return 0;
}

int cmd_uninstall_daemon(const char *plist_path, const char *dest_helper_path, const char *label,
                         const char *launchctl_bin, const char *socket_path, bool purge,
                         const char *state_path, const char *log_path) {
  char domain_target[256];
  snprintf(domain_target, sizeof(domain_target), "system/%s", label);
  char *bootout_argv[] = {(char *)launchctl_bin, "bootout", domain_target, NULL};
  (void)run_child_quiet(launchctl_bin, bootout_argv, false, NULL, 0);

  remove_if_regular_non_symlink(plist_path);
  remove_if_regular_non_symlink(dest_helper_path);

  char support_dir[4096];
  get_parent_dir(dest_helper_path, support_dir, sizeof(support_dir));
  char legacy_py[4200];
  snprintf(legacy_py, sizeof(legacy_py), "%s/fan-daemon.py", support_dir);
  remove_if_regular_non_symlink(legacy_py);

  if (purge) {
    if (state_path != NULL && state_path[0] != '\0') remove_if_regular_non_symlink(state_path);
    if (log_path != NULL && log_path[0] != '\0') remove_if_regular_non_symlink(log_path);
  }
  if (socket_path != NULL && socket_path[0] != '\0') {
    struct stat st;
    if (lstat(socket_path, &st) == 0 && !S_ISLNK(st.st_mode) && S_ISSOCK(st.st_mode)) {
      (void)unlink(socket_path);
    }
  }
  if (purge && support_dir[0] != '\0' && !path_is_symlink(support_dir)) {
    (void)rmdir(support_dir);
  }

  /* Best-effort release manual fans back to auto & reset Ftst after daemon removal. */
  io_connect_t conn = 0;
  if (smc_open(&conn, NULL, 0) == 0) {
    smc_release_all_manual(conn, NULL, 0);
    smc_close(conn);
  }
  return 0;
}
