/*
 * Native macOS Universal helper (`arm64` + `x86_64`) for `@iyowei/fan`.
 * Zero external runtime dependencies (links only system IOKit & CoreFoundation).
 */
#include <math.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#include "daemon.h"
#include "ipc.h"
#include "json_mini.h"
#include "smc.h"
#include "state_fs.h"
#include "thermal.h"

#define FAN_HELPER_VERSION "1.0.0"

static int assert_fail(const char *msg) {
  fprintf(stderr, "self-test FAILED: %s\n", msg);
  return 1;
}

static int run_self_test(void) {
  /* 1. FourCC roundtrip */
  uint32_t fc = smc_fourcc("F0Ac");
  char uf[5];
  smc_unfourcc(fc, uf);
  if (strcmp(uf, "F0Ac") != 0) return assert_fail("fourcc roundtrip");

  /* 2. JSON parse & strict int vs float & escape */
  char err[128] = {0};
  const char *j = "{\"v\":1,\"op\":\"mutate\",\"rpm\":3200.5,\"s\":\"hi\\n\\\"ok\\\"\"}";
  json_val_t *v = json_parse(j, strlen(j), err, sizeof(err));
  if (v == NULL) return assert_fail("json_parse valid object");
  int64_t iv = 0;
  double dv = 0.0;
  if (!json_as_int64(json_obj_get(v, "v"), &iv) || iv != 1) return assert_fail("json_as_int64");
  if (json_as_int64(json_obj_get(v, "rpm"), &iv))
    return assert_fail("float must not parse as int64");
  if (!json_as_double(json_obj_get(v, "rpm"), &dv) || fabs(dv - 3200.5) > 1e-6)
    return assert_fail("json_as_double");
  const char *sv = json_as_str(json_obj_get(v, "s"));
  if (sv == NULL || strcmp(sv, "hi\n\"ok\"") != 0) return assert_fail("json string escapes");
  json_free(v);

  /* 3. Linear thermal curve (default 45C->63C + custom range) & EMA + 4-miss fail-safe */
  if (compute_floor_boost_rpm(2400.0, 1200.0, 6000.0, true, 45.0) != 2400)
    return assert_fail("boost at 45C");
  if (compute_floor_boost_rpm(1200.0, 1200.0, 6000.0, true, 45.0) != 1200)
    return assert_fail("auto boost at 45C");
  if (compute_floor_boost_rpm(1200.0, 1200.0, 6000.0, true, 54.0) != 3600)
    return assert_fail("linear boost midpoint at 54C");
  if (compute_floor_boost_rpm(2400.0, 1200.0, 6000.0, true, 63.0) != 6000)
    return assert_fail("boost max at 63C");
  if (compute_thermal_boost_rpm(1200.0, 1200.0, 6000.0, true, 58.0, 60.0, 78.0) != 1200)
    return assert_fail("custom boost 60C..78C holds at 58C");
  if (compute_thermal_boost_rpm(1200.0, 1200.0, 6000.0, true, 69.0, 60.0, 78.0) != 3600)
    return assert_fail("custom boost 60C..78C linear midpoint at 69C");
  if (compute_thermal_boost_rpm(1200.0, 1200.0, 6000.0, true, 78.0, 60.0, 78.0) != 6000)
    return assert_fail("custom boost 60C..78C hits max at 78C");

  thermal_state_t ts;
  thermal_state_init(&ts);
  double ema = 0.0;
  if (!update_ema_temp(&ts, true, 50.0, &ema) || fabs(ema - 50.0) > 1e-6)
    return assert_fail("ema init");
  if (!update_ema_temp(&ts, true, 70.0, &ema) || fabs(ema - 61.0) > 1e-6)
    return assert_fail("ema rise 0.55");
  if (!update_ema_temp(&ts, true, 51.0, &ema) || fabs(ema - 58.5) > 1e-6)
    return assert_fail("ema fall 0.25");
  for (int i = 0; i < 3; i++) {
    if (!update_ema_temp(&ts, false, 0.0, &ema) || fabs(ema - 58.5) > 1e-6)
      return assert_fail("ema transient miss holds");
  }
  if (update_ema_temp(&ts, false, 0.0, &ema))
    return assert_fail("ema 4th miss must fail-safe to none");

  /* 4. Live Unix socket mock IPC server: ping, floor mutate, boostTempC, allowlist */
  char dir_tmpl[] = "/tmp/fan-helper-selftest-XXXXXX";
  char *tdir = mkdtemp(dir_tmpl);
  if (tdir == NULL) return assert_fail("mkdtemp");
  char sock_path[512], state_path[512];
  snprintf(sock_path, sizeof(sock_path), "%s/fan.sock", tdir);
  snprintf(state_path, sizeof(state_path), "%s/state.json", tdir);

  pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
  atomic_bool stop = false;
  ipc_server_t srv;
  char serr[256] = {0};
  if (!ipc_server_start(&srv, sock_path, state_path, &ts, &lock, &stop, NULL, NULL, serr,
                        sizeof(serr))) {
    rmdir(tdir);
    return assert_fail(serr);
  }
  srv.mock_smc = true;

  /* Send ping + mutate + boostTempC + disallowed key via real Unix socket */
  struct sockaddr_un addr;
  memset(&addr, 0, sizeof(addr));
  addr.sun_family = AF_UNIX;
  snprintf(addr.sun_path, sizeof(addr.sun_path), "%s", sock_path);

  const char *tests[] = {
      "{\"v\":1,\"op\":\"ping\"}\n",
      ("{\"v\":1,\"op\":\"mutate\",\"requests\":[{\"kind\":\"manual\",\"fanIndex\":0,\"targetRpm\":"
       "3200}],\"persist\":true,\"updates\":{\"0\":{\"mode\":\"manual\",\"kind\":\"rpm\",\"value\":"
       "3200,\"strategy\":\"floor\"}}}\n"),
      ("{\"v\":1,\"op\":\"mutate\",\"requests\":[],\"persist\":true,\"boostTempC\":50,"
       "\"boostFullTempC\":70}\n"),
      "{\"v\":1,\"op\":\"ping\",\"extra\":1}\n",
  };
  const char *expects[] = {
      "\"ok\":true,\"v\":1",
      "\"didPersist\":true",
      "\"boostFullTempC\":70",
      "disallowed keys",
  };
  for (size_t i = 0; i < 4; i++) {
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0 || connect(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
      if (fd >= 0) close(fd);
      ipc_server_stop(&srv);
      return assert_fail("connect mock ipc");
    }
    (void)send(fd, tests[i], strlen(tests[i]), 0);
    char rb[4096] = {0};
    ssize_t rn = recv(fd, rb, sizeof(rb) - 1, 0);
    close(fd);
    if (rn <= 0 || strstr(rb, expects[i]) == NULL) {
      ipc_server_stop(&srv);
      return assert_fail("unexpected mock ipc response");
    }
  }

  /* Verify state.json was persisted atomically and validates (including boostTempC/boostFullTempC)
   */
  fan_persisted_state_t loaded;
  bool exists = false;
  if (!read_and_validate_state(state_path, &loaded, &exists, NULL, 0, NULL, 0) || !exists ||
      !loaded.present[0] || loaded.entries[0].mode != FAN_ENTRY_MANUAL ||
      !loaded.has_boost_temp_c || fabs(loaded.boost_temp_c - 50.0) > 1e-6 ||
      !loaded.has_boost_full_temp_c || fabs(loaded.boost_full_temp_c - 70.0) > 1e-6) {
    ipc_server_stop(&srv);
    return assert_fail("persisted state verification");
  }

  ipc_server_stop(&srv);
  unlink(state_path);
  unlink(sock_path);
  rmdir(tdir);
  pthread_mutex_destroy(&lock);

  printf("{\"ok\":true,\"version\":\"%s\"}\n", FAN_HELPER_VERSION);
  return 0;
}

