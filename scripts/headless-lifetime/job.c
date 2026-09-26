#include "fixture.h"

static int install_term_ignore(void)
{
    struct sigaction action;
    memset(&action, 0, sizeof(action));
    action.sa_handler = SIG_IGN;
    if (sigemptyset(&action.sa_mask) != 0 || sigaction(SIGTERM, &action, NULL) != 0) {
        return -1;
    }
    return 0;
}

int job_child(const char *directory, const char *method, uint64_t deadline_ns)
{
    alarm(FIXTURE_BACKSTOP_SECONDS);
    if (install_term_ignore() != 0) {
        return fail("ignore SIGTERM", errno);
    }
    if (strcmp(method, "fork-same") != 0 && strcmp(method, "fork-detached") != 0 &&
        strcmp(method, "spawn-session") != 0 && strcmp(method, "spawn-group") != 0) {
        fprintf(stderr, "fixture: invalid internal job method\n");
        return 2;
    }
    int operation_result = 0;
    int operation_error = 0;
    if (strcmp(method, "fork-detached") == 0) {
        operation_result = setsid() < 0 ? -1 : 0;
        operation_error = operation_result < 0 ? errno : 0;
    }

    int directory_fd = open_fixture_directory(directory);
    if (directory_fd < 0) {
        return fail("open fixture directory", errno);
    }
    int marker_fd = openat(directory_fd, "marker",
                           O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC | O_NOFOLLOW, 0600);
    if (marker_fd < 0) {
        int error = errno;
        close(directory_fd);
        return fail("open marker", error);
    }
    audit_token_t token;
    if (fetch_audit_token(&token) != 0) {
        close(marker_fd);
        close(directory_fd);
        return 1;
    }
    pid_t sid = getsid(0);
    if (sid < 0) {
        int error = errno;
        close(marker_fd);
        close(directory_fd);
        return fail("getsid", error);
    }
    char token_json[128];
    if (format_token(&token, token_json, sizeof(token_json)) < 0) {
        close(marker_fd);
        close(directory_fd);
        fprintf(stderr, "fixture: format audit token failed\n");
        return 1;
    }
    char json[512];
    int json_length = snprintf(json, sizeof(json),
                               "{\"pid\":%ld,\"ppid\":%ld,\"pgid\":%ld,"
                               "\"sid\":%ld,\"method\":\"%s\","
                               "\"token\":%s,\"operation_rc\":%d,"
                               "\"operation_errno\":%d,\"deadline_ns\":%" PRIu64 "}\n",
                               (long)getpid(), (long)getppid(), (long)getpgrp(),
                               (long)sid, method, token_json, operation_result,
                               operation_error, deadline_ns);
    if (json_length < 0 || (size_t)json_length >= sizeof(json) ||
        write_json_file(directory_fd, "child.json", json) != 0) {
        int error = errno == 0 ? EIO : errno;
        close(marker_fd);
        close(directory_fd);
        return fail("write child.json", error);
    }
    if (close_inherited_stdio() != 0) {
        close(marker_fd);
        close(directory_fd);
        return 1;
    }

    uint64_t now = monotonic_ns();
    uint64_t local_deadline = now + (uint64_t)JOB_LIMIT_SECONDS * NANOSECONDS_PER_SECOND;
    if (deadline_ns < local_deadline) {
        local_deadline = deadline_ns;
    }
    uint64_t next_write = now;
    int failed = 0;
    while (now != 0 && now < local_deadline) {
        if (write_all(marker_fd, "x", 1) != 0) {
            failed = 1;
            break;
        }
        next_write += MARKER_INTERVAL_NS;
        if (next_write > local_deadline) {
            next_write = local_deadline;
        }
        if (sleep_until(next_write) != 0) {
            failed = 1;
            break;
        }
        now = monotonic_ns();
    }
    if (now == 0) {
        failed = 1;
    }
    if (close(marker_fd) != 0) {
        failed = 1;
    }
    if (close(directory_fd) != 0) {
        failed = 1;
    }
    return failed;
}

static int spawn_job_child(const char *path, const char *directory, const char *method,
                           uint64_t deadline_ns, pid_t *child)
{
    posix_spawnattr_t attributes;
    int error = posix_spawnattr_init(&attributes);
    if (error != 0) {
        return error;
    }
    short flags = strcmp(method, "spawn-session") == 0
                      ? POSIX_SPAWN_SETSID
                      : POSIX_SPAWN_SETPGROUP;
    error = posix_spawnattr_setflags(&attributes, flags);
    if (error == 0 && strcmp(method, "spawn-group") == 0) {
        error = posix_spawnattr_setpgroup(&attributes, 0);
    }
    char deadline_text[32];
    int length = snprintf(deadline_text, sizeof(deadline_text), "%" PRIu64, deadline_ns);
    if (length < 0 || (size_t)length >= sizeof(deadline_text)) {
        error = EOVERFLOW;
    }
    if (error == 0) {
        char *const arguments[] = {(char *)path, "--job-child", (char *)directory,
                                   (char *)method, deadline_text, NULL};
        error = posix_spawn(child, path, NULL, &attributes, arguments, environ);
    }
    int destroy_error = posix_spawnattr_destroy(&attributes);
    return error == 0 ? destroy_error : error;
}

