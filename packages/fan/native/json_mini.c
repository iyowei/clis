#include "json_mini.h"

#include <ctype.h>
#include <errno.h>
#include <math.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define JSON_MAX_DEPTH 32
#define JSON_MAX_INPUT (64u * 1024u)

typedef struct {
  const char *src;
  size_t len;
  size_t pos;
  char *err;
  size_t err_cap;
} parser_t;

static void set_err(parser_t *p, const char *msg) {
  if (p->err != NULL && p->err_cap > 0 && p->err[0] == '\0') {
    snprintf(p->err, p->err_cap, "%s at byte %zu", msg, p->pos);
  }
}

static void skip_ws(parser_t *p) {
  while (p->pos < p->len) {
    char c = p->src[p->pos];
    if (c == ' ' || c == '\t' || c == '\n' || c == '\r') {
      p->pos++;
    } else {
      break;
    }
  }
}

static json_val_t *alloc_val(json_type_t t) {
  json_val_t *v = calloc(1, sizeof(json_val_t));
  if (v != NULL) v->type = t;
  return v;
}

void json_free(json_val_t *v) {
  if (v == NULL) return;
  switch (v->type) {
  case JSON_STRING: free(v->u.s.ptr); break;
  case JSON_ARRAY:
    for (size_t i = 0; i < v->u.arr.len; i++)
      json_free(v->u.arr.items[i]);
    free(v->u.arr.items);
    break;
  case JSON_OBJECT:
    for (size_t i = 0; i < v->u.obj.len; i++) {
      free(v->u.obj.entries[i].key);
      json_free(v->u.obj.entries[i].val);
    }
    free(v->u.obj.entries);
    break;
  default: break;
  }
  free(v);
}

static int hex_val(char c) {
  if (c >= '0' && c <= '9') return c - '0';
  if (c >= 'a' && c <= 'f') return c - 'a' + 10;
  if (c >= 'A' && c <= 'F') return c - 'A' + 10;
  return -1;
}

static bool parse_hex4(parser_t *p, uint32_t *out) {
  if (p->pos + 4 > p->len) return false;
  uint32_t v = 0;
  for (int i = 0; i < 4; i++) {
    int d = hex_val(p->src[p->pos + (size_t)i]);
    if (d < 0) return false;
    v = (v << 4) | (uint32_t)d;
  }
  p->pos += 4;
  *out = v;
  return true;
}

static void sb_append_utf8(strbuf_t *sb, uint32_t cp) {
  if (cp <= 0x7Fu) {
    sb_append_char(sb, (char)cp);
  } else if (cp <= 0x7FFu) {
    sb_append_char(sb, (char)(0xC0u | (cp >> 6)));
    sb_append_char(sb, (char)(0x80u | (cp & 0x3Fu)));
  } else if (cp <= 0xFFFFu) {
    sb_append_char(sb, (char)(0xE0u | (cp >> 12)));
    sb_append_char(sb, (char)(0x80u | ((cp >> 6) & 0x3Fu)));
    sb_append_char(sb, (char)(0x80u | (cp & 0x3Fu)));
  } else if (cp <= 0x10FFFFu) {
    sb_append_char(sb, (char)(0xF0u | (cp >> 18)));
    sb_append_char(sb, (char)(0x80u | ((cp >> 12) & 0x3Fu)));
    sb_append_char(sb, (char)(0x80u | ((cp >> 6) & 0x3Fu)));
    sb_append_char(sb, (char)(0x80u | (cp & 0x3Fu)));
  }
}

