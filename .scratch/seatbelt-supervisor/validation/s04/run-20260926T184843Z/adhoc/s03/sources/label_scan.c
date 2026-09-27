#include <bsm/libbsm.h>
#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <libproc.h>
#include <mach/mach.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc.h>
#include <sys/sysctl.h>
#include <time.h>
#include <unistd.h>

extern int sandbox_check_by_audit_token(audit_token_t, const char *, int, ...);
extern int sandbox_check(pid_t, const char *, int, ...);
#define PROC_PIDUNIQIDENTIFIERINFO_FLAVOR 17
struct uniqid_info {
  uint8_t uuid[16];
  uint64_t uniqueid;
  uint64_t reserved[4];
};
#define SANDBOX_FILTER_GLOBAL_NAME 2
#define PID_LIST_RETRIES 6
#define PID_LIST_MAX 1048576
#define MAX_SEEN 8192
#define MAX_STOP_PASSES 512
enum { GONE, FOREIGN, MEMBER, UNCERTAIN };
static const char *CLASS[] = {"gone", "foreign", "member", "uncertain"};

typedef struct {
  pid_t pid;
  int cls;
  const char *reason;
  uint32_t version;
  int birth_known;
  int token_known;
  audit_token_t token;
  struct proc_bsdinfo bi;
} row_t;

typedef struct {
  int members;
  int stopped;
  int acted;
  int uncertain;
  int signal_errors;
  int enumeration_error;
} pass_result_t;

static const char *list_error;
static int seen_uncertain;
static int seen_overflow;
static int timing_errors;
static const char *seen_phase;
static double seen_started;
static struct {
  pid_t pid;
  uint32_t version;
  audit_token_t token;
} seen[MAX_SEEN];
static int seen_count;

static int is_zombie(pid_t pid) {
  struct kinfo_proc kp;
  size_t len = sizeof kp;
  int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
  return sysctl(mib, 4, &kp, &len, NULL, 0) == 0 && len == sizeof kp && kp.kp_proc.p_stat == SZOMB;
}

static int definitely_gone(pid_t pid) {
  if (is_zombie(pid)) return 1;
  errno = 0;
  return kill(pid, 0) < 0 && errno == ESRCH;
}

static double clock_value(clockid_t id) {
  struct timespec ts;
  if (clock_gettime(id, &ts) != 0) {
    timing_errors++;
    return (double)time(NULL);
  }
  return (double)ts.tv_sec + (double)ts.tv_nsec / 1000000000.0;
}

static double now(void) { return clock_value(CLOCK_MONOTONIC); }

static uint64_t wall_time_ms(void) {
  struct timespec ts;
  if (clock_gettime(CLOCK_REALTIME, &ts) != 0) {
    timing_errors++;
    return 0;
  }
  return (uint64_t)ts.tv_sec * 1000 + (uint64_t)ts.tv_nsec / 1000000;
}

static int read_audit_token(pid_t pid, audit_token_t *token, const char **reason) {
  mach_port_t task = MACH_PORT_NULL;
  kern_return_t kr = task_name_for_pid(mach_task_self(), pid, &task);
  if (kr != KERN_SUCCESS || task == MACH_PORT_NULL) {
    *reason = "task_name_for_pid";
    return definitely_gone(pid) ? -1 : 0;
  }

  mach_msg_type_number_t count = TASK_AUDIT_TOKEN_COUNT;
  kr = task_info(task, TASK_AUDIT_TOKEN, (task_info_t)token, &count);
  mach_port_deallocate(mach_task_self(), task);
  if (kr != KERN_SUCCESS || count < TASK_AUDIT_TOKEN_COUNT) {
    *reason = kr == KERN_SUCCESS ? "task_audit_token_size" : "task_info";
    return definitely_gone(pid) ? -1 : 0;
  }
  if (audit_token_to_pid(*token) != pid) {
    *reason = "audit_token_pid_mismatch";
    return 0;
  }
  return 1;
}

static int kinfo_bsdinfo(pid_t pid, struct proc_bsdinfo *bi) {
  struct kinfo_proc kp;
  size_t len = sizeof kp;
  int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, pid};
  if (sysctl(mib, 4, &kp, &len, NULL, 0) != 0 || len != sizeof kp || kp.kp_proc.p_pid != pid) return 0;
  memset(bi, 0, sizeof *bi);
  bi->pbi_pid = (uint32_t)pid;
  bi->pbi_ppid = (uint32_t)kp.kp_eproc.e_ppid;
  bi->pbi_uid = kp.kp_eproc.e_ucred.cr_uid;
  bi->pbi_ruid = kp.kp_eproc.e_pcred.p_ruid;
  bi->pbi_status = (uint32_t)kp.kp_proc.p_stat;
  bi->pbi_start_tvsec = (uint64_t)kp.kp_proc.p_starttime.tv_sec;
  bi->pbi_start_tvusec = (uint64_t)kp.kp_proc.p_starttime.tv_usec;
  return 1;
}

