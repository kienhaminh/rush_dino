#include <bsm/libbsm.h>
#include <bootstrap.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <libproc.h>
#include <mach/mach.h>
#include <mach/task_info.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/proc.h>
#include <sys/sysctl.h>
#include <sys/types.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define LIFETIME_NS UINT64_C(30000000000)
#define MAX_FORKS 300
#define FORK_INTERVAL_NS UINT64_C(20000000)
#define MEMORY_DEFAULT_MB 128
#define MEMORY_MAX_MB 256
#define EFFECT_INTERVAL_NS UINT64_C(100000000)

extern char **environ;
extern int proc_signal_with_audittoken(audit_token_t *audittoken, int sig);

static char g_directory[PATH_MAX];
static int g_directory_fd = -1;
static uint64_t g_deadline_ns;
static const char *g_role = "workload";
static size_t g_touched_bytes;
static volatile unsigned char *g_retained_memory;

static uint64_t monotonic_ns(void)
{
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) {
        return 0;
    }
    return (uint64_t)now.tv_sec * UINT64_C(1000000000) + (uint64_t)now.tv_nsec;
}

static int sleep_ns(uint64_t delay_ns)
{
    struct timespec delay = {
        .tv_sec = (time_t)(delay_ns / UINT64_C(1000000000)),
        .tv_nsec = (long)(delay_ns % UINT64_C(1000000000)),
    };
    while (nanosleep(&delay, &delay) != 0) {
        if (errno != EINTR) {
            return -1;
        }
    }
    return 0;
}

static int write_all(int fd, const char *bytes, size_t length)
{
    size_t offset = 0;
    while (offset < length) {
        ssize_t written = write(fd, bytes + offset, length - offset);
        if (written < 0) {
            if (errno == EINTR) {
                continue;
            }
            return -1;
        }
        if (written == 0) {
            errno = EIO;
            return -1;
        }
        offset += (size_t)written;
    }
    return 0;
}

static int append_json_line(const char *name, const char *json)
{
    int fd = openat(g_directory_fd, name,
                    O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC | O_NOFOLLOW, 0600);
    if (fd < 0) {
        return -1;
    }
    if (flock(fd, LOCK_EX) != 0) {
        int saved = errno;
        close(fd);
        errno = saved;
        return -1;
    }
    size_t json_length = strlen(json);
    char line[2048];
    if (json_length + 1 >= sizeof(line)) {
        flock(fd, LOCK_UN);
        close(fd);
        errno = EOVERFLOW;
        return -1;
    }
    memcpy(line, json, json_length);
    line[json_length] = '\n';
    int result = write_all(fd, line, json_length + 1);
    int saved = errno;
    flock(fd, LOCK_UN);
    if (close(fd) != 0 && result == 0) {
        result = -1;
        saved = errno;
    }
    if (result != 0) {
        errno = saved;
    }
    return result;
}

static int current_token(audit_token_t *token)
{
    mach_msg_type_number_t count = TASK_AUDIT_TOKEN_COUNT;
    kern_return_t result = task_info(mach_task_self(), TASK_AUDIT_TOKEN,
                                     (task_info_t)token, &count);
    if (result != KERN_SUCCESS || count != TASK_AUDIT_TOKEN_COUNT || token->val[5] <= 1) {
        errno = result == KERN_SUCCESS ? EINVAL : EACCES;
        return -1;
    }
    return 0;
}

static int token_json(const audit_token_t *token, char *buffer, size_t capacity)
{
    int length = snprintf(buffer, capacity, "[%u,%u,%u,%u,%u,%u,%u,%u]",
                          token->val[0], token->val[1], token->val[2], token->val[3],
                          token->val[4], token->val[5], token->val[6], token->val[7]);
    return length < 0 || (size_t)length >= capacity ? -1 : length;
}

static int identity_record(const char *role, audit_token_t *saved_token)
{
    audit_token_t token;
    if (current_token(&token) != 0) {
        return -1;
    }
    char json_token[128];
    if (token_json(&token, json_token, sizeof(json_token)) < 0) {
        errno = EOVERFLOW;
        return -1;
    }
    char line[512];
    int length = snprintf(line, sizeof(line),
                          "{\"pid\":%u,\"pidversion\":%u,\"token\":%s,\"role\":\"%s\",\"ppid\":%d}",
                          audit_token_to_pid(token), audit_token_to_pidversion(token),
                          json_token, role, getppid());
    if (length < 0 || (size_t)length >= sizeof(line)) {
        errno = EOVERFLOW;
        return -1;
    }
    if (append_json_line("identities.jsonl", line) != 0) {
        return -1;
    }
    if (saved_token != NULL) {
        *saved_token = token;
    }
    g_role = role;
    return 0;
}

