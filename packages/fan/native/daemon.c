#include "daemon.h"

#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOMessage.h>
#include <IOKit/pwr_mgt/IOPMLib.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "ipc.h"
#include "smc.h"
#include "state_fs.h"
#include "thermal.h"

typedef struct {
  const char *state_path;
  const char *socket_path;
  io_service_t pm_svc;
  io_connect_t root_port;
  atomic_bool system_sleeping;
  bool dark_wake;
  atomic_bool suspended;
  thermal_state_t thermal;
  pthread_mutex_t smc_lock;
} daemon_ctx_t;

static atomic_bool g_shutdown_flag = false;
static atomic_bool g_smc_interrupt_flag = false;
static atomic_int g_shutdown_sig = 0;
static atomic_int g_sig_pipe[2] = {-1, -1};

static void on_shutdown_signal(int signum) {
  int saved = errno;
  atomic_store(&g_shutdown_sig, signum);
  atomic_store(&g_shutdown_flag, true);
  atomic_store(&g_smc_interrupt_flag, true);
  int wfd = atomic_load(&g_sig_pipe[1]);
  if (wfd >= 0) {
    uint8_t b = 1;
    ssize_t n = write(wfd, &b, 1);
    (void)n;
  }
  errno = saved;
}

static void close_sig_pipe(void) {
  for (int i = 0; i < 2; i++) {
    int fd = atomic_exchange(&g_sig_pipe[i], -1);
    if (fd >= 0) close(fd);
  }
}

static void on_sig_pipe_cb(CFFileDescriptorRef f, CFOptionFlags callBackTypes, void *info) {
  (void)callBackTypes;
  CFRunLoopRef rl = (CFRunLoopRef)info;
  int fd = CFFileDescriptorGetNativeDescriptor(f);
  uint8_t buf[64];
  while (fd >= 0 && read(fd, buf, sizeof(buf)) > 0) {
  }
  if (rl != NULL) CFRunLoopStop(rl);
}

/* Returns -1 if missing/non-bool, 0 if false, 1 if true. */
#ifdef FAN_TEST_BUILD
int (*g_test_read_pm_bool)(io_service_t pm_svc, const char *key_cstr) = NULL;
#endif

static int read_pm_bool(io_service_t pm_svc, CFStringRef key) {
#ifdef FAN_TEST_BUILD
  if (g_test_read_pm_bool != NULL) {
    char kbuf[128] = {0};
    if (CFStringGetCString(key, kbuf, sizeof(kbuf), kCFStringEncodingUTF8)) {
      return g_test_read_pm_bool(pm_svc, kbuf);
    }
    return -1;
  }
#endif
  if (!pm_svc) return -1;
  CFTypeRef val = IORegistryEntryCreateCFProperty(pm_svc, key, kCFAllocatorDefault, 0);
  if (val == NULL) return -1;
  int out = -1;
  if (CFGetTypeID(val) == CFBooleanGetTypeID()) {
    out = CFBooleanGetValue((CFBooleanRef)val) ? 1 : 0;
  }
  CFRelease(val);
  return out;
}

static bool is_initial_dark_wake(io_service_t pm_svc) {
  if (!pm_svc) return false;
  int full_wake = read_pm_bool(pm_svc, CFSTR("IOPMUserTriggeredFullWake"));
  if (full_wake != 0) return false;
  int user_active = read_pm_bool(pm_svc, CFSTR("IOPMUserIsActive"));
  return user_active != 1;
}

static bool is_promoted_to_full_wake(io_service_t pm_svc) {
  if (!pm_svc) return true;
  if (read_pm_bool(pm_svc, CFSTR("IOPMUserIsActive")) == 1) return true;
  return read_pm_bool(pm_svc, CFSTR("IOPMUserTriggeredFullWake")) == 1;
}