static char *parse_string_raw(parser_t *p, size_t *out_len) {
  if (p->pos >= p->len || p->src[p->pos] != '"') {
    set_err(p, "expected '\"'");
    return NULL;
  }
  p->pos++;
  strbuf_t sb;
  sb_init(&sb);
  while (p->pos < p->len) {
    unsigned char c = (unsigned char)p->src[p->pos++];
    if (c == '"') {
      if (sb.oom) {
        sb_free(&sb);
        set_err(p, "out of memory");
        return NULL;
      }
      if (out_len != NULL) *out_len = sb.len;
      return sb.data != NULL ? sb.data : strdup("");
    }
    if (c < 0x20u) {
      sb_free(&sb);
      set_err(p, "unescaped control character in string");
      return NULL;
    }
    if (c != '\\') {
      sb_append_char(&sb, (char)c);
      continue;
    }
    if (p->pos >= p->len) {
      sb_free(&sb);
      set_err(p, "unterminated escape");
      return NULL;
    }
    char e = p->src[p->pos++];
    switch (e) {
    case '"': sb_append_char(&sb, '"'); break;
    case '\\': sb_append_char(&sb, '\\'); break;
    case '/': sb_append_char(&sb, '/'); break;
    case 'b': sb_append_char(&sb, '\b'); break;
    case 'f': sb_append_char(&sb, '\f'); break;
    case 'n': sb_append_char(&sb, '\n'); break;
    case 'r': sb_append_char(&sb, '\r'); break;
    case 't': sb_append_char(&sb, '\t'); break;
    case 'u': {
      uint32_t u1 = 0;
      if (!parse_hex4(p, &u1)) {
        sb_free(&sb);
        set_err(p, "invalid \\u escape");
        return NULL;
      }
      if (u1 >= 0xD800u && u1 <= 0xDBFFu) {
        if (p->pos + 2 <= p->len && p->src[p->pos] == '\\' && p->src[p->pos + 1] == 'u') {
          p->pos += 2;
          uint32_t u2 = 0;
          if (!parse_hex4(p, &u2) || u2 < 0xDC00u || u2 > 0xDFFFu) {
            sb_free(&sb);
            set_err(p, "invalid surrogate pair");
            return NULL;
          }
          uint32_t cp = 0x10000u + (((u1 - 0xD800u) << 10) | (u2 - 0xDC00u));
          sb_append_utf8(&sb, cp);
        } else {
          sb_free(&sb);
          set_err(p, "unpaired high surrogate");
          return NULL;
        }
      } else if (u1 >= 0xDC00u && u1 <= 0xDFFFu) {
        sb_free(&sb);
        set_err(p, "unpaired low surrogate");
        return NULL;
      } else if (u1 == 0u) {
        sb_free(&sb);
        set_err(p, "NUL byte not allowed in JSON string");
        return NULL;
      } else {
        sb_append_utf8(&sb, u1);
      }
      break;
    }
    default:
      sb_free(&sb);
      set_err(p, "invalid escape sequence");
      return NULL;
    }
  }
  sb_free(&sb);
  set_err(p, "unterminated string");
  return NULL;
}

static json_val_t *parse_value(parser_t *p, int depth);

static json_val_t *parse_number(parser_t *p) {
  size_t start = p->pos;
  bool is_float = false;
  if (p->pos < p->len && p->src[p->pos] == '-') p->pos++;
  if (p->pos >= p->len) {
    set_err(p, "invalid number");
    return NULL;
  }
  if (p->src[p->pos] == '0') {
    p->pos++;
  } else if (p->src[p->pos] >= '1' && p->src[p->pos] <= '9') {
    while (p->pos < p->len && isdigit((unsigned char)p->src[p->pos]))
      p->pos++;
  } else {
    set_err(p, "invalid number");
    return NULL;
  }
  if (p->pos < p->len && p->src[p->pos] == '.') {
    is_float = true;
    p->pos++;
    if (p->pos >= p->len || !isdigit((unsigned char)p->src[p->pos])) {
      set_err(p, "invalid fraction");
      return NULL;
    }
    while (p->pos < p->len && isdigit((unsigned char)p->src[p->pos]))
      p->pos++;
  }
  if (p->pos < p->len && (p->src[p->pos] == 'e' || p->src[p->pos] == 'E')) {
    is_float = true;
    p->pos++;
    if (p->pos < p->len && (p->src[p->pos] == '+' || p->src[p->pos] == '-')) p->pos++;
    if (p->pos >= p->len || !isdigit((unsigned char)p->src[p->pos])) {
      set_err(p, "invalid exponent");
      return NULL;
    }
    while (p->pos < p->len && isdigit((unsigned char)p->src[p->pos]))
      p->pos++;
  }
  size_t nlen = p->pos - start;
  if (nlen >= 128) {
    set_err(p, "number too long");
    return NULL;
  }
  char buf[128];
  memcpy(buf, p->src + start, nlen);
  buf[nlen] = '\0';

  errno = 0;
  char *endp = NULL;
  double d = strtod(buf, &endp);
  if (errno != 0 || endp != buf + nlen || !isfinite(d)) {
    set_err(p, "number out of range");
    return NULL;
  }

  json_val_t *v = alloc_val(JSON_NUMBER);
  if (v == NULL) return NULL;
  v->u.n.num = d;
  if (!is_float) {
    errno = 0;
    char *iend = NULL;
    long long iv = strtoll(buf, &iend, 10);
    if (errno == 0 && iend == buf + nlen) {
      v->u.n.is_int = true;
      v->u.n.i64 = (int64_t)iv;
    }
  }
  return v;
}