static int read_uniqueid(pid_t pid, uint64_t *id) {
  struct uniqid_info info;
  if (proc_pidinfo(pid, PROC_PIDUNIQIDENTIFIERINFO_FLAVOR, 0, &info, sizeof info) != sizeof info) return 0;
  *id = info.uniqueid;
  return 1;
}

static void classify_by_pid(row_t *r, const char *label, const char *control) {
  uint64_t before = 0, after = 0;
  if (!read_uniqueid(r->pid, &before)) {
    if (definitely_gone(r->pid)) {
      r->cls = GONE;
      r->reason = "exited";
    } else {
      r->reason = "pid-uniqueid";
    }
    return;
  }
  int label_result = sandbox_check(r->pid, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, label);
  int control_result = sandbox_check(r->pid, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, control);
  if (!read_uniqueid(r->pid, &after) || after != before) {
    if (definitely_gone(r->pid)) {
      r->cls = GONE;
      r->reason = "exited";
    } else {
      r->reason = "pid-identity-changed";
    }
    return;
  }
  if ((label_result != 0 && label_result != 1) || (control_result != 0 && control_result != 1)) {
    r->reason = "pid-sandbox_check";
  } else if (label_result == 0 && control_result == 1) {
    r->reason = "pid-label-allowed-unsignalable";
  } else {
    r->cls = FOREIGN;
    r->reason = label_result == 0 ? "pid-control-allowed" : "pid-label-denied";
  }
}

static row_t classify(pid_t pid, const char *label, const char *control) {
  row_t r = {.pid = pid, .cls = UNCERTAIN, .reason = "unclassified"};
  int info = proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &r.bi, sizeof r.bi);
  if (info != sizeof r.bi && kinfo_bsdinfo(pid, &r.bi)) info = sizeof r.bi;
  if (info != sizeof r.bi) {
    const char *token_reason = "";
    int token_status = read_audit_token(pid, &r.token, &token_reason);
    if (token_status > 0) {
      r.token_known = 1;
      r.version = (uint32_t)audit_token_to_pidversion(r.token);
    }
    if (is_zombie(pid) || token_status < 0 || definitely_gone(pid)) {
      r.cls = GONE;
      r.reason = is_zombie(pid) ? "zombie" : "exited";
    } else {
      r.reason = "proc_pidinfo";
      if (!r.token_known) classify_by_pid(&r, label, control);
    }
    return r;
  }

  if (r.bi.pbi_pid != (uint32_t)pid) {
    r.reason = "proc_pidinfo_pid_mismatch";
    return r;
  }
  r.birth_known = r.bi.pbi_start_tvsec != 0 || r.bi.pbi_start_tvusec != 0;
  if (r.bi.pbi_status == SZOMB) {
    r.cls = GONE;
    r.reason = "zombie";
    return r;
  }

  const char *token_reason = "";
  int token_status = read_audit_token(pid, &r.token, &token_reason);
  if (token_status > 0) {
    r.token_known = 1;
    r.version = (uint32_t)audit_token_to_pidversion(r.token);
  }

  if (r.bi.pbi_uid != getuid()) {
    if (r.bi.pbi_ruid != getuid()) {
      r.cls = FOREIGN;
      r.reason = "other-uid";
      return r;
    }
    r.reason = "setuid-real-uid-current";
    if (token_status == 0) {
      classify_by_pid(&r, label, control);
      return r;
    }
  }
  if (token_status <= 0) {
    if (token_status < 0) {
      r.cls = GONE;
      r.reason = "exited";
    } else {
      r.reason = token_reason;
      classify_by_pid(&r, label, control);
    }
    return r;
  }

  int label_result = sandbox_check_by_audit_token(r.token, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, label);
  int control_result = sandbox_check_by_audit_token(r.token, "mach-lookup", SANDBOX_FILTER_GLOBAL_NAME, control);
  if ((label_result != 0 && label_result != 1) || (control_result != 0 && control_result != 1)) {
    r.reason = "sandbox_check";
  } else if (label_result == 0 && control_result == 1) {
    r.cls = MEMBER;
    r.reason = "label-allowed";
  } else {
    r.cls = FOREIGN;
    r.reason = label_result == 0 ? "control-allowed" : "label-denied";
  }
  return r;
}