static bool should_suspend_fans(io_service_t pm_svc, bool system_sleeping, bool dark_wake,
                                const char **out_reason) {
  if (system_sleeping) {
    if (out_reason) *out_reason = "system-sleep";
    return true;
  }
  int clamshell_closed = read_pm_bool(pm_svc, CFSTR("AppleClamshellState"));
  if (clamshell_closed == 1) {
    int causes_sleep = read_pm_bool(pm_svc, CFSTR("AppleClamshellCausesSleep"));
    if (causes_sleep != 0) {
      if (out_reason) *out_reason = "clamshell-closed";
      return true;
    }
  }
  if (dark_wake && !is_promoted_to_full_wake(pm_svc)) {
    if (out_reason) *out_reason = "dark-wake";
    return true;
  }
  if (out_reason) *out_reason = "active";
  return false;
}

static void release_manual_fans_to_auto(const char *reason) {
  for (int attempt = 0; attempt < 4; attempt++) {
    io_connect_t conn = 0;
    char err[256] = {0};
    if (smc_open(&conn, err, sizeof(err)) != 0) {
      if (attempt == 3) {
        fan_log("%s: failed to release manual fans: %s", reason, err);
      } else {
        fan_sleep_sec(0.1);
      }
      continue;
    }
    char summary[256] = {0};
    smc_release_all_manual(conn, summary, sizeof(summary));
    smc_close(conn);
    if (summary[0] != '\0') {
      fan_log("%s: released %s", reason, summary);
    }
    return;
  }
}