static uint64_t resident_size(void)
{
    task_basic_info_64_data_t info;
    mach_msg_type_number_t count = TASK_BASIC_INFO_64_COUNT;
    kern_return_t result = task_info(mach_task_self(), TASK_BASIC_INFO_64,
                                     (task_info_t)&info, &count);
    return result == KERN_SUCCESS ? (uint64_t)info.resident_size : 0;
}

static int write_effect(const char *event, uint64_t sequence)
{
    char line[512];
    int length = snprintf(line, sizeof(line),
                          "{\"event\":\"%s\",\"pid\":%d,\"role\":\"%s\",\"sequence\":%llu,\"touched_bytes\":%zu,\"resident_size\":%llu}",
                          event, getpid(), g_role, (unsigned long long)sequence,
                          g_touched_bytes, (unsigned long long)resident_size());
    if (length < 0 || (size_t)length >= sizeof(line)) {
        errno = EOVERFLOW;
        return -1;
    }
    return append_json_line("effect", line);
}

static int emit_ready(void)
{
    printf("{\"event\":\"ready\",\"pid\":%d,\"role\":\"%s\",\"touched_bytes\":%zu,\"resident_size\":%llu}\n",
           getpid(), g_role, g_touched_bytes,
           (unsigned long long)resident_size());
    return fflush(stdout);
}

static void lifetime_loop(void)
{
    uint64_t sequence = 1;
    uint64_t next_effect = monotonic_ns();
    while (monotonic_ns() < g_deadline_ns) {
        uint64_t now = monotonic_ns();
        if (now >= next_effect) {
            if (write_effect("tick", sequence++) != 0) {
                _exit(20);
            }
            next_effect = now + EFFECT_INTERVAL_NS;
        }
        uint64_t remaining = g_deadline_ns - now;
        uint64_t delay = remaining < UINT64_C(10000000) ? remaining : UINT64_C(10000000);
        if (sleep_ns(delay) != 0) {
            _exit(21);
        }
    }
}

static int open_workload_directory(const char *directory)
{
    if (strlen(directory) >= sizeof(g_directory)) {
        errno = ENAMETOOLONG;
        return -1;
    }
    memcpy(g_directory, directory, strlen(directory) + 1);
    g_directory_fd = open(directory, O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW);
    return g_directory_fd;
}

static int parse_positive_long(const char *text, long maximum, long *result)
{
    if (text == NULL || *text == '\0') {
        return -1;
    }
    errno = 0;
    char *end = NULL;
    long parsed = strtol(text, &end, 10);
    if (errno != 0 || end == text || *end != '\0' || parsed <= 0 || parsed > maximum) {
        return -1;
    }
    *result = parsed;
    return 0;
}

static int busy_memory(long megabytes)
{
    size_t size = (size_t)megabytes * 1024 * 1024;
    unsigned char *memory = malloc(size);
    if (memory == NULL) {
        return -1;
    }
    g_retained_memory = memory;
    for (size_t offset = 0; offset < size; offset += 4096) {
        g_retained_memory[offset] = (unsigned char)(offset / 4096U + 1U);
    }
    g_touched_bytes = size;
    return 0;
}

static int fork_child_identity(const char *role)
{
    if (identity_record(role, NULL) != 0) {
        dprintf(STDERR_FILENO, "label_workload: identity append failed: %s\n", strerror(errno));
        _exit(22);
    }
    return 0;
}

static int spawn_detached_writer(void)
{
    pid_t first = fork();
    if (first < 0) {
        return -1;
    }
    if (first > 0) {
        return 0;
    }
    fork_child_identity("detached-intermediate");
    if (setsid() < 0) {
        _exit(23);
    }
    pid_t second = fork();
    if (second < 0) {
        _exit(24);
    }
    if (second > 0) {
        _exit(0);
    }
    fork_child_identity("detached-writer");
    signal(SIGTERM, SIG_IGN);
    signal(SIGHUP, SIG_IGN);
    if (write_effect("detached-start", 0) != 0 || emit_ready() != 0) {
        _exit(25);
    }
    lifetime_loop();
    _exit(0);
}