static json_val_t *parse_array(parser_t *p, int depth) {
  p->pos++; /* '[' */
  json_val_t *arr = alloc_val(JSON_ARRAY);
  if (arr == NULL) return NULL;
  skip_ws(p);
  if (p->pos < p->len && p->src[p->pos] == ']') {
    p->pos++;
    return arr;
  }
  while (true) {
    skip_ws(p);
    json_val_t *item = parse_value(p, depth + 1);
    if (item == NULL) {
      json_free(arr);
      return NULL;
    }
    if (arr->u.arr.len == arr->u.arr.cap) {
      size_t ncap = arr->u.arr.cap == 0 ? 8 : arr->u.arr.cap * 2;
      json_val_t **ni = realloc(arr->u.arr.items, ncap * sizeof(json_val_t *));
      if (ni == NULL) {
        json_free(item);
        json_free(arr);
        set_err(p, "out of memory");
        return NULL;
      }
      memset(ni + arr->u.arr.cap, 0, (ncap - arr->u.arr.cap) * sizeof(json_val_t *));
      arr->u.arr.items = ni;
      arr->u.arr.cap = ncap;
    }
    arr->u.arr.items[arr->u.arr.len++] = item;
    skip_ws(p);
    if (p->pos < p->len && p->src[p->pos] == ',') {
      p->pos++;
      continue;
    }
    if (p->pos < p->len && p->src[p->pos] == ']') {
      p->pos++;
      return arr;
    }
    json_free(arr);
    set_err(p, "expected ',' or ']'");
    return NULL;
  }
}

static json_val_t *parse_object(parser_t *p, int depth) {
  p->pos++; /* '{' */
  json_val_t *obj = alloc_val(JSON_OBJECT);
  if (obj == NULL) return NULL;
  skip_ws(p);
  if (p->pos < p->len && p->src[p->pos] == '}') {
    p->pos++;
    return obj;
  }
  while (true) {
    skip_ws(p);
    size_t klen = 0;
    char *key = parse_string_raw(p, &klen);
    if (key == NULL) {
      json_free(obj);
      return NULL;
    }
    skip_ws(p);
    if (p->pos >= p->len || p->src[p->pos] != ':') {
      free(key);
      json_free(obj);
      set_err(p, "expected ':'");
      return NULL;
    }
    p->pos++;
    skip_ws(p);
    json_val_t *val = parse_value(p, depth + 1);
    if (val == NULL) {
      free(key);
      json_free(obj);
      return NULL;
    }
    /* Duplicate key overwrites previous value (matching JSON.parse / python json.loads). */
    bool replaced = false;
    for (size_t i = 0; i < obj->u.obj.len; i++) {
      if (obj->u.obj.entries[i].key != NULL && strcmp(obj->u.obj.entries[i].key, key) == 0) {
        json_free(obj->u.obj.entries[i].val);
        obj->u.obj.entries[i].val = val;
        free(key);
        replaced = true;
        break;
      }
    }
    if (!replaced) {
      if (obj->u.obj.len == obj->u.obj.cap) {
        size_t ncap = obj->u.obj.cap == 0 ? 8 : obj->u.obj.cap * 2;
        json_kv_t *ne = realloc(obj->u.obj.entries, ncap * sizeof(json_kv_t));
        if (ne == NULL) {
          free(key);
          json_free(val);
          json_free(obj);
          set_err(p, "out of memory");
          return NULL;
        }
        memset(ne + obj->u.obj.cap, 0, (ncap - obj->u.obj.cap) * sizeof(json_kv_t));
        obj->u.obj.entries = ne;
        obj->u.obj.cap = ncap;
      }
      obj->u.obj.entries[obj->u.obj.len].key = key;
      obj->u.obj.entries[obj->u.obj.len].val = val;
      obj->u.obj.len++;
    }
    skip_ws(p);
    if (p->pos < p->len && p->src[p->pos] == ',') {
      p->pos++;
      continue;
    }
    if (p->pos < p->len && p->src[p->pos] == '}') {
      p->pos++;
      return obj;
    }
    json_free(obj);
    set_err(p, "expected ',' or '}'");
    return NULL;
  }
}