static void apply_saved_state(daemon_ctx_t *ctx, const char *reason) {
  for (int attempt = 0; attempt < 10; attempt++) {
    if (atomic_load(&g_shutdown_flag)) return;
    pthread_mutex_lock(&ctx->smc_lock);
    if (should_suspend_fans(ctx->pm_svc, atomic_load(&ctx->system_sleeping), ctx->dark_wake,
                            NULL)) {
      char abort_reason[128];
      snprintf(abort_reason, sizeof(abort_reason), "%s-abort", reason);
      fan_log("%s: aborted restore because system entered sleep/clamshell", reason);
      atomic_store(&ctx->suspended, true);
      thermal_state_reset_runtime(&ctx->thermal);
      release_manual_fans_to_auto(abort_reason);
      pthread_mutex_unlock(&ctx->smc_lock);
      return;
    }
    int64_t mns = 0;
    bool has_mns = stat_mtime_ns(ctx->state_path, &mns);
    fan_persisted_state_t cfg;
    bool exists = false;
    char em[256] = {0};
    if (!read_and_validate_state(ctx->state_path, &cfg, &exists, NULL, 0, em, sizeof(em))) {
      pthread_mutex_unlock(&ctx->smc_lock);
      fan_log("%s: failed to read %s: %s", reason, ctx->state_path, em);
      return;
    }
    ctx->thermal.has_mtime = has_mns;
    ctx->thermal.mtime_ns = mns;
    ctx->thermal.has_cfg = exists;
    ctx->thermal.cfg = cfg;
    thermal_state_reset_runtime(&ctx->thermal);
    if (!exists) {
      pthread_mutex_unlock(&ctx->smc_lock);
      return;
    }
    bool has_thermal = state_has_any_thermal_managed(&cfg);
    double boost_start = state_resolve_boost_temp_c(&cfg);
    double boost_full = state_resolve_boost_full_temp_c(&cfg);
    io_connect_t conn = 0;
    char err[256] = {0};
    if (smc_open(&conn, err, sizeof(err)) != 0) {
      pthread_mutex_unlock(&ctx->smc_lock);
      if (attempt == 9)
        fan_log("%s: SMC apply failed after retries: %s", reason, err);
      else
        fan_sleep_sec(0.5);
      continue;
    }
    int count = smc_read_fan_count(conn);
    double ema_temp = 0.0;
    bool has_ema = false;
    if (has_thermal) {
      double raw_t = 0.0;
      bool has_raw = read_best_hotspot_temp(conn, &ctx->thermal.temp_cache, &raw_t);
      has_ema = update_ema_temp(&ctx->thermal, has_raw, raw_t, &ema_temp);
    }
    strbuf_t applied;
    sb_init(&applied);
    bool any_auto = false;
    bool failed = false;

    for (int idx = 0; idx < count && idx < SMC_MAX_FANS; idx++) {
      if (!cfg.present[idx]) continue;
      const fan_persisted_entry_t *e = &cfg.entries[idx];
      if (e->mode == FAN_ENTRY_AUTO) {
        if (has_ema && ema_temp > boost_start) {
          char kmn[8], kmx[8], ktg[8];
          snprintf(kmn, sizeof(kmn), "F%XMn", idx);
          snprintf(kmx, sizeof(kmx), "F%XMx", idx);
          snprintf(ktg, sizeof(ktg), "F%XTg", idx);
          double mn = 0.0, mx = 0.0;
          if (!smc_read_key(conn, kmn, &mn, err, sizeof(err)) ||
              !smc_read_key(conn, kmx, &mx, err, sizeof(err))) {
            failed = true;
            break;
          }
          int target =
              compute_thermal_boost_rpm(mn, mn, mx, true, ema_temp, boost_start, boost_full);
          bool cur_manual = smc_is_fan_manual(conn, idx);
          double cur_tg = 0.0;
          bool has_tg = smc_read_key_opt(conn, ktg, &cur_tg);
          if (!cur_manual || !has_tg || fabs(cur_tg - (double)target) >= 1.0) {
            if (!smc_set_fan_mode(conn, idx, true, err, sizeof(err)) ||
                !smc_write_key(conn, ktg, (double)target, err, sizeof(err))) {
              failed = true;
              break;
            }
            sb_appendf(&applied, "%sF%d=%dRPM(auto-boost)", applied.len > 0 ? ", " : "", idx,
                       target);
          }
          ctx->thermal.auto_active[idx] = true;
          ctx->thermal.has_last_target[idx] = true;
          ctx->thermal.last_targets[idx] = (double)target;
          continue;
        }
        if (smc_is_fan_manual(conn, idx)) {
          if (!smc_set_fan_mode(conn, idx, false, err, sizeof(err))) {
            failed = true;
            break;
          }
          any_auto = true;
          sb_appendf(&applied, "%sF%d=auto", applied.len > 0 ? ", " : "", idx);
        }
        ctx->thermal.auto_active[idx] = false;
        ctx->thermal.has_last_target[idx] = false;
        continue;
      }
      if (e->mode != FAN_ENTRY_MANUAL) continue;
      char kmn[8], kmx[8], ktg[8];
      snprintf(kmn, sizeof(kmn), "F%XMn", idx);
      snprintf(kmx, sizeof(kmx), "F%XMx", idx);
      snprintf(ktg, sizeof(ktg), "F%XTg", idx);
      double mn = 0.0, mx = 0.0;
      if (!smc_read_key(conn, kmn, &mn, err, sizeof(err)) ||
          !smc_read_key(conn, kmx, &mx, err, sizeof(err))) {
        failed = true;
        break;
      }
      int base_rpm = resolve_entry_base_rpm(e, mn, mx);
      int target = is_floor_entry(e) ? compute_thermal_boost_rpm((double)base_rpm, mn, mx, has_ema,
                                                                 ema_temp, boost_start, boost_full)
                                     : base_rpm;

      bool cur_manual = smc_is_fan_manual(conn, idx);
      double cur_tg = 0.0;
      bool has_tg = smc_read_key_opt(conn, ktg, &cur_tg);
      if (!cur_manual || !has_tg || fabs(cur_tg - (double)target) >= 1.0) {
        if (!smc_set_fan_mode(conn, idx, true, err, sizeof(err)) ||
            !smc_write_key(conn, ktg, (double)target, err, sizeof(err))) {
          failed = true;
          break;
        }
        sb_appendf(&applied, "%sF%d=%dRPM", applied.len > 0 ? ", " : "", idx, target);
      }
      ctx->thermal.auto_active[idx] = false;
      ctx->thermal.has_last_target[idx] = true;
      ctx->thermal.last_targets[idx] = (double)target;
    }
    if (!failed && any_auto) smc_sync_ftst_if_all_auto(conn, count);
    smc_close(conn);
    pthread_mutex_unlock(&ctx->smc_lock);
    if (!failed) {
      if (!applied.oom && applied.data != NULL && applied.len > 0) {
        fan_log("%s: applied %s", reason, applied.data);
      }
      sb_free(&applied);
      return;
    }
    sb_free(&applied);
    if (attempt == 9)
      fan_log("%s: SMC apply failed after retries: %s", reason, err);
    else
      fan_sleep_sec(0.5);
  }
}

