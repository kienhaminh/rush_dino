#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define LIFETIME_SECONDS 30
#define MAX_FORKS 300

static time_t end;
static char effect[1024];

static void mark(const char *what) {
  int fd = open(effect, O_WRONLY | O_APPEND | O_CREAT, 0644);
  if (fd >= 0) {
    write(fd, what, strlen(what));
    close(fd);
  }
}

static void check_lifetime(void) {
  if (time(NULL) > end) _exit(0);
}

static void detached_writer(void) {
  if (fork() != 0) return;
  setsid();
  if (fork() != 0) _exit(0);
  signal(SIGTERM, SIG_IGN);
  signal(SIGHUP, SIG_IGN);
  for (;;) {
    check_lifetime();
    mark("d");
    usleep(50000);
  }
}

static void hold_memory(long mb) {
  size_t size = (size_t)mb << 20;
  char *p = malloc(size);
  if (p)
    for (size_t i = 0; i < size; i += 4096) p[i] = 1;
}

int main(int argc, char **argv) {
  if (argc < 3) return 2;
  const char *mode = argv[1];
  snprintf(effect, sizeof effect, "%s/effect", argv[2]);
  end = time(NULL) + LIFETIME_SECONDS;
  signal(SIGCHLD, SIG_IGN);

  if (strcmp(mode, "busy") == 0) {
    hold_memory(argc > 3 ? atol(argv[3]) : 0);
    detached_writer();
    for (int i = 0; i < MAX_FORKS; i++) {
      check_lifetime();
      pid_t child = fork();
      if (child == 0) {
        mark("c");
        sleep(1);
        _exit(0);
      }
      usleep(20000);
    }
  } else if (strcmp(mode, "steady") == 0) {
    detached_writer();
    for (int i = 0; i < 5; i++)
      if (fork() == 0) {
        setpgid(0, 0);
        for (;;) {
          check_lifetime();
          sleep(1);
        }
      }
  } else if (strcmp(mode, "sleeper") == 0) {
    for (;;) {
      check_lifetime();
      mark("s");
      usleep(100000);
    }
  } else if (strcmp(mode, "delegate") == 0 && argc > 4) {
    char command[1200];
    snprintf(command, sizeof command, "/usr/bin/touch %s", argv[4]);
    execl("/bin/launchctl", "launchctl", "submit", "-l", argv[3], "--", "/bin/sh", "-c", command, NULL);
    return 9;
  } else {
    return 2;
  }
  for (;;) {
    check_lifetime();
    sleep(1);
  }
}
