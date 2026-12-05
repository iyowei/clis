/*
 * Mutual-auth local Unix Domain Socket IPC server & client (protocol v=1).
 * Enforces getpeereid() peer verification, strict allowlist validation,
 * 16 KiB max payload, and 2.0s read/response I/O deadlines (anti-Slowloris;
 * SMC dispatch runs outside the read deadline).
 */
#ifndef FAN_IPC_H
#define FAN_IPC_H

#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>

#include "thermal.h"

#define IPC_PROTOCOL_VERSION 1
#define MAX_IPC_REQUEST_BYTES 16384u
#define IPC_CONN_TIMEOUT_SEC 2.0

typedef struct {
  char socket_path[4096];
  char state_path[4096];
  thermal_state_t *thermal;
  pthread_mutex_t *smc_lock;
  atomic_bool *stop_flag;
  atomic_bool *suspended_flag;
  atomic_bool *sleeping_flag;
  int listen_fd;
  pthread_t thread;
  bool started;
  /* Optional mock mode for self-test without touching AppleSMC */
  bool mock_smc;
} ipc_server_t;

#ifdef FAN_TEST_BUILD
extern bool g_test_ipc_reject_peer;
extern void (*g_test_ipc_on_dispatch)(void *ud);
extern void *g_test_ipc_on_dispatch_ud;
#endif

bool ipc_server_start(ipc_server_t *srv, const char *socket_path, const char *state_path,
                      thermal_state_t *thermal, pthread_mutex_t *smc_lock, atomic_bool *stop_flag,
                      atomic_bool *suspended_flag, atomic_bool *sleeping_flag, char *err_buf,
                      size_t err_cap);
void ipc_server_stop(ipc_server_t *srv);

/* CLI subcommand: `fan-helper ipc-client <socket-path> <json-payload> <timeout-ms>
 * <require-root:0|1>` */
int cmd_ipc_client(const char *socket_path, const char *payload_text, double timeout_ms,
                   bool require_root);

#endif