static json_val_t *parse_value(parser_t *p, int depth) {
  if (depth > JSON_MAX_DEPTH) {
    set_err(p, "JSON nesting too deep");
    return NULL;
  }
  skip_ws(p);
  if (p->pos >= p->len) {
    set_err(p, "unexpected end of input");
    return NULL;
  }
  char c = p->src[p->pos];
  if (c == '{') return parse_object(p, depth);
  if (c == '[') return parse_array(p, depth);
  if (c == '"') {
    size_t slen = 0;
    char *s = parse_string_raw(p, &slen);
    if (s == NULL) return NULL;
    json_val_t *v = alloc_val(JSON_STRING);
    if (v == NULL) {
      free(s);
      return NULL;
    }
    v->u.s.ptr = s;
    v->u.s.len = slen;
    return v;
  }
  if (c == '-' || isdigit((unsigned char)c)) return parse_number(p);
  if (p->pos + 4 <= p->len && memcmp(p->src + p->pos, "true", 4) == 0) {
    p->pos += 4;
    json_val_t *v = alloc_val(JSON_BOOL);
    if (v != NULL) v->u.b = true;
    return v;
  }
  if (p->pos + 5 <= p->len && memcmp(p->src + p->pos, "false", 5) == 0) {
    p->pos += 5;
    json_val_t *v = alloc_val(JSON_BOOL);
    if (v != NULL) v->u.b = false;
    return v;
  }
  if (p->pos + 4 <= p->len && memcmp(p->src + p->pos, "null", 4) == 0) {
    p->pos += 4;
    return alloc_val(JSON_NULL);
  }
  set_err(p, "unexpected token");
  return NULL;
}

json_val_t *json_parse(const char *src, size_t len, char *err_buf, size_t err_cap) {
  if (err_buf != NULL && err_cap > 0) err_buf[0] = '\0';
  if (src == NULL || len == 0 || len > JSON_MAX_INPUT) {
    if (err_buf != NULL && err_cap > 0) {
      snprintf(err_buf, err_cap, "invalid JSON input size");
    }
    return NULL;
  }
  parser_t p = {src, len, 0, err_buf, err_cap};
  json_val_t *v = parse_value(&p, 0);
  if (v == NULL) return NULL;
  skip_ws(&p);
  if (p.pos != p.len) {
    json_free(v);
    set_err(&p, "trailing characters after JSON value");
    return NULL;
  }
  return v;
}

const json_val_t *json_obj_get(const json_val_t *obj, const char *key) {
  if (obj == NULL || obj->type != JSON_OBJECT || key == NULL) return NULL;
  for (size_t i = 0; i < obj->u.obj.len; i++) {
    if (strcmp(obj->u.obj.entries[i].key, key) == 0) {
      return obj->u.obj.entries[i].val;
    }
  }
  return NULL;
}

bool json_obj_has_only_keys(const json_val_t *obj, const char *const *allowed, size_t count) {
  if (obj == NULL || obj->type != JSON_OBJECT) return false;
  for (size_t i = 0; i < obj->u.obj.len; i++) {
    bool ok = false;
    for (size_t j = 0; j < count; j++) {
      if (strcmp(obj->u.obj.entries[i].key, allowed[j]) == 0) {
        ok = true;
        break;
      }
    }
    if (!ok) return false;
  }
  return true;
}

