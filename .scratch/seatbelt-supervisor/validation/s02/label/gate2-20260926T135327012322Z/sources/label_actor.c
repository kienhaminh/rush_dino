#include <errno.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

extern char **environ;
extern int sandbox_init(const char *, uint64_t, char **);
extern int posix_spawnattr_setmacpolicyinfo_np(posix_spawnattr_t *, const char *, void *, size_t);

static void say(const char *event, int rc, int err) {
  printf("{\"actor\":%d,\"event\":\"%s\",\"rc\":%d,\"errno\":%d}\n", getpid(), event, rc, err);
  fflush(stdout);
}

int main(int argc, char **argv) {
  if (argc < 3) return 2;
  const char *variant = argv[1];
  const char *label = argv[2];
  char deny_label[512];
  snprintf(deny_label, sizeof deny_label,
           "(version 1)(allow default)(deny mach-lookup (global-name \"%s\"))", label);
  say("ready", 0, 0);

  if (strcmp(variant, "control") == 0) {
    execl("/bin/sleep", "sleep", "5", NULL);
  } else if (strcmp(variant, "appsandbox") == 0 && argc > 3) {
    execl(argv[3], argv[3], NULL);
  } else if (strcmp(variant, "platformapp") == 0) {
    execl("/System/Applications/Calculator.app/Contents/MacOS/Calculator", "Calculator", NULL);
  } else if (strcmp(variant, "spawnplain") == 0) {
    pid_t child = 0;
    char *args[] = {"sleep", "5", NULL};
    int rc = posix_spawn(&child, "/bin/sleep", NULL, NULL, args, environ);
    printf("{\"actor\":%d,\"event\":\"posix_spawn\",\"rc\":%d,\"child\":%d}\n", getpid(), rc, child);
    fflush(stdout);
    sleep(5);
    return 0;
  } else if (strcmp(variant, "nested") == 0) {
    execl("/usr/bin/sandbox-exec", "sandbox-exec", "-p", deny_label, "/bin/sleep", "5", NULL);
  } else if (strcmp(variant, "selfinit") == 0) {
    char *error = NULL;
    int rc = sandbox_init(deny_label, 0, &error);
    say("sandbox_init", rc, errno);
    sleep(5);
    return 0;
  } else if (strcmp(variant, "spawnmac") == 0) {
    posix_spawnattr_t attr;
    posix_spawnattr_init(&attr);
    int rc = posix_spawnattr_setmacpolicyinfo_np(&attr, "Sandbox", deny_label, strlen(deny_label) + 1);
    say("setmacpolicyinfo", rc, 0);
    pid_t child = 0;
    char *args[] = {"sleep", "5", NULL};
    rc = posix_spawn(&child, "/bin/sleep", NULL, &attr, args, environ);
    printf("{\"actor\":%d,\"event\":\"posix_spawn\",\"rc\":%d,\"child\":%d}\n", getpid(), rc, child);
    fflush(stdout);
    sleep(5);
    return 0;
  } else if (strcmp(variant, "setuid") == 0) {
    int fds[2];
    if (pipe(fds) == 0) dup2(fds[0], 0);
    execl("/usr/bin/su", "su", NULL);
  } else {
    return 2;
  }
  say("exec_failed", -1, errno);
  sleep(5);
  return 0;
}