static int stop_and_reap(pid_t child)
{
    if (kill(child, SIGKILL) != 0 && errno != ESRCH) {
        int error = errno;
        (void)wait_for_child(child, &(int){0});
        return error;
    }
    int status;
    return wait_for_child(child, &status);
}

static int wait_job_child(pid_t child, uint64_t deadline_ns)
{
    for (;;) {
        int status;
        pid_t result = waitpid(child, &status, WNOHANG);
        if (result == child) {
            if (WIFEXITED(status) && WEXITSTATUS(status) == 0) {
                return 0;
            }
            fprintf(stderr, "fixture: mutator child failed (status 0x%x)\n", status);
            return -1;
        }
        if (result < 0 && errno != EINTR) {
            int error = errno;
            (void)stop_and_reap(child);
            fprintf(stderr, "fixture: waitpid mutator: %s (%d)\n", strerror(error), error);
            return -1;
        }
        uint64_t now = monotonic_ns();
        if (now == 0 || now >= deadline_ns) {
            (void)stop_and_reap(child);
            fprintf(stderr, "fixture: mutator exceeded its deadline\n");
            return -1;
        }
        uint64_t wake = now + MARKER_INTERVAL_NS;
        if (wake > deadline_ns) {
            wake = deadline_ns;
        }
        if (sleep_until(wake) != 0) {
            int error = errno;
            (void)stop_and_reap(child);
            return fail("sleep while waiting for mutator", error);
        }
    }
}

int job_mode(const char *directory, const char *mode)
{
    if (strcmp(mode, "detached") != 0 && strcmp(mode, "same") != 0 &&
        strcmp(mode, "spawn-session") != 0 && strcmp(mode, "spawn-group") != 0) {
        fprintf(stderr, "fixture: job mode must be detached, same, spawn-session, or spawn-group\n");
        return 2;
    }

    alarm(FIXTURE_BACKSTOP_SECONDS);
    uint64_t started_ns = monotonic_ns();
    if (started_ns == 0 || started_ns > UINT64_MAX -
                                           (uint64_t)JOB_LIMIT_SECONDS * NANOSECONDS_PER_SECOND) {
        return fail("read monotonic clock", errno == 0 ? EOVERFLOW : errno);
    }
    uint64_t root_deadline = started_ns + (uint64_t)JOB_LIMIT_SECONDS * NANOSECONDS_PER_SECOND;
    uint64_t child_deadline = started_ns + (uint64_t)CHILD_RUN_SECONDS * NANOSECONDS_PER_SECOND;
    int directory_fd = open_fixture_directory(directory);
    if (directory_fd < 0) {
        return fail("open fixture directory", errno);
    }
    audit_token_t token;
    if (fetch_audit_token(&token) != 0) {
        close(directory_fd);
        return 1;
    }
    char path[PATH_MAX];
    if ((strcmp(mode, "spawn-session") == 0 || strcmp(mode, "spawn-group") == 0) &&
        executable_path(path) != 0) {
        int error = errno;
        close(directory_fd);
        return fail("resolve executable path", error);
    }

    pid_t child = -1;
    char child_method[24];
    int error = 0;
    if (strcmp(mode, "detached") == 0 || strcmp(mode, "same") == 0) {
        snprintf(child_method, sizeof(child_method), "%s", strcmp(mode, "detached") == 0
                                                               ? "fork-detached"
                                                               : "fork-same");
        child = fork();
        if (child == 0) {
            close(directory_fd);
            _exit(job_child(directory, child_method, child_deadline));
        }
        if (child < 0) {
            error = errno;
        }
    } else {
        snprintf(child_method, sizeof(child_method), "%s", mode);
        error = spawn_job_child(path, directory, child_method, child_deadline, &child);
    }
    if (error != 0) {
        close(directory_fd);
        return fail("create mutator child", error);
    }

    char token_json[128];
    if (format_token(&token, token_json, sizeof(token_json)) < 0) {
        error = EIO;
    }
    char json[512];
    int json_length = error == 0
                          ? snprintf(json, sizeof(json),
                                     "{\"pid\":%ld,\"ppid\":%ld,\"pgid\":%ld,"
                                     "\"method\":\"%s\",\"child_pid\":%ld,"
                                     "\"token\":%s,\"spawn_rc\":0,\"spawn_errno\":0}\n",
                                     (long)getpid(), (long)getppid(), (long)getpgrp(), mode,
                                     (long)child, token_json)
                          : -1;
    if (error == 0 && (json_length < 0 || (size_t)json_length >= sizeof(json))) {
        error = EOVERFLOW;
    }
    if (error == 0 && write_json_file(directory_fd, "root.json", json) != 0) {
        error = errno;
    }
    if (close(directory_fd) != 0 && error == 0) {
        error = errno;
    }
    if (error != 0) {
        (void)stop_and_reap(child);
        return fail("write root identity", error);
    }
    if (close_inherited_stdio() != 0) {
        (void)stop_and_reap(child);
        return 1;
    }
    return wait_job_child(child, root_deadline) == 0 ? 0 : 1;
}

