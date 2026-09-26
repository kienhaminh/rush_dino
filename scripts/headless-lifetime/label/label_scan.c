#include <bsm/libbsm.h>
#include <errno.h>
#include <signal.h>
#include <libproc.h>
#include <mach/mach.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc.h>
#include <sys/sysctl.h>
#include <unistd.h>

extern int sandbox_check_by_audit_token(audit_token_t, const char *, int, ...);
#define SANDBOX_FILTER_GLOBAL_NAME 2

static const char *class_name(int c) {
  return c == 1 ? "member" : c == 0 ? "foreign" : "uncertain";
}

static void classify(pid_t pid, const char *label, const char *control) {
  struct proc_bsdinfo bi;
  if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &bi, sizeof bi) != sizeof bi) {
    struct kinfo_proc kp;
    size_t len = sizeof kp;
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
    int alive = kill(pid, 0) == 0 || errno == EPERM;
    if (alive && sysctl(mib, 4, &kp, &len, NULL, 0) == 0 && len == sizeof kp && kp.kp_proc.p_stat == SZOMB)
      printf("{\"pid\":%d,\"class\":\"gone\",\"reason\":\"zombie\"}\n", pid);
    else
      printf("{\"pid\":%d,\"class\":\"%s\",\"reason\":\"proc_pidinfo\"}\n", pid, alive ? "uncertain" : "gone");
    return;
  }
  int cls = -1;
  const char *reason = "";
  unsigned version = 0;
  if (bi.pbi_status == SZOMB) {
    reason = "zombie";
  } else {
    mach_port_t task;
    kern_return_t kr = task_name_for_pid(mach_task_self(), pid, &task);
    if (kr != KERN_SUCCESS || task == MACH_PORT_NULL) {
      reason = "task_name_for_pid";
    } else {
      audit_token_t token;
      mach_msg_type_number_t n = TASK_AUDIT_TOKEN_COUNT;
      kr = task_info(task, TASK_AUDIT_TOKEN, (task_info_t)&token, &n);
      mach_port_deallocate(mach_task_self(), task);
      if (kr != KERN_SUCCESS) {
        reason = "task_info";
      } else {
        version = audit_token_to_pidversion(token);
        int a = sandbox_check_by_audit_token(token, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, label);
        int b = sandbox_check_by_audit_token(token, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, control);
        if ((a != 0 && a != 1) || (b != 0 && b != 1)) {
          reason = "sandbox_check";
        } else {
          cls = a == 0 && b == 1;
          reason = a == 0 ? (b == 1 ? "label-allowed" : "unsandboxed") : "label-denied";
        }
      }
    }
  }
  char name[2 * MAXCOMLEN + 1] = {0};
  proc_name(pid, name, sizeof name);
  printf("{\"pid\":%d,\"pidversion\":%u,\"ppid\":%d,\"uid\":%d,\"ruid\":%d,\"status\":%u,"
         "\"name\":\"%s\",\"class\":\"%s\",\"reason\":\"%s\"}\n",
         pid, version, bi.pbi_ppid, bi.pbi_uid, bi.pbi_ruid, bi.pbi_status, name,
         class_name(cls), reason);
}

int main(int argc, char **argv) {
  if (argc < 4) {
    fprintf(stderr, "usage: label_scan LABEL CONTROL all|PID...\n");
    return 2;
  }
  if (strcmp(argv[3], "all") == 0) {
    int n = proc_listallpids(NULL, 0);
    pid_t *pids = calloc((size_t)n + 64, sizeof(pid_t));
    n = proc_listallpids(pids, (int)((n + 64) * sizeof(pid_t)));
    for (int i = 0; i < n; i++)
      if (pids[i] > 0 && pids[i] != getpid()) classify(pids[i], argv[1], argv[2]);
    free(pids);
    return 0;
  }
  for (int i = 3; i < argc; i++) classify(atoi(argv[i]), argv[1], argv[2]);
  return 0;
}
