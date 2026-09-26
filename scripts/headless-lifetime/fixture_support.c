#include "fixture.h"

int fail(const char *what, int error)
{
    fprintf(stderr, "fixture: %s: %s (%d)\n", what, strerror(error), error);
    return 1;
}

int parse_decimal(const char *text, size_t length, uint64_t maximum, uint64_t *value)
{
    uint64_t parsed = 0;

    if (length == 0) {
        return -1;
    }
    for (size_t i = 0; i < length; ++i) {
        unsigned char ch = (unsigned char)text[i];
        if (ch < '0' || ch > '9') {
            return -1;
        }
        unsigned int digit = ch - '0';
        if (parsed > (maximum - digit) / 10) {
            return -1;
        }
        parsed = parsed * 10 + digit;
    }
    *value = parsed;
    return 0;
}

int parse_token(const char *csv, audit_token_t *token)
{
    const char *start = csv;
    for (size_t i = 0; i < 8; ++i) {
        const char *end = strchr(start, ',');
        if (i < 7 && end == NULL) {
            return -1;
        }
        if (i == 7 && end != NULL) {
            return -1;
        }
        size_t length = end == NULL ? strlen(start) : (size_t)(end - start);
        uint64_t field;
        if (parse_decimal(start, length, UINT_MAX, &field) != 0) {
            return -1;
        }
        token->val[i] = (unsigned int)field;
        start = end == NULL ? start + length : end + 1;
    }
    return token->val[5] > 1 ? 0 : -1;
}

int fetch_audit_token(audit_token_t *token)
{
    mach_msg_type_number_t count = TASK_AUDIT_TOKEN_COUNT;
    kern_return_t result = task_info(mach_task_self(), TASK_AUDIT_TOKEN,
                                     (task_info_t)token, &count);
    if (result != KERN_SUCCESS) {
        fprintf(stderr, "fixture: task_info(TASK_AUDIT_TOKEN): %s (%d)\n",
                mach_error_string(result), result);
        return -1;
    }
    if (count != TASK_AUDIT_TOKEN_COUNT || token->val[5] <= 1) {
        fprintf(stderr, "fixture: task_info returned an invalid audit token\n");
        return -1;
    }
    return 0;
}

int write_all(int fd, const char *bytes, size_t length)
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

int write_json_file(int directory_fd, const char *name, const char *json)
{
    int fd = openat(directory_fd, name,
                    O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW, 0600);
    if (fd < 0) {
        return -1;
    }
    size_t length = strlen(json);
    int result = write_all(fd, json, length);
    int saved_error = result == 0 ? 0 : errno;
    if (result == 0 && fsync(fd) != 0) {
        result = -1;
        saved_error = errno;
    }
    if (close(fd) != 0 && result == 0) {
        result = -1;
        saved_error = errno;
    }
    if (result != 0) {
        errno = saved_error;
    }
    return result;
}

int open_fixture_directory(const char *path)
{
    return open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW);
}

int format_token(const audit_token_t *token, char *buffer, size_t capacity)
{
    int length = snprintf(buffer, capacity,
                          "[%u,%u,%u,%u,%u,%u,%u,%u]",
                          token->val[0], token->val[1], token->val[2], token->val[3],
                          token->val[4], token->val[5], token->val[6], token->val[7]);
    return length < 0 || (size_t)length >= capacity ? -1 : length;
}

uint64_t monotonic_ns(void)
{
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) {
        return 0;
    }
    return (uint64_t)now.tv_sec * NANOSECONDS_PER_SECOND + (uint64_t)now.tv_nsec;
}

int sleep_until(uint64_t target_ns)
{
    for (;;) {
        uint64_t now = monotonic_ns();
        if (now == 0 || now >= target_ns) {
            return now == 0 ? -1 : 0;
        }
        uint64_t remaining = target_ns - now;
        struct timespec delay = {
            .tv_sec = (time_t)(remaining / NANOSECONDS_PER_SECOND),
            .tv_nsec = (long)(remaining % NANOSECONDS_PER_SECOND),
        };
        if (nanosleep(&delay, NULL) == 0 || errno == EINTR) {
            continue;
        }
        return -1;
    }
}

int close_inherited_stdio(void)
{
    int failed = 0;
    for (int fd = STDIN_FILENO; fd <= STDERR_FILENO; ++fd) {
        if (close(fd) != 0 && errno != EBADF) {
            failed = 1;
        }
    }
    return failed ? -1 : 0;
}

int wait_for_child(pid_t child, int *status)
{
    for (;;) {
        pid_t result = waitpid(child, status, 0);
        if (result == child) {
            return 0;
        }
        if (result < 0 && errno == EINTR) {
            continue;
        }
        return result < 0 ? errno : ECHILD;
    }
}

int executable_path(char path[PATH_MAX])
{
    char unresolved[PATH_MAX];
    uint32_t length = sizeof(unresolved);
    if (_NSGetExecutablePath(unresolved, &length) != 0) {
        errno = ENAMETOOLONG;
        return -1;
    }
    if (realpath(unresolved, path) == NULL) {
        return -1;
    }
    return 0;
}