static bool lock_smc_bounded(pthread_mutex_t *lock, double timeout_sec) {
  double deadline = fan_monotonic_sec() + timeout_sec;
  while (pthread_mutex_trylock(lock) != 0) {
    if (fan_monotonic_sec() >= deadline) return false;
    fan_sleep_sec(0.02);
  }
  return true;
}

static void daemon_reconcile(daemon_ctx_t *ctx, const char *trigger, bool force_check_on_wake) {
  if (ctx->dark_wake && is_promoted_to_full_wake(ctx->pm_svc)) {
    ctx->dark_wake = false;
  }
  const char *reason = "active";
  bool sleeping = atomic_load(&ctx->system_sleeping);
  bool want_suspend = should_suspend_fans(ctx->pm_svc, sleeping, ctx->dark_wake, &reason);
  bool cur_suspended = atomic_load(&ctx->suspended);
  if (want_suspend && !cur_suspended) {
    atomic_store(&ctx->suspended, true);
    char tag[128];
    snprintf(tag, sizeof(tag), "%s:%s", trigger, reason);
    if (sleeping) {
      if (lock_smc_bounded(&ctx->smc_lock, 1.5)) {
        thermal_state_reset_runtime(&ctx->thermal);
        release_manual_fans_to_auto(tag);
        pthread_mutex_unlock(&ctx->smc_lock);
      } else {
        fan_log("%s: timed out acquiring SMC lock before sleep", tag);
      }
    } else {
      pthread_mutex_lock(&ctx->smc_lock);
      thermal_state_reset_runtime(&ctx->thermal);
      release_manual_fans_to_auto(tag);
      pthread_mutex_unlock(&ctx->smc_lock);
    }
  } else if (!want_suspend && cur_suspended) {
    atomic_store(&ctx->suspended, false);
    apply_saved_state(ctx, trigger);
  } else if (want_suspend && force_check_on_wake) {
    char tag[128];
    snprintf(tag, sizeof(tag), "%s:%s", trigger, reason);
    pthread_mutex_lock(&ctx->smc_lock);
    thermal_state_reset_runtime(&ctx->thermal);
    release_manual_fans_to_auto(tag);
    pthread_mutex_unlock(&ctx->smc_lock);
  }
}

static void on_power_cb(void *refcon, io_service_t service, natural_t msg_type, void *msg_arg) {
  (void)service;
  daemon_ctx_t *ctx = (daemon_ctx_t *)refcon;
  if (msg_type == kIOMessageCanSystemSleep) {
    IOAllowPowerChange(ctx->root_port, (long)msg_arg);
  } else if (msg_type == kIOMessageSystemWillSleep) {
    atomic_store(&ctx->system_sleeping, true);
    atomic_store(&g_smc_interrupt_flag, true);
    ctx->dark_wake = false;
    daemon_reconcile(ctx, "sleep", false);
    IOAllowPowerChange(ctx->root_port, (long)msg_arg);
  } else if (msg_type == kIOMessageSystemHasPoweredOn) {
    atomic_store(&ctx->system_sleeping, false);
    if (!atomic_load(&g_shutdown_flag)) atomic_store(&g_smc_interrupt_flag, false);
    fan_sleep_sec(0.5);
    ctx->dark_wake = is_initial_dark_wake(ctx->pm_svc);
    daemon_reconcile(ctx, "wake", true);
  }
}

static void on_interest_cb(void *refcon, io_service_t service, natural_t msg_type, void *msg_arg) {
  (void)service;
  (void)msg_type;
  (void)msg_arg;
  daemon_ctx_t *ctx = (daemon_ctx_t *)refcon;
  if (!atomic_load(&ctx->system_sleeping)) {
    daemon_reconcile(ctx, "pm-state", false);
  }
}

