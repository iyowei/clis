/*
 * macOS LaunchDaemon power state machine (clamshell / sleep / DarkWake / FullWake)
 * & CFRunLoop main loop with SIGTERM/SIGINT graceful release to auto.
 */
#ifndef FAN_DAEMON_H
#define FAN_DAEMON_H

int cmd_daemon(const char *state_path, const char *socket_path);

#ifdef FAN_TEST_BUILD
#include "thermal.h"
#include <IOKit/IOKitLib.h>
#include <stdbool.h>

extern int (*g_test_read_pm_bool)(io_service_t pm_svc, const char *key_cstr);

typedef struct fan_test_daemon_handle fan_test_daemon_handle_t;
fan_test_daemon_handle_t *fan_test_daemon_create(const char *state_path, io_service_t pm_svc);
void fan_test_daemon_destroy(fan_test_daemon_handle_t *h);
void fan_test_daemon_boot(fan_test_daemon_handle_t *h);
void fan_test_daemon_interest(fan_test_daemon_handle_t *h);
void fan_test_daemon_will_sleep(fan_test_daemon_handle_t *h);
void fan_test_daemon_powered_on(fan_test_daemon_handle_t *h);
void fan_test_daemon_thermal_tick(fan_test_daemon_handle_t *h);
void fan_test_daemon_shutdown(fan_test_daemon_handle_t *h, const char *reason);
bool fan_test_daemon_is_dark_wake(const fan_test_daemon_handle_t *h);
bool fan_test_daemon_is_suspended(const fan_test_daemon_handle_t *h);
const thermal_state_t *fan_test_daemon_thermal(const fan_test_daemon_handle_t *h);
#endif

#endif