static void print_json_string(FILE *out, const char *value) {
  fputc('"', out);
  for (const unsigned char *p = (const unsigned char *)value; *p; p++) {
    switch (*p) {
      case '"': fputs("\\\"", out); break;
      case '\\': fputs("\\\\", out); break;
      case '\b': fputs("\\b", out); break;
      case '\f': fputs("\\f", out); break;
      case '\n': fputs("\\n", out); break;
      case '\r': fputs("\\r", out); break;
      case '\t': fputs("\\t", out); break;
      default:
        if (*p < 0x20 || *p >= 0x80)
          fprintf(out, "\\u%04x", *p);
        else
          fputc(*p, out);
    }
  }
  fputc('"', out);
}

static void print_row(FILE *out, const row_t *r, const char *phase, double started) {
  char name[2 * MAXCOMLEN + 1] = {0};
  proc_name(r->pid, name, sizeof name);
  fprintf(out,
          "{\"pid\":%d,\"pidversion\":%u,\"ppid\":%d,\"uid\":%d,\"ruid\":%d,\"status\":%u,\"name\":",
          r->pid, r->version, r->bi.pbi_ppid, r->bi.pbi_uid, r->bi.pbi_ruid, r->bi.pbi_status);
  print_json_string(out, name);
  fputs(",\"class\":", out);
  print_json_string(out, CLASS[r->cls]);
  fputs(",\"reason\":", out);
  print_json_string(out, r->reason);
  fprintf(out, ",\"birth_sec\":%" PRIu64 ",\"birth_usec\":%" PRIu64 ",\"birth_known\":%s,\"token_known\":%s,\"token\":[",
          r->bi.pbi_start_tvsec, r->bi.pbi_start_tvusec, r->birth_known ? "true" : "false",
          r->token_known ? "true" : "false");
  for (int i = 0; i < 8; i++) fprintf(out, "%s%u", i ? "," : "", r->token.val[i]);
  fputc(']', out);
  if (phase) {
    fprintf(out, ",\"phase\":");
    print_json_string(out, phase);
    fprintf(out, ",\"elapsed_ms\":%.3f,\"observed_at_unix_ms\":%" PRIu64,
            (now() - started) * 1000, wall_time_ms());
  }
  fputs("}\n", out);
}

static void print_scan_error(FILE *out, const char *phase, double started) {
  fprintf(out, "{\"error\":\"enumeration\",\"reason\":");
  print_json_string(out, list_error ? list_error : "unknown");
  if (phase) {
    fputs(",\"phase\":", out);
    print_json_string(out, phase);
    fprintf(out, ",\"elapsed_ms\":%.3f,\"observed_at_unix_ms\":%" PRIu64,
            (now() - started) * 1000, wall_time_ms());
  }
  fputs("}\n", out);
}

static int list_pids(pid_t **out, int *count) {
  *out = NULL;
  *count = 0;
  list_error = NULL;
  int estimate = proc_listallpids(NULL, 0);
  if (estimate <= 0) {
    list_error = estimate < 0 ? "count-query" : "empty-count-query";
    return -1;
  }

  size_t capacity = (size_t)estimate + 64;
  if (capacity > PID_LIST_MAX) capacity = PID_LIST_MAX;
  for (int attempt = 0; attempt < PID_LIST_RETRIES; attempt++) {
    if (capacity == 0 || capacity > PID_LIST_MAX || capacity > (size_t)INT_MAX / sizeof(pid_t)) {
      list_error = "capacity-limit";
      return -1;
    }
    pid_t *pids = calloc(capacity, sizeof *pids);
    if (!pids) {
      list_error = "allocation";
      return -1;
    }
    int bytes = (int)(capacity * sizeof *pids);
    int found = proc_listallpids(pids, bytes);
    if (found < 0) {
      free(pids);
      list_error = "list-call";
      return -1;
    }
    if (found == 0) {
      free(pids);
      list_error = "empty-list-call";
      return -1;
    }
    if ((size_t)found < capacity) {
      *out = pids;
      *count = found;
      return 0;
    }
    free(pids);

    int fresh_estimate = proc_listallpids(NULL, 0);
    if (fresh_estimate < 0) {
      list_error = "count-retry";
      return -1;
    }
    size_t grown = capacity > PID_LIST_MAX / 2 ? PID_LIST_MAX : capacity * 2;
    size_t needed = fresh_estimate > 0 ? (size_t)fresh_estimate + 64 : 0;
    capacity = needed > grown ? needed : grown;
  }
  list_error = "truncated-after-retries";
  return -1;
}

