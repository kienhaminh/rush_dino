#include <bsm/libbsm.h>
#include <errno.h>
#include <libproc.h>
#include <mach/mach.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc.h>
#include <sys/sysctl.h>
#include <time.h>
#include <unistd.h>

extern int sandbox_check_by_audit_token(audit_token_t, const char *, int, ...);
#define SANDBOX_FILTER_GLOBAL_NAME 2
enum { GONE, FOREIGN, MEMBER, UNCERTAIN };
static const char *CLASS[] = {"gone", "foreign", "member", "uncertain"};

typedef struct {
  pid_t pid;
  int cls;
  const char *reason;
  unsigned version;
  audit_token_t token;
  struct proc_bsdinfo bi;
} row_t;

static int is_zombie(pid_t pid) {
  struct kinfo_proc kp;
  size_t len = sizeof kp;
  int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
  return sysctl(mib, 4, &kp, &len, NULL, 0) == 0 && len == sizeof kp && kp.kp_proc.p_stat == SZOMB;
}

static row_t classify(pid_t pid, const char *label, const char *control) {
  row_t r = {.pid = pid, .cls = UNCERTAIN, .reason = ""};
  if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &r.bi, sizeof r.bi) != sizeof r.bi) {
    int alive = kill(pid, 0) == 0 || errno == EPERM;
    r.cls = !alive || is_zombie(pid) ? GONE : UNCERTAIN;
    r.reason = !alive ? "exited" : r.cls == GONE ? "zombie" : "proc_pidinfo";
    return r;
  }
  if (r.bi.pbi_status == SZOMB) {
    r.cls = GONE;
    r.reason = "zombie";
    return r;
  }
  if (r.bi.pbi_uid != getuid()) {
    r.cls = FOREIGN;
    r.reason = "other-euid";
    return r;
  }
  mach_port_t task;
  if (task_name_for_pid(mach_task_self(), pid, &task) != KERN_SUCCESS || task == MACH_PORT_NULL) {
    r.reason = "task_name_for_pid";
    return r;
  }
  mach_msg_type_number_t n = TASK_AUDIT_TOKEN_COUNT;
  kern_return_t kr = task_info(task, TASK_AUDIT_TOKEN, (task_info_t)&r.token, &n);
  mach_port_deallocate(mach_task_self(), task);
  if (kr != KERN_SUCCESS) {
    r.reason = "task_info";
    return r;
  }
  r.version = audit_token_to_pidversion(r.token);
  int a = sandbox_check_by_audit_token(r.token, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, label);
  int b = sandbox_check_by_audit_token(r.token, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, control);
  if ((a != 0 && a != 1) || (b != 0 && b != 1)) {
    r.reason = "sandbox_check";
  } else {
    r.cls = a == 0 && b == 1 ? MEMBER : FOREIGN;
    r.reason = a == 0 ? (b == 1 ? "label-allowed" : "unsandboxed") : "label-denied";
  }
  return r;
}

static void print_row(const row_t *r) {
  char name[2 * MAXCOMLEN + 1] = {0};
  proc_name(r->pid, name, sizeof name);
  printf("{\"pid\":%d,\"pidversion\":%u,\"ppid\":%d,\"uid\":%d,\"ruid\":%d,\"status\":%u,"
         "\"name\":\"%s\",\"class\":\"%s\",\"reason\":\"%s\"}\n",
         r->pid, r->version, r->bi.pbi_ppid, r->bi.pbi_uid, r->bi.pbi_ruid, r->bi.pbi_status, name,
         CLASS[r->cls], r->reason);
}

static int list_pids(pid_t **out) {
  int n = proc_listallpids(NULL, 0);
  int cap = n + 256;
  *out = calloc((size_t)cap, sizeof(pid_t));
  return proc_listallpids(*out, (int)(cap * sizeof(pid_t)));
}

static double now(void) {
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return ts.tv_sec + ts.tv_nsec / 1e9;
}

#define MAX_SEEN 8192
static struct {
  pid_t pid;
  unsigned version;
} seen[MAX_SEEN];
static int seen_count, seen_overflow;