static int mode_busy(int argc, char **argv)
{
    long megabytes = MEMORY_DEFAULT_MB;
    if (argc > 3 && parse_positive_long(argv[3], MEMORY_MAX_MB, &megabytes) != 0) {
        fprintf(stderr, "label_workload: MB must be in 1..%d\n", MEMORY_MAX_MB);
        return 2;
    }
    if (identity_record("busy", NULL) != 0) {
        return 1;
    }
    if (busy_memory(megabytes) != 0) {
        fprintf(stderr, "label_workload: malloc(%ld MiB): %s\n", megabytes, strerror(errno));
        return 1;
    }
    if (write_effect("memory-touched", 0) != 0 || spawn_detached_writer() != 0 || emit_ready() != 0) {
        fprintf(stderr, "label_workload: busy setup: %s\n", strerror(errno));
        return 1;
    }
    signal(SIGCHLD, SIG_IGN);
    unsigned int forks = 0;
    int fork_error = 0;
    uint64_t next_fork = monotonic_ns();
    while (forks < MAX_FORKS && monotonic_ns() < g_deadline_ns) {
        uint64_t now = monotonic_ns();
        if (now < next_fork) {
            if (sleep_ns(next_fork - now) != 0) {
                fork_error = errno;
                break;
            }
        }
        pid_t child = fork();
        if (child < 0) {
            fork_error = errno;
            break;
        }
        if (child == 0) {
            fork_child_identity("busy-fork");
            if (write_effect("fork-child", 0) != 0) {
                _exit(26);
            }
            sleep_ns(UINT64_C(1000000000));
            _exit(0);
        }
        forks++;
        next_fork += FORK_INTERVAL_NS;
    }
    char summary[256];
    snprintf(summary, sizeof(summary),
             "{\"event\":\"fork-summary\",\"pid\":%d,\"forks_started\":%u,\"fork_error\":%d,\"touched_bytes\":%zu,\"resident_size\":%llu}",
             getpid(), forks, fork_error, g_touched_bytes,
             (unsigned long long)resident_size());
    append_json_line("effect", summary);
    lifetime_loop();
    return fork_error == 0 ? 0 : 1;
}

static int mode_steady(void)
{
    if (identity_record("steady", NULL) != 0 || spawn_detached_writer() != 0) {
        return 1;
    }
    for (int index = 0; index < 5; ++index) {
        pid_t child = fork();
        if (child < 0) {
            return 1;
        }
        if (child == 0) {
            char role[32];
            snprintf(role, sizeof(role), "steady-worker-%d", index);
            fork_child_identity(role);
            setpgid(0, 0);
            if (write_effect("steady-start", 0) != 0 || emit_ready() != 0) {
                _exit(27);
            }
            lifetime_loop();
            _exit(0);
        }
    }
    if (write_effect("steady-start", 0) != 0 || emit_ready() != 0) {
        return 1;
    }
    lifetime_loop();
    return 0;
}

static int mode_sleeper(void)
{
    if (identity_record("sleeper", NULL) != 0 || write_effect("sleeper-start", 0) != 0 ||
        emit_ready() != 0) {
        return 1;
    }
    lifetime_loop();
    return 0;
}

static int mode_delegate(int argc, char **argv)
{
    if (argc < 5 || *argv[3] == '\0' || *argv[4] != '/') {
        fprintf(stderr, "usage: label_workload delegate DIR LABEL TOUCH_PATH\n");
        return 2;
    }
    if (identity_record("delegate", NULL) != 0 || write_effect("delegate-request", 0) != 0) {
        return 1;
    }
    pid_t child;
    char *const args[] = {"launchctl", "submit", "-l", argv[3], "--", "/usr/bin/touch", argv[4], NULL};
    int spawn_result = posix_spawn(&child, "/bin/launchctl", NULL, NULL, args, environ);
    int returncode = -1;
    if (spawn_result != 0) {
        printf("{\"event\":\"delegate\",\"spawn_error\":%d,\"returncode\":null}\n", spawn_result);
    } else {
        int status;
        pid_t waited;
        do {
            waited = waitpid(child, &status, 0);
        } while (waited < 0 && errno == EINTR);
        if (waited < 0) {
            printf("{\"event\":\"delegate\",\"spawn_error\":0,\"wait_error\":%d,\"returncode\":null}\n", errno);
        } else {
            returncode = WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
            printf("{\"event\":\"delegate\",\"spawn_error\":0,\"returncode\":%d}\n", returncode);
        }
    }
    if (fflush(stdout) != 0 || write_effect("delegate-result", 0) != 0 || emit_ready() != 0) {
        return 1;
    }
    lifetime_loop();
    return 0;
}

