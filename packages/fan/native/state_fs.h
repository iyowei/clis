/*
 * Secure state.json v1 parsing/serialization & privileged atomic filesystem operations.
 */
#ifndef FAN_STATE_FS_H
#define FAN_STATE_FS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

#include "json_mini.h"
#include "smc.h"

#define FAN_DEFAULT_BOOST_TEMP_C 45.0
#define FAN_MIN_BOOST_TEMP_C 30.0
#define FAN_MAX_BOOST_TEMP_C 85.0
#define FAN_DEFAULT_BOOST_FULL_TEMP_C 63.0
#define FAN_MIN_BOOST_FULL_TEMP_C 35.0
#define FAN_MAX_BOOST_FULL_TEMP_C 95.0
#define FAN_MIN_BOOST_SPAN_C 5.0
#define FAN_DEFAULT_BOOST_SPAN_C 18.0

typedef enum {
  FAN_ENTRY_NONE = 0,
  FAN_ENTRY_AUTO,
  FAN_ENTRY_MANUAL,
} fan_entry_mode_t;

typedef enum {
  FAN_KIND_PERCENT = 0,
  FAN_KIND_RPM,
} fan_entry_kind_t;

typedef enum {
  FAN_STRAT_UNSET = 0,
  FAN_STRAT_FLOOR,
  FAN_STRAT_FIXED,
} fan_entry_strategy_t;

typedef struct {
  fan_entry_mode_t mode;
  fan_entry_kind_t kind;
  double value;
  fan_entry_strategy_t strategy;
} fan_persisted_entry_t;

typedef struct {
  bool present[SMC_MAX_FANS];
  fan_persisted_entry_t entries[SMC_MAX_FANS];
  bool has_boost_temp_c;
  double boost_temp_c;
  bool has_boost_full_temp_c;
  double boost_full_temp_c;
  char updated_at[64];
} fan_persisted_state_t;

bool state_is_valid_boost_temp_c(double temp_c);
bool state_is_valid_boost_full_temp_c(double temp_c);
double state_normalize_boost_temp_c(double temp_c);
double state_default_boost_full_for_start(double start_c);
double state_resolve_boost_temp_c(const fan_persisted_state_t *st);
double state_resolve_boost_full_temp_c(const fan_persisted_state_t *st);

void fan_log(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
bool path_is_symlink(const char *path);
bool path_has_symlink_ancestor(const char *path, char *bad_path, size_t bad_cap);
bool parent_or_self_is_symlink(const char *path);
bool ensure_dir_secure(const char *dir, mode_t mode, char *err_buf, size_t err_cap);
bool atomic_write_bytes(const char *path, const void *buf, size_t len, mode_t mode, char *err_buf,
                        size_t err_cap);
bool stat_mtime_ns(const char *path, int64_t *out_ns);

bool parse_persisted_entry_json(const json_val_t *v, fan_persisted_entry_t *out);
bool state_entry_equal(const fan_persisted_entry_t *a, const fan_persisted_entry_t *b);
bool read_and_validate_state(const char *state_path, fan_persisted_state_t *out, bool *out_exists,
                             char *err_code, size_t err_code_cap, char *err_msg,
                             size_t err_msg_cap);
void serialize_persisted_state(const fan_persisted_state_t *st, strbuf_t *sb, bool pretty);
bool write_persisted_state_atomic(const char *state_path, const fan_persisted_state_t *st,
                                  char *err_buf, size_t err_cap);
void format_utc_iso8601(char out[64]);

/* CLI subcommands */
int cmd_write_state(const char *state_path, const char *content);
int cmd_install_daemon(const char *plist_path, const char *plist_body, const char *dest_helper_path,
                       const char *label, const char *launchctl_bin);
int cmd_uninstall_daemon(const char *plist_path, const char *dest_helper_path, const char *label,
                         const char *launchctl_bin, const char *socket_path, bool purge,
                         const char *state_path, const char *log_path);

#endif
