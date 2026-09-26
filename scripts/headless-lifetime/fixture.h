#pragma once

#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <mach/mach.h>
#include <mach/task_info.h>
#include <libproc.h>
#include <signal.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

#define JOB_LIMIT_SECONDS 30
#define FIXTURE_BACKSTOP_SECONDS 30
#define CHILD_RUN_SECONDS 29
#define MARKER_INTERVAL_NS UINT64_C(20000000)
#define NANOSECONDS_PER_SECOND UINT64_C(1000000000)

int close_inherited_stdio(void);
int executable_path(char path[PATH_MAX]);
int fail(const char *what, int error);
int fetch_audit_token(audit_token_t *token);
int format_token(const audit_token_t *token, char *buffer, size_t capacity);
int groups_mode(void);
int identity_mode(const char *method);
int job_child(const char *directory, const char *method, uint64_t deadline_ns);
int job_mode(const char *directory, const char *mode);
uint64_t monotonic_ns(void);
int open_fixture_directory(const char *path);
int parse_decimal(const char *text, size_t length, uint64_t maximum, uint64_t *value);
int parse_token(const char *csv, audit_token_t *token);
int sleep_until(uint64_t target_ns);
int wait_for_child(pid_t child, int *status);
int write_all(int fd, const char *bytes, size_t length);
int write_json_file(int directory_fd, const char *name, const char *json);