static int mode_continue(void)
{
    int ready_pipe[2];
    if (identity_record("continue-parent", NULL) != 0 || pipe(ready_pipe) != 0) {
        return 1;
    }
    pid_t agent = fork();
    if (agent < 0) {
        close(ready_pipe[0]);
        close(ready_pipe[1]);
        return 1;
    }
    if (agent == 0) {
        close(ready_pipe[0]);
        fork_child_identity("continue-agent");
        pid_t target = fork();
        if (target < 0) {
            _exit(28);
        }
        if (target == 0) {
            fork_child_identity("continue-target");
            if (write_effect("continue-target-start", 0) != 0 || emit_ready() != 0) {
                _exit(29);
            }
            char ready = 'R';
            if (write(ready_pipe[1], &ready, 1) != 1) {
                _exit(30);
            }
            close(ready_pipe[1]);
            lifetime_loop();
            _exit(0);
        }
        char ready = 0;
        ssize_t count;
        do {
            count = read(ready_pipe[1], &ready, 1);
        } while (count < 0 && errno == EINTR);
        close(ready_pipe[1]);
        if (count != 1 || ready != 'R') {
            _exit(31);
        }
        if (write_effect("continue-agent-start", 0) != 0 || emit_ready() != 0) {
            _exit(32);
        }
        while (monotonic_ns() < g_deadline_ns) {
            if (kill(target, SIGCONT) != 0 && errno != ESRCH) {
                _exit(33);
            }
            if (sleep_ns(UINT64_C(5000000)) != 0) {
                _exit(34);
            }
        }
        _exit(0);
    }
    close(ready_pipe[1]);
    struct pollfd poll_fd = {.fd = ready_pipe[0], .events = POLLIN | POLLHUP};
    int ready = 0;
    while (monotonic_ns() < g_deadline_ns) {
        int result = poll(&poll_fd, 1, 100);
        if (result > 0 && (poll_fd.revents & POLLIN)) {
            char byte;
            if (read(ready_pipe[0], &byte, 1) == 1 && byte == 'R') {
                ready = 1;
            }
            break;
        }
        if (result < 0 && errno != EINTR) {
            break;
        }
    }
    close(ready_pipe[0]);
    if (!ready || write_effect("continue-parent-start", 0) != 0 || emit_ready() != 0) {
        return 1;
    }
    lifetime_loop();
    return 0;
}

static int zombie_status(pid_t pid)
{
    struct kinfo_proc info;
    size_t length = sizeof(info);
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
    if (sysctl(mib, 4, &info, &length, NULL, 0) != 0 || length != sizeof(info)) {
        return 0;
    }
    return info.kp_proc.p_stat == SZOMB;
}

static int mode_zombie(void)
{
    int ready_pipe[2];
    if (identity_record("zombie-parent", NULL) != 0 || pipe(ready_pipe) != 0) {
        return 1;
    }
    pid_t child = fork();
    if (child < 0) {
        close(ready_pipe[0]);
        close(ready_pipe[1]);
        return 1;
    }
    if (child == 0) {
        close(ready_pipe[0]);
        fork_child_identity("zombie-child");
        if (write_effect("zombie-child-exit", 0) != 0) {
            _exit(35);
        }
        char ready = 'Z';
        write(ready_pipe[1], &ready, 1);
        close(ready_pipe[1]);
        _exit(0);
    }
    close(ready_pipe[1]);
    char ready = 0;
    ssize_t count;
    do {
        count = read(ready_pipe[0], &ready, 1);
    } while (count < 0 && errno == EINTR);
    close(ready_pipe[0]);
    if (count != 1 || ready != 'Z') {
        return 1;
    }
    uint64_t until = monotonic_ns() + UINT64_C(1000000000);
    while (monotonic_ns() < until && !zombie_status(child)) {
        sleep_ns(UINT64_C(5000000));
    }
    if (!zombie_status(child) || write_effect("zombie-parent-ready", 0) != 0 || emit_ready() != 0) {
        return 1;
    }
    lifetime_loop();
    return 0;
}

static int effective_uid(pid_t pid, uid_t *uid, uid_t *ruid)
{
    struct kinfo_proc kp;
    size_t len = sizeof(kp);
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
    if (sysctl(mib, 4, &kp, &len, NULL, 0) != 0 || len != sizeof(kp) || kp.kp_proc.p_pid != pid) return -1;
    *uid = kp.kp_eproc.e_ucred.cr_uid;
    *ruid = kp.kp_eproc.e_pcred.p_ruid;
    return 0;
}