static void on_thermal_timer_cb(CFRunLoopTimerRef timer, void *info) {
  (void)timer;
  daemon_ctx_t *ctx = (daemon_ctx_t *)info;
  if (atomic_load(&ctx->system_sleeping) || atomic_load(&ctx->suspended)) return;
  if (pthread_mutex_trylock(&ctx->smc_lock) == 0) {
    run_thermal_floor_tick(&ctx->thermal, ctx->state_path);
    pthread_mutex_unlock(&ctx->smc_lock);
  }
}

int cmd_daemon(const char *state_path, const char *socket_path) {
  signal(SIGPIPE, SIG_IGN);
  fan_log("fan-daemon started (state=%s, socket=%s)", state_path, socket_path);

  daemon_ctx_t ctx;
  memset(&ctx, 0, sizeof(ctx));
  ctx.state_path = state_path;
  ctx.socket_path = socket_path;
  thermal_state_init(&ctx.thermal);
  pthread_mutex_init(&ctx.smc_lock, NULL);

  ctx.pm_svc = IOServiceGetMatchingService(0, IOServiceMatching("IOPMrootDomain"));
  if (!ctx.pm_svc) {
    fan_log("warning: IOPMrootDomain service not found; clamshell/DarkWake monitoring disabled");
  }
  ctx.dark_wake = is_initial_dark_wake(ctx.pm_svc);

  const char *init_reason = "active";
  bool init_suspended = should_suspend_fans(ctx.pm_svc, false, ctx.dark_wake, &init_reason);
  atomic_store(&ctx.suspended, init_suspended);
  if (init_suspended) {
    char tag[128];
    snprintf(tag, sizeof(tag), "boot-%s", init_reason);
    pthread_mutex_lock(&ctx.smc_lock);
    release_manual_fans_to_auto(tag);
    pthread_mutex_unlock(&ctx.smc_lock);
  } else {
    apply_saved_state(&ctx, "boot");
  }

  atomic_store(&g_shutdown_flag, false);
  atomic_store(&g_smc_interrupt_flag, false);
  atomic_store(&g_shutdown_sig, 0);
  smc_set_abort_flag(&g_smc_interrupt_flag);
  int pfd[2] = {-1, -1};
  if (pipe(pfd) == 0) {
    for (int i = 0; i < 2; i++) {
      (void)fcntl(pfd[i], F_SETFD, FD_CLOEXEC);
      int fl = fcntl(pfd[i], F_GETFL, 0);
      if (fl >= 0) (void)fcntl(pfd[i], F_SETFL, fl | O_NONBLOCK);
      atomic_store(&g_sig_pipe[i], pfd[i]);
    }
  } else {
    atomic_store(&g_sig_pipe[0], -1);
    atomic_store(&g_sig_pipe[1], -1);
  }
  struct sigaction sa;
  memset(&sa, 0, sizeof(sa));
  sa.sa_handler = on_shutdown_signal;
  sigaction(SIGTERM, &sa, NULL);
  sigaction(SIGINT, &sa, NULL);

  ipc_server_t ipc_srv;
  char ipc_err[256] = {0};
  bool ipc_was_started = ipc_server_start(&ipc_srv, socket_path, state_path, &ctx.thermal,
                                          &ctx.smc_lock, &g_shutdown_flag, &ctx.suspended,
                                          &ctx.system_sleeping, ipc_err, sizeof(ipc_err));
  if (ipc_was_started) {
    fan_log("ipc server listening on %s", socket_path);
  } else {
    fan_log("warning: failed to start IPC server on %s: %s", socket_path, ipc_err);
  }

  IONotificationPortRef notify_port = NULL;
  io_object_t power_notifier = 0;
  ctx.root_port = IORegisterForSystemPower(&ctx, &notify_port, on_power_cb, &power_notifier);
  if (!ctx.root_port || notify_port == NULL) {
    fan_log("IORegisterForSystemPower failed; exiting");
    signal(SIGTERM, SIG_IGN);
    signal(SIGINT, SIG_IGN);
    ipc_server_stop(&ipc_srv);
    pthread_mutex_lock(&ctx.smc_lock);
    release_manual_fans_to_auto("power-reg-failed");
    pthread_mutex_unlock(&ctx.smc_lock);
    smc_set_abort_flag(NULL);
    close_sig_pipe();
    if (ctx.pm_svc) IOObjectRelease(ctx.pm_svc);
    pthread_mutex_destroy(&ctx.smc_lock);
    return 1;
  }

  CFRunLoopRef run_loop = CFRunLoopGetCurrent();
  CFFileDescriptorRef sig_fd = NULL;
  CFRunLoopSourceRef sig_src = NULL;
  int sig_rfd = atomic_load(&g_sig_pipe[0]);
  if (sig_rfd >= 0) {
    CFFileDescriptorContext fd_ctx = {0, run_loop, NULL, NULL, NULL};
    sig_fd = CFFileDescriptorCreate(kCFAllocatorDefault, sig_rfd, false, on_sig_pipe_cb, &fd_ctx);
    if (sig_fd != NULL) {
      CFFileDescriptorEnableCallBacks(sig_fd, kCFFileDescriptorReadCallBack);
      sig_src = CFFileDescriptorCreateRunLoopSource(kCFAllocatorDefault, sig_fd, 0);
      if (sig_src != NULL) {
        CFRunLoopAddSource(run_loop, sig_src, kCFRunLoopDefaultMode);
      }
    }
  }
  CFRunLoopAddSource(run_loop, IONotificationPortGetRunLoopSource(notify_port),
                     kCFRunLoopDefaultMode);

  CFRunLoopTimerContext timer_ctx;
  memset(&timer_ctx, 0, sizeof(timer_ctx));
  timer_ctx.info = &ctx;
  CFRunLoopTimerRef timer =
      CFRunLoopTimerCreate(kCFAllocatorDefault, CFAbsoluteTimeGetCurrent() + THERMAL_POLL_SEC,
                           THERMAL_POLL_SEC, 0, 0, on_thermal_timer_cb, &timer_ctx);
  if (timer != NULL) {
    CFRunLoopAddTimer(run_loop, timer, kCFRunLoopDefaultMode);
  }

  IONotificationPortRef interest_port = NULL;
  io_object_t interest_notifier = 0;
  if (ctx.pm_svc) {
    interest_port = IONotificationPortCreate(0);
    if (interest_port != NULL) {
      kern_return_t kr = IOServiceAddInterestNotification(
          interest_port, ctx.pm_svc, kIOGeneralInterest, on_interest_cb, &ctx, &interest_notifier);
      if (kr == KERN_SUCCESS) {
        CFRunLoopAddSource(run_loop, IONotificationPortGetRunLoopSource(interest_port),
                           kCFRunLoopDefaultMode);
      } else {
        fan_log("IOServiceAddInterestNotification failed: 0x%x", (unsigned)kr);
      }
    }
  }

  while (!atomic_load(&g_shutdown_flag)) {
    CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.5, false);
  }

  if (sig_src != NULL) {
    CFRunLoopSourceInvalidate(sig_src);
    CFRelease(sig_src);
  }
  if (sig_fd != NULL) {
    CFFileDescriptorInvalidate(sig_fd);
    CFRelease(sig_fd);
  }
  signal(SIGTERM, SIG_IGN);
  signal(SIGINT, SIG_IGN);
  ipc_server_stop(&ipc_srv);
  close_sig_pipe();

  int sig = atomic_load(&g_shutdown_sig);
  char sreason[64];
  if (sig != 0)
    snprintf(sreason, sizeof(sreason), "signal-%d", sig);
  else
    snprintf(sreason, sizeof(sreason), "shutdown");
  atomic_store(&ctx.suspended, true);
  pthread_mutex_lock(&ctx.smc_lock);
  thermal_state_reset_runtime(&ctx.thermal);
  release_manual_fans_to_auto(sreason);
  pthread_mutex_unlock(&ctx.smc_lock);

  if (ipc_was_started) {
    struct stat sst;
    if (lstat(socket_path, &sst) == 0 && !S_ISLNK(sst.st_mode) && S_ISSOCK(sst.st_mode)) {
      (void)unlink(socket_path);
    }
  }
  smc_set_abort_flag(NULL);

  if (timer != NULL) {
    CFRunLoopTimerInvalidate(timer);
    CFRelease(timer);
  }
  if (interest_notifier) IOObjectRelease(interest_notifier);
  if (interest_port) IONotificationPortDestroy(interest_port);
  IODeregisterForSystemPower(&power_notifier);
  IOServiceClose(ctx.root_port);
  IONotificationPortDestroy(notify_port);
  if (ctx.pm_svc) IOObjectRelease(ctx.pm_svc);
  pthread_mutex_destroy(&ctx.smc_lock);

  fan_log("fan-daemon exited cleanly");
  return 0;
}