bool json_as_int64(const json_val_t *v, int64_t *out) {
  if (v == NULL || v->type != JSON_NUMBER || !v->u.n.is_int) return false;
  if (out != NULL) *out = v->u.n.i64;
  return true;
}

bool json_as_double(const json_val_t *v, double *out) {
  if (v == NULL || v->type != JSON_NUMBER || !isfinite(v->u.n.num)) return false;
  if (out != NULL) *out = v->u.n.num;
  return true;
}

const char *json_as_str(const json_val_t *v) {
  if (v == NULL || v->type != JSON_STRING) return NULL;
  return v->u.s.ptr;
}

void sb_init(strbuf_t *sb) {
  sb->data = NULL;
  sb->len = 0;
  sb->cap = 0;
  sb->oom = false;
}

void sb_free(strbuf_t *sb) {
  free(sb->data);
  sb->data = NULL;
  sb->len = 0;
  sb->cap = 0;
}

static bool sb_grow(strbuf_t *sb, size_t extra) {
  if (sb->oom) return false;
  size_t need = sb->len + extra + 1;
  if (need <= sb->cap) return true;
  size_t ncap = sb->cap == 0 ? 128 : sb->cap;
  while (ncap < need) {
    if (ncap > SIZE_MAX / 2) {
      sb->oom = true;
      return false;
    }
    ncap *= 2;
  }
  char *nd = realloc(sb->data, ncap);
  if (nd == NULL) {
    sb->oom = true;
    return false;
  }
  sb->data = nd;
  sb->cap = ncap;
  return true;
}

void sb_append_mem(strbuf_t *sb, const char *s, size_t n) {
  if (n == 0 || !sb_grow(sb, n)) return;
  memcpy(sb->data + sb->len, s, n);
  sb->len += n;
  sb->data[sb->len] = '\0';
}

void sb_append(strbuf_t *sb, const char *s) {
  if (s != NULL) sb_append_mem(sb, s, strlen(s));
}

void sb_append_char(strbuf_t *sb, char c) {
  sb_append_mem(sb, &c, 1);
}

void sb_appendf(strbuf_t *sb, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  char stack_buf[256];
  int n = vsnprintf(stack_buf, sizeof(stack_buf), fmt, ap);
  va_end(ap);
  if (n < 0) return;
  if ((size_t)n < sizeof(stack_buf)) {
    sb_append_mem(sb, stack_buf, (size_t)n);
    return;
  }
  char *heap = malloc((size_t)n + 1);
  if (heap == NULL) {
    sb->oom = true;
    return;
  }
  va_start(ap, fmt);
  vsnprintf(heap, (size_t)n + 1, fmt, ap);
  va_end(ap);
  sb_append_mem(sb, heap, (size_t)n);
  free(heap);
}

void sb_append_json_str(strbuf_t *sb, const char *s) {
  sb_append_char(sb, '"');
  if (s != NULL) {
    for (const unsigned char *p = (const unsigned char *)s; *p != '\0'; p++) {
      unsigned char c = *p;
      switch (c) {
      case '"': sb_append(sb, "\\\""); break;
      case '\\': sb_append(sb, "\\\\"); break;
      case '\b': sb_append(sb, "\\b"); break;
      case '\f': sb_append(sb, "\\f"); break;
      case '\n': sb_append(sb, "\\n"); break;
      case '\r': sb_append(sb, "\\r"); break;
      case '\t': sb_append(sb, "\\t"); break;
      default:
        if (c < 0x20u) {
          sb_appendf(sb, "\\u%04x", (unsigned)c);
        } else {
          sb_append_char(sb, (char)c);
        }
        break;
      }
    }
  }
  sb_append_char(sb, '"');
}

void sb_append_json_num_1dp(strbuf_t *sb, double v) {
  if (!isfinite(v) || fabs(v) > 1e12) {
    sb_append(sb, "0");
    return;
  }
  double r = floor(v * 10.0 + (v >= 0.0 ? 0.5 : -0.5)) / 10.0;
  if (r == -0.0) r = 0.0;
  if (fabs(r - round(r)) < 1e-9) {
    sb_appendf(sb, "%lld", (long long)llround(r));
  } else {
    sb_appendf(sb, "%.1f", r);
  }
}