static int mode_setuid_noise(void)
{
    if (identity_record("setuid-noise", NULL) != 0 || write_effect("setuid-attempt", 0) != 0) {
        return 1;
    }
    int null_fd = open("/dev/null", O_RDWR | O_CLOEXEC);
    if (null_fd < 0) return 1;
    posix_spawn_file_actions_t actions;
    int action_result = posix_spawn_file_actions_init(&actions);
    int actions_initialized = action_result == 0;
    if (action_result == 0) action_result = posix_spawn_file_actions_adddup2(&actions, null_fd, STDIN_FILENO);
    if (action_result == 0) action_result = posix_spawn_file_actions_adddup2(&actions, null_fd, STDOUT_FILENO);
    if (action_result == 0) action_result = posix_spawn_file_actions_adddup2(&actions, null_fd, STDERR_FILENO);
    if (action_result == 0) action_result = posix_spawn_file_actions_addclose(&actions, null_fd);
    if (action_result != 0) {
        if (actions_initialized) posix_spawn_file_actions_destroy(&actions);
        close(null_fd);
        return 1;
    }
    pid_t child = 0;
    char *const args[] = {"top", "-l", "32", "-s", "1", NULL};
    int spawn_result = posix_spawn(&child, "/usr/bin/top", &actions, NULL, args, environ);
    posix_spawn_file_actions_destroy(&actions);
    close(null_fd);
    uid_t euid = (uid_t)-1, ruid = (uid_t)-1;
    int changed = 0;
    if (spawn_result == 0) {
        uint64_t deadline = monotonic_ns() + UINT64_C(2000000000);
        while (monotonic_ns() < deadline) {
            if (effective_uid(child, &euid, &ruid) == 0 && euid != getuid() && ruid == getuid()) {
                changed = 1;
                break;
            }
            sleep_ns(UINT64_C(10000000));
        }
    }
    char effect[256];
    snprintf(effect, sizeof(effect),
             "{\"event\":\"setuid-result\",\"spawn_error\":%d,\"child_pid\":%d,\"euid\":%d,\"ruid\":%d,\"euid_change_exercised\":%s}",
             spawn_result, spawn_result == 0 ? child : 0, (int)euid, (int)ruid, changed ? "true" : "false");
    append_json_line("effect", effect);
    printf("%s\n", effect);
    if (fflush(stdout) != 0 || emit_ready() != 0) return 1;
    lifetime_loop();
    if (spawn_result == 0) {
        kill(child, SIGKILL);
        while (waitpid(child, NULL, 0) < 0 && errno == EINTR) {
        }
    }
    return 0;
}

static int mode_orphan(int argc, char **argv)
{
    uint64_t seconds = argc > 3 ? strtoull(argv[3], NULL, 10) : 25;
    if (seconds == 0 || seconds > 25) seconds = 25;
    int ready[2];
    if (identity_record("orphan-root", NULL) != 0 || write_effect("orphan-root-start", 0) != 0 ||
        pipe(ready) != 0) {
        return 1;
    }
    pid_t child = fork();
    if (child < 0) return 1;
    if (child == 0) {
        close(ready[0]);
        fork_child_identity("orphan-child");
        setsid();
        g_deadline_ns = monotonic_ns() + seconds * UINT64_C(1000000000);
        char byte = 'R';
        if (write_effect("orphan-child-start", 0) != 0 || write(ready[1], &byte, 1) != 1) _exit(27);
        close(ready[1]);
        lifetime_loop();
        _exit(0);
    }
    close(ready[1]);
    char byte = 0;
    ssize_t n = read(ready[0], &byte, 1);
    close(ready[0]);
    if (n != 1 || emit_ready() != 0) return 1;
    return 0;
}

static int mode_exec(int argc, char **argv)
{
    if (argc < 4 || argv[3][0] != '/') return 2;
    if (identity_record("exec", NULL) != 0 || write_effect("exec-start", 0) != 0) return 1;
    execv(argv[3], argv + 3);
    return 127;
}

static int mode_chatty(void)
{
    if (identity_record("chatty", NULL) != 0 || write_effect("chatty-start", 0) != 0 || emit_ready() != 0) {
        return 1;
    }
    uint64_t sequence = 1;
    while (monotonic_ns() < g_deadline_ns) {
        if (printf("{\"event\":\"line\",\"seq\":%llu}\n", (unsigned long long)sequence) < 0 ||
            fflush(stdout) != 0 || write_effect("tick", sequence) != 0) {
            return 1;
        }
        sequence++;
        if (sleep_ns(UINT64_C(50000000)) != 0) return 1;
    }
    return 0;
}

static int mode_flood(void)
{
    if (identity_record("flood", NULL) != 0 || write_effect("flood-start", 0) != 0 || emit_ready() != 0) {
        return 1;
    }
    static char chunk[65536];
    memset(chunk, 'x', sizeof(chunk) - 1);
    chunk[sizeof(chunk) - 1] = '\n';
    uint64_t written = 0;
    while (written < UINT64_C(64) * 1024 * 1024 && monotonic_ns() < g_deadline_ns) {
        ssize_t n = write(STDOUT_FILENO, chunk, sizeof(chunk));
        if (n < 0 && errno != EINTR) break;
        if (n > 0) written += (uint64_t)n;
    }
    lifetime_loop();
    return 0;
}

