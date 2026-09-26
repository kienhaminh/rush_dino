#include "fixture.h"

static int identity_line(const char *method, int operation_result, int operation_error)
{
    audit_token_t token;
    if (fetch_audit_token(&token) != 0) {
        return -1;
    }
    char token_json[128];
    if (format_token(&token, token_json, sizeof(token_json)) < 0) {
        return -1;
    }
    pid_t pid = getpid();
    pid_t ppid = getppid();
    pid_t pgid = getpgrp();
    pid_t sid = getsid(0);
    int identity_error = sid < 0 ? errno : 0;
    int written = dprintf(STDOUT_FILENO,
                          "{\"kind\":\"identity\",\"method\":\"%s\","
                          "\"pid\":%ld,\"ppid\":%ld,\"pgid\":%ld,\"sid\":%ld,"
                          "\"token\":%s,"
                          "\"operation_rc\":%d,\"operation_errno\":%d,"
                          "\"identity_errno\":%d}\n",
                          method, (long)pid, (long)ppid, (long)pgid, (long)sid,
                          token_json, operation_result, operation_error, identity_error);
    return written < 0 || sid < 0 ? -1 : 0;
}

static int child_succeeded(pid_t child, const char *method)
{
    int status;
    int error = wait_for_child(child, &status);
    if (error != 0) {
        fprintf(stderr, "fixture: waitpid(%s): %s (%d)\n", method, strerror(error), error);
        return -1;
    }
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        fprintf(stderr, "fixture: child %s failed (status 0x%x)\n", method, status);
        return -1;
    }
    return 0;
}

static int fork_group_probe(const char *method)
{
    pid_t child = fork();
    if (child < 0) {
        int error = errno;
        dprintf(STDOUT_FILENO,
                "{\"kind\":\"fork_error\",\"method\":\"%s\",\"errno\":%d}\n",
                method, error);
        return fail("fork", error);
    }
    if (child == 0) {
        int result;
        if (strcmp(method, "fork-setsid") == 0) {
            result = setsid() < 0 ? -1 : 0;
        } else {
            result = setpgid(0, 0);
        }
        int operation_error = result < 0 ? errno : 0;
        int line_result = identity_line(method, result, operation_error);
        _exit(line_result != 0 ? 1 : 0);
    }
    return child_succeeded(child, method);
}

static int spawn_probe(const char *method, const char *path)
{
    posix_spawnattr_t attributes;
    int error = posix_spawnattr_init(&attributes);
    if (error != 0) {
        dprintf(STDOUT_FILENO,
                "{\"kind\":\"spawn_error\",\"method\":\"%s\",\"errno\":%d}\n",
                method, error);
        return fail("posix_spawnattr_init", error);
    }
    short flags = strcmp(method, "spawn-session") == 0
                      ? POSIX_SPAWN_SETSID
                      : POSIX_SPAWN_SETPGROUP;
    error = posix_spawnattr_setflags(&attributes, flags);
    if (error == 0 && strcmp(method, "spawn-group") == 0) {
        error = posix_spawnattr_setpgroup(&attributes, 0);
    }
    if (error != 0) {
        (void)posix_spawnattr_destroy(&attributes);
        dprintf(STDOUT_FILENO,
                "{\"kind\":\"spawn_error\",\"method\":\"%s\",\"errno\":%d}\n",
                method, error);
        return fail("posix_spawn attributes", error);
    }
    char *const arguments[] = {(char *)path, "identity", (char *)method, NULL};
    pid_t child = -1;
    error = posix_spawn(&child, path, NULL, &attributes, arguments, environ);
    int destroy_error = posix_spawnattr_destroy(&attributes);
    int reported = dprintf(STDOUT_FILENO,
                           "{\"kind\":\"spawn_result\",\"method\":\"%s\","
                           "\"rc\":%d,\"errno\":%d}\n",
                           method, error == 0 ? 0 : -1, error);
    if (error != 0) {
        return fail("posix_spawn", error);
    }
    int child_result = child_succeeded(child, method);
    if (reported < 0) {
        child_result = -1;
    }
    if (destroy_error != 0) {
        return fail("posix_spawnattr_destroy", destroy_error);
    }
    return child_result;
}

int groups_mode(void)
{
    char path[PATH_MAX];
    if (executable_path(path) != 0) {
        return fail("resolve executable path", errno);
    }
    int failed = 0;
    if (fork_group_probe("fork-setsid") != 0) {
        failed = 1;
    }
    if (fork_group_probe("fork-setpgid") != 0) {
        failed = 1;
    }
    if (spawn_probe("spawn-session", path) != 0) {
        failed = 1;
    }
    if (spawn_probe("spawn-group", path) != 0) {
        failed = 1;
    }
    return failed;
}

int identity_mode(const char *method)
{
    if (strcmp(method, "spawn-session") != 0 && strcmp(method, "spawn-group") != 0) {
        fprintf(stderr, "fixture: identity method must be spawn-session or spawn-group\n");
        return 2;
    }
    return identity_line(method, 0, 0) == 0 ? 0 : 1;
}