#ifdef FAN_TEST_BUILD
struct fan_test_daemon_handle {
  daemon_ctx_t ctx;
};

fan_test_daemon_handle_t *fan_test_daemon_create(const char *state_path, io_service_t pm_svc) {
  fan_test_daemon_handle_t *h = calloc(1, sizeof(*h));
  if (h == NULL) return NULL;
  h->ctx.state_path = state_path;
  h->ctx.socket_path = "";
  h->ctx.pm_svc = pm_svc;
  thermal_state_init(&h->ctx.thermal);
  pthread_mutex_init(&h->ctx.smc_lock, NULL);
  return h;
}

void fan_test_daemon_destroy(fan_test_daemon_handle_t *h) {
  if (h == NULL) return;
  pthread_mutex_destroy(&h->ctx.smc_lock);
  free(h);
}

void fan_test_daemon_boot(fan_test_daemon_handle_t *h) {
  h->ctx.dark_wake = is_initial_dark_wake(h->ctx.pm_svc);
  const char *reason = "active";
  bool susp = should_suspend_fans(h->ctx.pm_svc, false, h->ctx.dark_wake, &reason);
  atomic_store(&h->ctx.suspended, susp);
  if (susp) {
    char tag[128];
    snprintf(tag, sizeof(tag), "boot-%s", reason);
    release_manual_fans_to_auto(tag);
  } else {
    apply_saved_state(&h->ctx, "boot");
  }
}