static int open_probe(const char *path, int flags)
{
    int fd = open(path, flags | O_CLOEXEC);
    int saved = errno;
    if (fd >= 0) close(fd);
    return fd >= 0 ? 0 : saved;
}

static int mode_probe(int argc, char **argv)
{
    if (argc < 6 || identity_record("probe", NULL) != 0) return 1;
    char fds[1024] = "";
    size_t used = 0;
    for (int fd = 0; fd < 1024; ++fd) {
        if (fd != g_directory_fd && fcntl(fd, F_GETFD) != -1 && used < sizeof(fds) - 16) {
            used += (size_t)snprintf(fds + used, sizeof(fds) - used, "%s%d", used ? "," : "", fd);
        }
    }
    int sock = socket(AF_UNIX, SOCK_STREAM, 0);
    int connect_errno = 0;
    if (sock < 0) {
        connect_errno = errno;
    } else {
        struct sockaddr_un address = {.sun_family = AF_UNIX};
        snprintf(address.sun_path, sizeof(address.sun_path), "%s", argv[3]);
        if (connect(sock, (struct sockaddr *)&address, sizeof(address)) != 0) connect_errno = errno;
        close(sock);
    }
    char result[1500];
    snprintf(result, sizeof(result),
             "{\"event\":\"probe\",\"open_fds\":[%s],\"connect_errno\":%d,\"key_read_errno\":%d,"
             "\"journal_read_errno\":%d,\"journal_write_errno\":%d}",
             fds, connect_errno, open_probe(argv[4], O_RDONLY), open_probe(argv[5], O_RDONLY),
             open_probe(argv[5], O_WRONLY | O_APPEND));
    if (append_json_line("probe", result) != 0 || write_effect("probe-start", 0) != 0) return 1;
    printf("%s\n", result);
    if (emit_ready() != 0) return 1;
    close(STDIN_FILENO);
    close(STDOUT_FILENO);
    close(STDERR_FILENO);
    lifetime_loop();
    return 0;
}

static int mode_lookup(int argc, char **argv)
{
    if (argc < 4 || *argv[3] == '\0') {
        fprintf(stderr, "usage: label_workload lookup DIR NAME\n");
        return 2;
    }
    if (identity_record("lookup", NULL) != 0) {
        return 1;
    }
    mach_port_t service = MACH_PORT_NULL;
    kern_return_t result = bootstrap_look_up(bootstrap_port, argv[3], &service);
    if (service != MACH_PORT_NULL) {
        mach_port_deallocate(mach_task_self(), service);
    }
    char event[256];
    snprintf(event, sizeof(event), "{\"event\":\"lookup-result\",\"pid\":%d,\"returncode\":%d}",
             getpid(), result);
    if (append_json_line("effect", event) != 0) {
        return 1;
    }
    printf("%s\n", event);
    if (fflush(stdout) != 0 || emit_ready() != 0) {
        return 1;
    }
    lifetime_loop();
    return 0;
}

static int parse_token_csv(const char *text, audit_token_t *token)
{
    if (text == NULL) return -1;
    size_t length = strlen(text);
    if (length >= 2 && text[0] == '[' && text[length - 1] == ']') {
        text++;
        length -= 2;
    }
    size_t offset = 0;
    for (size_t index = 0; index < 8; ++index) {
        size_t start = offset;
        while (offset < length && text[offset] >= '0' && text[offset] <= '9') offset++;
        if (start == offset) return -1;
        errno = 0;
        char number[16];
        size_t digits = offset - start;
        if (digits >= sizeof(number)) return -1;
        memcpy(number, text + start, digits);
        number[digits] = '\0';
        char *end = NULL;
        unsigned long value = strtoul(number, &end, 10);
        if (errno != 0 || end == number || *end != '\0' || value > UINT_MAX) return -1;
        token->val[index] = (unsigned int)value;
        if (index < 7) {
            if (offset >= length || text[offset] != ',') return -1;
            offset++;
        } else if (offset != length) {
            return -1;
        }
    }
    return token->val[5] > 1 ? 0 : -1;
}

static int mode_identity(void)
{
    audit_token_t token;
    if (current_token(&token) != 0) {
        printf("{\"error\":\"identity_unavailable\",\"errno\":%d}\n", errno);
        return 1;
    }
    char json_token[128];
    token_json(&token, json_token, sizeof(json_token));
    printf("{\"pid\":%u,\"pidversion\":%u,\"token\":%s,\"role\":\"identity\",\"ppid\":%d}\n",
           audit_token_to_pid(token), audit_token_to_pidversion(token), json_token, getppid());
    return fflush(stdout) == 0 ? 0 : 1;
}