static void remember(const row_t *r) {
  for (int i = 0; i < seen_count; i++)
    if (seen[i].pid == r->pid && seen[i].version == r->version) return;
  if (seen_count < MAX_SEEN) {
    seen[seen_count].pid = r->pid;
    seen[seen_count].version = r->version;
    seen[seen_count].token = r->token;
    seen_count++;
  } else {
    seen_overflow = 1;
  }
}

static int seen_alive(void) {
  int alive = 0;
  seen_uncertain = 0;
  for (int i = 0; i < seen_count; i++) {
    struct proc_bsdinfo bi = {0};
    int info = proc_pidinfo(seen[i].pid, PROC_PIDTBSDINFO, 0, &bi, sizeof bi);
    if (info == sizeof bi && bi.pbi_status == SZOMB) continue;

    audit_token_t current = {0};
    const char *reason = "";
    int token_status = read_audit_token(seen[i].pid, &current, &reason);
    if (token_status < 0) continue;
    if (token_status == 0) {
      if (definitely_gone(seen[i].pid)) continue;
      seen_uncertain++;
      fprintf(stderr,
              "{\"pid\":%d,\"pidversion\":%u,\"class\":\"uncertain\",\"reason\":\"seen_identity_unavailable\",\"birth_sec\":0,\"birth_usec\":0,\"birth_known\":false,\"token_known\":true,\"token\":[",
              seen[i].pid, seen[i].version);
      for (int j = 0; j < 8; j++) fprintf(stderr, "%s%u", j ? "," : "", seen[i].token.val[j]);
      fprintf(stderr, "],\"phase\":\"%s\",\"elapsed_ms\":%.3f,\"observed_at_unix_ms\":%" PRIu64 "}\n",
              seen_phase ? seen_phase : "seen_alive", (now() - seen_started) * 1000, wall_time_ms());
      continue;
    }
    if (audit_token_to_pidversion(current) == (int)seen[i].version) alive++;
  }
  return alive;
}

static pass_result_t pass(const char *label, const char *control, int sig, long t0, const char *phase,
                          double started, FILE *sample_rows, FILE *result_rows, int result_members,
                          int result_uncertain) {
  pass_result_t result = {0};
  pid_t *pids = NULL;
  int count = 0;
  if (list_pids(&pids, &count) != 0) {
    result.enumeration_error = 1;
    print_scan_error(sample_rows ? sample_rows : stderr, phase, started);
    return result;
  }

  for (int i = 0; i < count; i++) {
    if (pids[i] <= 1 || pids[i] == getpid()) continue;
    row_t r = classify(pids[i], label, control);
    int in_scope = !r.birth_known || (long)r.bi.pbi_start_tvsec >= t0;
    if (r.cls == UNCERTAIN) {
      if (in_scope) {
        result.uncertain++;
        if (sample_rows) print_row(sample_rows, &r, phase, started);
        if (result_rows && result_uncertain) print_row(result_rows, &r, NULL, started);
      }
      continue;
    }
    if (r.cls != MEMBER) continue;
    result.members++;
    remember(&r);
    if (sample_rows) print_row(sample_rows, &r, phase, started);
    if (result_rows && result_members) print_row(result_rows, &r, NULL, started);

    if (sig == SIGSTOP && r.bi.pbi_status == SSTOP) {
      result.stopped++;
      continue;
    }
    int signal_result = sig ? proc_signal_with_audittoken(&r.token, sig) : 0;
    if (sig && signal_result == 0) {
      result.acted++;
      if (sig == SIGSTOP) result.stopped++;
    } else if (sig && signal_result == ESRCH) {
      result.members--;
    } else if (sig) {
      result.signal_errors++;
      fprintf(sample_rows ? sample_rows : stderr,
              "{\"error\":\"signal\",\"pid\":%d,\"pidversion\":%u,\"signal\":%d,\"phase\":\"%s\",\"elapsed_ms\":%.3f,\"observed_at_unix_ms\":%" PRIu64 "}\n",
              r.pid, r.version, sig, phase ? phase : "unknown", (now() - started) * 1000, wall_time_ms());
    }
  }
  free(pids);
  return result;
}

