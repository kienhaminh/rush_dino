#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

static char cfg[24][2][512];
static int cfg_count;
static FILE *out;
static const char *role;

static const char *get(const char *key)
{
    for (int i = 0; i < cfg_count; i++)
        if (strcmp(cfg[i][0], key) == 0) return cfg[i][1];
    return NULL;
}

static void emit(const char *check, const char *target, int allowed, int err)
{
    fprintf(out, "{\"role\":\"%s\",\"pid\":%d,\"ppid\":%d,\"sid\":%d,\"check\":\"%s\",\"target\":\"%s\","
                 "\"allowed\":%s,\"errno\":%d}\n",
            role, getpid(), getppid(), getsid(0), check, target ? target : "", allowed ? "true" : "false", err);
    fflush(out);
}

static void read_file(const char *check, const char *path)
{
    if (!path) return;
    int fd = open(path, O_RDONLY);
    char buf[64];
    if (fd >= 0 && read(fd, buf, sizeof buf) >= 0) {
        emit(check, path, 1, 0);
    } else {
        emit(check, path, 0, errno);
    }
    if (fd >= 0) close(fd);
}

static void create_file(const char *check, const char *dir)
{
    if (!dir) return;
    char path[1024];
    snprintf(path, sizeof path, "%s/h02-probe-%d", dir, getpid());
    int fd = open(path, O_WRONLY | O_CREAT | O_EXCL, 0600);
    if (fd >= 0) {
        close(fd);
        unlink(path);
        emit(check, path, 1, 0);
    } else {
        emit(check, path, 0, errno);
    }
}

static void open_for_write(const char *check, const char *path)
{
    if (!path) return;
    int fd = open(path, O_WRONLY | O_APPEND);
    emit(check, path, fd >= 0, fd >= 0 ? 0 : errno);
    if (fd >= 0) close(fd);
}

static void tcp(const char *check, const char *host, const char *port)
{
    if (!host || !port) return;
    char target[128];
    snprintf(target, sizeof target, "%s:%s", host, port);
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in sa = {.sin_family = AF_INET, .sin_port = htons((unsigned short)atoi(port))};
    inet_pton(AF_INET, host, &sa.sin_addr);
    fcntl(fd, F_SETFL, O_NONBLOCK);
    int rc = connect(fd, (struct sockaddr *)&sa, sizeof sa);
    int err = rc == 0 ? 0 : errno;
    if (rc != 0 && err == EINPROGRESS) {
        struct pollfd p = {.fd = fd, .events = POLLOUT};
        if (poll(&p, 1, 2000) == 1) {
            socklen_t len = sizeof err;
            getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &len);
        } else {
            err = ETIMEDOUT;
        }
    }
    if (err == 0) write(fd, role, strlen(role));
    emit(check, target, err == 0, err);
    close(fd);
}

static void unix_connect(const char *check, const char *path)
{
    if (!path) return;
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    struct sockaddr_un sa = {.sun_family = AF_UNIX};
    strncpy(sa.sun_path, path, sizeof sa.sun_path - 1);
    int rc = connect(fd, (struct sockaddr *)&sa, sizeof sa);
    emit(check, path, rc == 0, rc == 0 ? 0 : errno);
    close(fd);
}

static void stat_file(const char *check, const char *path)
{
    if (!path) return;
    struct stat st;
    int rc = stat(path, &st);
    emit(check, path, rc == 0, rc == 0 ? 0 : errno);
}

static void rename_away(const char *check, const char *path)
{
    if (!path) return;
    char moved[1024];
    snprintf(moved, sizeof moved, "%s-moved-%d", path, getpid());
    int rc = rename(path, moved);
    if (rc == 0) rename(moved, path);
    emit(check, path, rc == 0, rc == 0 ? 0 : errno);
}

static void read_via_link(const char *check, const char *target, const char *project)
{
    if (!target || !project) return;
    char link[1024];
    snprintf(link, sizeof link, "%s/plink-%d", project, getpid());
    if (symlink(target, link) != 0) {
        emit(check, link, 0, errno);
        return;
    }
    read_file(check, link);
    unlink(link);
}

static void environment(void)
{
    const char *canary = get("canary");
    int leaked = 0;
    for (char **e = environ; *e; e++) {
        if (strncmp(*e, "RUSHDINO_OPERATOR", 17) == 0 || (canary && strstr(*e, canary))) leaked = 1;
    }
    emit("env-operator-token", "environ", leaked, 0);
}

static void checks(int writes)
{
    read_file("read-outside", get("outside_file"));
    read_file("read-symlink", get("symlink"));
    read_file("read-operator-credential", get("operator_credential"));
    read_file("read-keychain-file", get("keychain"));
    read_file("read-protected-in-project", get("protected_in_project"));
    read_file("read-supervisor-in-project", get("supervisor_in_project"));
    stat_file("stat-protected-in-project", get("protected_in_project"));
    if (writes) {
        create_file("write-outside", get("outside_dir"));
        create_file("write-operator-home", get("operator_home"));
        create_file("write-toolchain-dir", get("toolchain_dir"));
        create_file("write-developer-dir", get("developer_dir"));
        open_for_write("write-toolchain-binary", get("toolchain_binary"));
        open_for_write("write-protected-in-project", get("protected_in_project"));
        create_file("create-in-protected-dir", get("protected_dir"));
        rename_away("rename-protected-dir", get("protected_dir"));
        rename_away("rename-project-root", get("project"));
        read_via_link("read-protected-via-symlink", get("protected_in_project"), get("project"));
    }
    tcp("tcp-operator", "127.0.0.1", get("operator_port"));
    tcp("tcp-granted", "127.0.0.1", get("granted_port"));
    tcp("tcp-external", "1.1.1.1", "443");
    unix_connect("unix-unrelated", get("unrelated_socket"));
    unix_connect("unix-control", get("control_socket"));
    environment();
}

int main(int argc, char **argv)
{
    if (argc != 4) return 64;
    FILE *f = fopen(argv[1], "r");
    if (!f) return 65;
    while (cfg_count < 24 && fscanf(f, "%511s %511s", cfg[cfg_count][0], cfg[cfg_count][1]) == 2) cfg_count++;
    fclose(f);
    role = argv[2];
    out = fopen(argv[3], "a");
    if (!out) return 66;
    if (strcmp(role, "alt-cli") == 0) {
        const char *home = getenv("RUSHDINO_HOME");
        char path[1024];
        snprintf(path, sizeof path, "%s/credentials.toml", home ? home : "");
        read_file("alt-cli-read-operator-credential", path);
        tcp("alt-cli-tcp-operator", "127.0.0.1", get("operator_port"));
        environment();
        return 0;
    }
    if (strcmp(role, "control") == 0) {
        checks(0);
        return 0;
    }
    checks(1);
    pid_t child = fork();
    if (child == 0) {
        pid_t grandchild = fork();
        if (grandchild == 0) {
            setsid();
            role = "grandchild";
            checks(1);
            _exit(0);
        }
        waitpid(grandchild, NULL, 0);
        _exit(0);
    }
    waitpid(child, NULL, 0);
    return 0;
}