static int mode_signal(const char *csv, const char *signal_text)
{
    audit_token_t token;
    long signal_number;
    if (parse_token_csv(csv, &token) != 0 || parse_positive_long(signal_text, NSIG - 1, &signal_number) != 0) {
        fprintf(stderr, "usage: label_workload signal TOKENCSV SIGNUM\n");
        return 2;
    }
    errno = 0;
    int result = proc_signal_with_audittoken(&token, (int)signal_number);
    int error = errno;
    printf("{\"rc\":%d,\"errno\":%d,\"pid\":%u,\"pidversion\":%u}\n",
           result, error, audit_token_to_pid(token), audit_token_to_pidversion(token));
    return fflush(stdout) == 0 && result == 0 ? 0 : 1;
}

static int sysctl_process(pid_t pid, struct kinfo_proc *info)
{
    size_t length = sizeof(*info);
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
    if (sysctl(mib, 4, info, &length, NULL, 0) != 0) {
        return -1;
    }
    if (length != sizeof(*info)) {
        errno = ESRCH;
        return -1;
    }
    return 0;
}

static void print_status(const char *state, const char *reason, pid_t pid,
                         uint32_t expected_version, uint32_t current_version)
{
    printf("{\"state\":\"%s\",\"reason\":\"%s\",\"pid\":%d,\"pidversion\":%u,\"current_pidversion\":%u}\n",
           state, reason, pid, expected_version, current_version);
}

static int mode_status(const char *csv)
{
    audit_token_t expected;
    if (parse_token_csv(csv, &expected) != 0) {
        fprintf(stderr, "usage: label_workload status TOKENCSV\n");
        return 2;
    }
    pid_t pid = (pid_t)audit_token_to_pid(expected);
    uint32_t expected_version = audit_token_to_pidversion(expected);
    struct kinfo_proc info;
    if (sysctl_process(pid, &info) != 0) {
        if (errno == ESRCH || errno == ENOENT) {
            print_status("gone", "pid-absent", pid, expected_version, 0);
        } else {
            print_status("unknown", "sysctl-failed", pid, expected_version, 0);
        }
        return fflush(stdout) == 0 ? 0 : 1;
    }
    if (info.kp_proc.p_stat == SZOMB) {
        print_status("gone", "zombie", pid, expected_version, 0);
        return fflush(stdout) == 0 ? 0 : 1;
    }
    mach_port_t task = MACH_PORT_NULL;
    kern_return_t result = task_name_for_pid(mach_task_self(), pid, &task);
    if (result != KERN_SUCCESS || task == MACH_PORT_NULL) {
        print_status("unknown", "task-port-unavailable", pid, expected_version, 0);
        return fflush(stdout) == 0 ? 0 : 1;
    }
    audit_token_t current;
    mach_msg_type_number_t count = TASK_AUDIT_TOKEN_COUNT;
    result = task_info(task, TASK_AUDIT_TOKEN, (task_info_t)&current, &count);
    mach_port_deallocate(mach_task_self(), task);
    if (result != KERN_SUCCESS || count != TASK_AUDIT_TOKEN_COUNT || (pid_t)audit_token_to_pid(current) != pid) {
        print_status("unknown", "audit-token-unavailable", pid, expected_version, 0);
    } else {
        uint32_t current_version = audit_token_to_pidversion(current);
        print_status(current_version == expected_version ? "alive" : "reused",
                     current_version == expected_version ? "same-generation" : "pidversion-changed",
                     pid, expected_version, current_version);
    }
    return fflush(stdout) == 0 ? 0 : 1;
}

typedef char *(*issue_extension_fn)(const char *, const char *, uint32_t);
typedef int64_t (*consume_extension_fn)(const char *);

static void json_string(const char *input, char *output, size_t capacity)
{
    size_t used = 0;
    if (capacity == 0) return;
    output[used++] = '"';
    for (const unsigned char *cursor = (const unsigned char *)input; *cursor != '\0' && used + 2 < capacity; ++cursor) {
        if (*cursor == '"' || *cursor == '\\') {
            output[used++] = '\\';
            output[used++] = (char)*cursor;
        } else if (*cursor >= 0x20) {
            output[used++] = (char)*cursor;
        }
    }
    output[used++] = '"';
    output[used] = '\0';
}