static int stop(const char *label, const char *control, long t0, double bound) {
  double started = now();
  double deadline = started + bound;
  double reserve = bound < 1.0 ? bound * 0.25 : 1.0;
  double stop_deadline = deadline - reserve;
  int rounds = 0, killed = 0, quiet = 0, total_scan_errors = 0, total_signal_errors = 0;
  int members = 0, final_uncertain = 0, alive = 0, final_enum_error = 0;

  while (now() < stop_deadline && rounds < MAX_STOP_PASSES) {
    pass_result_t p = pass(label, control, SIGSTOP, t0, "sigstop", started, stderr, NULL, 0, 0);
    rounds++;
    total_scan_errors += p.enumeration_error;
    total_signal_errors += p.signal_errors;
    if (p.enumeration_error || p.uncertain || p.signal_errors) {
      quiet = 0;
    } else if (p.members == p.stopped) {
      quiet++;
      if (quiet >= 2) break;
    } else {
      quiet = 0;
    }
  }

  int force_rounds = 0, final_passes = 0;
  pass_result_t final = {0};
  for (;;) {
    quiet = 0;
    while (now() < deadline && force_rounds < MAX_STOP_PASSES) {
      pass_result_t p = pass(label, control, SIGKILL, t0, "sigkill", started, stderr, NULL, 0, 0);
      killed += p.acted;
      total_scan_errors += p.enumeration_error;
      total_signal_errors += p.signal_errors;
      seen_phase = "seen_alive";
      seen_started = started;
      int seen_count_alive = seen_alive();
      if (!p.enumeration_error && !p.uncertain && !p.signal_errors && p.members == 0 &&
          seen_count_alive == 0 && seen_uncertain == 0) {
        quiet++;
        if (quiet >= 3) break;
      } else {
        quiet = 0;
      }
      force_rounds++;
      usleep(20000);
    }

    final = pass(label, control, 0, t0, "final", started, stderr, stdout, 0, 1);
    final_passes++;
    total_scan_errors += final.enumeration_error;
    seen_phase = "seen_alive_final";
    seen_started = started;
    alive = seen_alive();
    int clean = quiet >= 3 && !final.enumeration_error && final.members == 0 && final.uncertain == 0 &&
                alive == 0 && seen_uncertain == 0;
    if (clean || now() >= deadline || force_rounds >= MAX_STOP_PASSES) break;
  }
  members = final.members;
  final_uncertain = final.uncertain;
  final_enum_error = final.enumeration_error;
  int uncertain_total = final_uncertain + seen_uncertain;
  if (uncertain_total == 0 && total_scan_errors > 0) uncertain_total = total_scan_errors;
  int confirmed = quiet >= 3 && !final_enum_error && members == 0 && uncertain_total == 0 && alive == 0 &&
                  seen_uncertain == 0 && !seen_overflow && total_scan_errors == 0 && total_signal_errors == 0 &&
                  timing_errors == 0 && now() <= deadline;
  printf("{\"stop\":\"%s\",\"elapsed_ms\":%.0f,\"stop_rounds\":%d,\"kill_signals\":%d,\"seen\":%d,"
         "\"members_left\":%d,\"seen_alive\":%d,\"uncertain\":%d,\"final_passes\":%d}\n",
         confirmed ? "confirmed_stopped" : "unconfirmed", (now() - started) * 1000, rounds, killed, seen_count,
         members, alive, uncertain_total, final_passes);
  return confirmed ? 0 : 1;
}

static int print_usage(void) {
  fprintf(stderr, "usage: label_scan LABEL CONTROL all|stop T0|PID...\n");
  return 2;
}

int main(int argc, char **argv) {
  if (argc < 4) return print_usage();
  if (strcmp(argv[3], "stop") == 0)
    return stop(argv[1], argv[2], argc > 4 ? atol(argv[4]) : 0, 5.0);
  if (strcmp(argv[3], "all") == 0) {
    pass_result_t result = pass(argv[1], argv[2], 0, 0, NULL, 0.0, NULL, stdout, 1, 1);
    return result.enumeration_error ? 1 : 0;
  }

  for (int i = 3; i < argc; i++) {
    char *end = NULL;
    long value = strtol(argv[i], &end, 10);
    if (!argv[i][0] || !end || *end || value <= 0 || value > INT_MAX) return print_usage();
    row_t r = classify((pid_t)value, argv[1], argv[2]);
    print_row(stdout, &r, NULL, 0.0);
  }
  return 0;
}
