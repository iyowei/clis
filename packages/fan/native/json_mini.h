/*
 * Minimal zero-dependency RFC 8259 JSON DOM parser and safe JSON emitter.
 * Strictly bounded by max depth (32) and max input size (64 KiB).
 */
#ifndef FAN_JSON_MINI_H
#define FAN_JSON_MINI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef enum {
  JSON_NULL = 0,
  JSON_BOOL,
  JSON_NUMBER,
  JSON_STRING,
  JSON_ARRAY,
  JSON_OBJECT,
} json_type_t;

typedef struct json_val json_val_t;

typedef struct {
  char *key;
  json_val_t *val;
} json_kv_t;

struct json_val {
  json_type_t type;
  union {
    bool b;
    struct {
      double num;
      bool is_int;
      int64_t i64;
    } n;
    struct {
      char *ptr;
      size_t len;
    } s;
    struct {
      json_val_t **items;
      size_t len;
      size_t cap;
    } arr;
    struct {
      json_kv_t *entries;
      size_t len;
      size_t cap;
    } obj;
  } u;
};

typedef struct {
  char *data;
  size_t len;
  size_t cap;
  bool oom;
} strbuf_t;

json_val_t *json_parse(const char *src, size_t len, char *err_buf, size_t err_cap);
void json_free(json_val_t *v);

const json_val_t *json_obj_get(const json_val_t *obj, const char *key);
bool json_obj_has_only_keys(const json_val_t *obj, const char *const *allowed, size_t count);
bool json_as_int64(const json_val_t *v, int64_t *out);
bool json_as_double(const json_val_t *v, double *out);
const char *json_as_str(const json_val_t *v);

void sb_init(strbuf_t *sb);
void sb_free(strbuf_t *sb);
void sb_append_mem(strbuf_t *sb, const char *s, size_t n);
void sb_append(strbuf_t *sb, const char *s);
void sb_append_char(strbuf_t *sb, char c);
void sb_appendf(strbuf_t *sb, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
void sb_append_json_str(strbuf_t *sb, const char *s);
void sb_append_json_num_1dp(strbuf_t *sb, double v);

#endif