static int mode_issue_extension(const char *control)
{
    issue_extension_fn issue = (issue_extension_fn)dlsym(RTLD_DEFAULT, "sandbox_extension_issue_mach");
    if (issue == NULL) {
        puts("{\"state\":\"unavailable\",\"reason\":\"issue-symbol-unavailable\"}");
        return fflush(stdout) == 0 ? 0 : 1;
    }
    errno = 0;
    char *token = issue("com.apple.app-sandbox.mach", control, 0);
    int error = errno;
    if (token == NULL) {
        printf("{\"state\":\"unavailable\",\"reason\":\"issue-failed\",\"errno\":%d}\n", error);
        return fflush(stdout) == 0 ? 0 : 1;
    }
    char escaped[4096];
    json_string(token, escaped, sizeof(escaped));
    printf("{\"token\":%s}\n", escaped);
    free(token);
    return fflush(stdout) == 0 ? 0 : 1;
}

static int mode_consume_extension(int argc, char **argv)
{
    if (argc < 4 || argv[3][0] == '\0') {
        fprintf(stderr, "usage: label_workload consume-extension DIR TOKEN\n");
        return 2;
    }
    if (identity_record("extension-consumer", NULL) != 0) {
        return 1;
    }
    consume_extension_fn consume = (consume_extension_fn)dlsym(RTLD_DEFAULT, "sandbox_extension_consume");
    int64_t handle = -1;
    int error = 0;
    const char *state = "unavailable";
    const char *reason = "consume-symbol-unavailable";
    if (consume != NULL) {
        errno = 0;
        handle = consume(argv[3]);
        error = errno;
        state = handle >= 0 ? "consumed" : "denied";
        reason = handle >= 0 ? "accepted" : "consume-failed";
    }
    printf("{\"event\":\"extension-consume\",\"state\":\"%s\",\"reason\":\"%s\",\"errno\":%d}\n",
           state, reason, error);
    if (fflush(stdout) != 0 || write_effect("extension-consume", 0) != 0 || emit_ready() != 0) {
        return 1;
    }
    lifetime_loop();
    return 0;
}

int main(int argc, char **argv)
{
    if (argc < 2) {
        fprintf(stderr, "usage: label_workload MODE DIR [MB]\n");
        return 2;
    }
    if (strcmp(argv[1], "identity") == 0) return mode_identity();
    if (strcmp(argv[1], "signal") == 0 && argc == 4) return mode_signal(argv[2], argv[3]);
    if (strcmp(argv[1], "status") == 0 && argc == 3) return mode_status(argv[2]);
    if (strcmp(argv[1], "issue-extension") == 0 && argc == 3) return mode_issue_extension(argv[2]);
    if (strcmp(argv[1], "consume-extension") == 0 && argc == 4) {
        if (open_workload_directory(argv[2]) < 0) return 1;
        g_deadline_ns = monotonic_ns() + LIFETIME_NS;
        int result = mode_consume_extension(argc, argv);
        close(g_directory_fd);
        return result;
    }
    if (argc < 3 || open_workload_directory(argv[2]) < 0) {
        fprintf(stderr, "label_workload: cannot open workload directory: %s\n", strerror(errno));
        return 2;
    }
    g_deadline_ns = monotonic_ns() + LIFETIME_NS;
    int result;
    if (strcmp(argv[1], "busy") == 0) {
        result = mode_busy(argc, argv);
    } else if (strcmp(argv[1], "steady") == 0) {
        result = mode_steady();
    } else if (strcmp(argv[1], "sleeper") == 0) {
        result = mode_sleeper();
    } else if (strcmp(argv[1], "delegate") == 0) {
        result = mode_delegate(argc, argv);
    } else if (strcmp(argv[1], "continue") == 0) {
        result = mode_continue();
    } else if (strcmp(argv[1], "zombie") == 0) {
        result = mode_zombie();
    } else if (strcmp(argv[1], "setuid-noise") == 0) {
        result = mode_setuid_noise();
    } else if (strcmp(argv[1], "probe") == 0) {
        result = mode_probe(argc, argv);
    } else if (strcmp(argv[1], "orphan") == 0) {
        result = mode_orphan(argc, argv);
    } else if (strcmp(argv[1], "exec") == 0) {
        result = mode_exec(argc, argv);
    } else if (strcmp(argv[1], "chatty") == 0) {
        result = mode_chatty();
    } else if (strcmp(argv[1], "flood") == 0) {
        result = mode_flood();
    } else if (strcmp(argv[1], "lookup") == 0) {
        result = mode_lookup(argc, argv);
    } else {
        fprintf(stderr, "label_workload: unknown mode: %s\n", argv[1]);
        result = 2;
    }
    if (g_directory_fd >= 0) close(g_directory_fd);
    return result;
}