int main(int argc, char **argv) {
  signal(SIGPIPE, SIG_IGN);
  if (argc < 2) {
    fprintf(stderr, "Usage: fan-helper "
                    "<smc|ipc-client|write-state|install-daemon|uninstall-daemon|daemon|self-test|"
                    "version> ...\n");
    return 2;
  }
  const char *cmd = argv[1];
  if (strcmp(cmd, "version") == 0) {
#if defined(__aarch64__)
    const char *arch = "arm64";
#elif defined(__x86_64__)
    const char *arch = "x86_64";
#else
    const char *arch = "unknown";
#endif
    printf("{\"version\":\"%s\",\"arch\":\"%s\"}\n", FAN_HELPER_VERSION, arch);
    return 0;
  }
  if (strcmp(cmd, "self-test") == 0) {
    return run_self_test();
  }
  if (strcmp(cmd, "smc") == 0) {
    if (argc != 3) {
      fprintf(stderr, "Usage: fan-helper smc <json-payload>\n");
      return 1;
    }
    return cmd_smc(argv[2]);
  }
  if (strcmp(cmd, "ipc-client") == 0) {
    if (argc != 6) {
      fprintf(stderr, "Usage: fan-helper ipc-client <socket-path> <json-payload> <timeout-ms> "
                      "<require-root:0|1>\n");
      return 1;
    }
    return cmd_ipc_client(argv[2], argv[3], strtod(argv[4], NULL), strcmp(argv[5], "1") == 0);
  }
  if (strcmp(cmd, "write-state") == 0) {
    if (argc != 4) {
      fprintf(stderr, "Usage: fan-helper write-state <state-path> <json-content>\n");
      return 1;
    }
    return cmd_write_state(argv[2], argv[3]);
  }
  if (strcmp(cmd, "install-daemon") == 0) {
    if (argc != 7) {
      fprintf(stderr, "Usage: fan-helper install-daemon <plist-path> <plist-body> "
                      "<dest-helper-path> <label> <launchctl-bin>\n");
      return 1;
    }
    return cmd_install_daemon(argv[2], argv[3], argv[4], argv[5], argv[6]);
  }
  if (strcmp(cmd, "uninstall-daemon") == 0) {
    if (argc < 7) {
      fprintf(stderr, "Usage: fan-helper uninstall-daemon <plist-path> <dest-helper-path> <label> "
                      "<launchctl-bin> <socket-path> [purge:0|1] [state-path] [log-path]\n");
      return 1;
    }
    bool purge = (argc >= 8 && strcmp(argv[7], "1") == 0);
    const char *st_path = argc >= 9 ? argv[8] : "";
    const char *lg_path = argc >= 10 ? argv[9] : "";
    return cmd_uninstall_daemon(argv[2], argv[3], argv[4], argv[5], argv[6], purge, st_path,
                                lg_path);
  }
  if (strcmp(cmd, "daemon") == 0) {
    const char *st_path = "/Library/Application Support/iyowei-fan/state.json";
    const char *sk_path = "/Library/Application Support/iyowei-fan/fan.sock";
    for (int i = 2; i < argc; i++) {
      if (strcmp(argv[i], "--state") == 0 && i + 1 < argc) {
        st_path = argv[++i];
      } else if (strcmp(argv[i], "--socket") == 0 && i + 1 < argc) {
        sk_path = argv[++i];
      } else {
        fprintf(stderr, "Unknown daemon argument: %s\n", argv[i]);
        return 1;
      }
    }
    return cmd_daemon(st_path, sk_path);
  }
  fprintf(stderr, "Unknown fan-helper subcommand: %s\n", cmd);
  return 2;
}