void fan_test_daemon_interest(fan_test_daemon_handle_t *h) {
  if (!atomic_load(&h->ctx.system_sleeping)) daemon_reconcile(&h->ctx, "pm-state", false);
}

void fan_test_daemon_will_sleep(fan_test_daemon_handle_t *h) {
  atomic_store(&h->ctx.system_sleeping, true);
  h->ctx.dark_wake = false;
  daemon_reconcile(&h->ctx, "sleep", false);
}

void fan_test_daemon_powered_on(fan_test_daemon_handle_t *h) {
  atomic_store(&h->ctx.system_sleeping, false);
  h->ctx.dark_wake = is_initial_dark_wake(h->ctx.pm_svc);
  daemon_reconcile(&h->ctx, "wake", true);
}

void fan_test_daemon_thermal_tick(fan_test_daemon_handle_t *h) {
  if (atomic_load(&h->ctx.system_sleeping) || atomic_load(&h->ctx.suspended)) return;
  pthread_mutex_lock(&h->ctx.smc_lock);
  run_thermal_floor_tick(&h->ctx.thermal, h->ctx.state_path);
  pthread_mutex_unlock(&h->ctx.smc_lock);
}

void fan_test_daemon_shutdown(fan_test_daemon_handle_t *h, const char *reason) {
  atomic_store(&h->ctx.suspended, true);
  pthread_mutex_lock(&h->ctx.smc_lock);
  thermal_state_reset_runtime(&h->ctx.thermal);
  release_manual_fans_to_auto(reason);
  pthread_mutex_unlock(&h->ctx.smc_lock);
}

bool fan_test_daemon_is_dark_wake(const fan_test_daemon_handle_t *h) {
  return h->ctx.dark_wake;
}
bool fan_test_daemon_is_suspended(const fan_test_daemon_handle_t *h) {
  return atomic_load((atomic_bool *)&h->ctx.suspended);
}
const thermal_state_t *fan_test_daemon_thermal(const fan_test_daemon_handle_t *h) {
  return &h->ctx.thermal;
}
#endif