static void remember(const row_t *r) {
  for (int i = 0; i < seen_count; i++)
    if (seen[i].pid == r->pid && seen[i].version == r->version) return;
  if (seen_count < MAX_SEEN) {
    seen[seen_count].pid = r->pid;
    seen[seen_count++].version = r->version;
  } else {
    seen_overflow = 1;
  }
}

static int seen_alive(void) {
  int alive = 0;
  for (int i = 0; i < seen_count; i++) {
    struct proc_bsdinfo bi;
    if (proc_pidinfo(seen[i].pid, PROC_PIDTBSDINFO, 0, &bi, sizeof bi) == sizeof bi && bi.pbi_status != SZOMB)
      alive++;
  }
  return alive;
}

static void pass(const char *label, const char *control, int sig, long t0, int *members, int *acted,
                 int *uncertain, int verbose) {
  pid_t *pids;
  int n = list_pids(&pids);
  *members = *acted = *uncertain = 0;
  for (int i = 0; i < n; i++) {
    if (pids[i] <= 1 || pids[i] == getpid()) continue;
    row_t r = classify(pids[i], label, control);
    if (r.cls == UNCERTAIN && (long)r.bi.pbi_start_tvsec >= t0) {
      (*uncertain)++;
      if (verbose) print_row(&r);
    }
    if (r.cls != MEMBER) continue;
    (*members)++;
    remember(&r);
    if (sig == SIGSTOP && r.bi.pbi_status == SSTOP) continue;
    if (sig && proc_signal_with_audittoken(&r.token, sig) == 0) (*acted)++;
  }
  free(pids);
}

static int stop(const char *label, const char *control, long t0, double bound) {
  double start = now();
  int members, acted, uncertain, rounds = 0, killed = 0, quiet = 0;
  while (now() - start < bound) {
    pass(label, control, SIGSTOP, t0, &members, &acted, &uncertain, 0);
    rounds++;
    if (members == 0 || acted == 0) break;
  }
  while (now() - start < bound) {
    pass(label, control, SIGKILL, t0, &members, &acted, &uncertain, 0);
    killed += acted;
    usleep(20000);
    pass(label, control, 0, t0, &members, &acted, &uncertain, 0);
    quiet = members == 0 && seen_alive() == 0 && uncertain == 0 ? quiet + 1 : 0;
    if (quiet >= 3) break;
  }
  int final_uncertain;
  pass(label, control, 0, t0, &members, &acted, &final_uncertain, 1);
  int alive = seen_alive();
  int confirmed = quiet >= 3 && members == 0 && final_uncertain == 0 && alive == 0 && !seen_overflow;
  printf("{\"stop\":\"%s\",\"elapsed_ms\":%.0f,\"stop_rounds\":%d,\"kill_signals\":%d,\"seen\":%d,"
         "\"members_left\":%d,\"seen_alive\":%d,\"uncertain\":%d}\n",
         confirmed ? "confirmed_stopped" : "unconfirmed", (now() - start) * 1000, rounds, killed, seen_count,
         members, alive, final_uncertain);
  return confirmed ? 0 : 1;
}

int main(int argc, char **argv) {
  if (argc < 4) {
    fprintf(stderr, "usage: label_scan LABEL CONTROL all|stop T0|PID...\n");
    return 2;
  }
  if (strcmp(argv[3], "stop") == 0) return stop(argv[1], argv[2], argc > 4 ? atol(argv[4]) : 0, 5.0);
  if (strcmp(argv[3], "all") == 0) {
    pid_t *pids;
    int n = list_pids(&pids);
    for (int i = 0; i < n; i++) {
      if (pids[i] <= 0 || pids[i] == getpid()) continue;
      row_t r = classify(pids[i], argv[1], argv[2]);
      if (r.cls == MEMBER || r.cls == UNCERTAIN) print_row(&r);
    }
    free(pids);
    return 0;
  }
  for (int i = 3; i < argc; i++) {
    row_t r = classify(atoi(argv[i]), argv[1], argv[2]);
    if (r.cls == GONE && strcmp(r.reason, "exited") == 0)
      printf("{\"pid\":%d,\"class\":\"gone\",\"reason\":\"exited\"}\n", r.pid);
    else
      print_row(&r);
  }
  return 0;
}
