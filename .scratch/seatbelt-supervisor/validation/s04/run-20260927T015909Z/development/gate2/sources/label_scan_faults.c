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

static int fake_pidinfo_result;
static int fake_uncertain_fill;
static uint64_t fake_uniqueids[2];
static int fake_uniqueid_calls;
static int fake_pid_label_check = 1;
static int fake_pid_control_check = 1;
static int fake_pid_checks;
static struct proc_bsdinfo fake_bsdinfo;
static int fake_list_query_result = 1;
static int fake_list_fill_mode;
static int fake_list_fill_calls;
static int fake_list_query_calls;
static int fake_calloc_failure;
static int fake_task_result = KERN_SUCCESS;
static int fake_task_info_result = KERN_SUCCESS;
static int fake_task_info_count = TASK_AUDIT_TOKEN_COUNT;
static audit_token_t fake_token;
static int fake_label_check;
static int fake_control_check = 1;
static int fake_signal_calls;
static int fake_signal_result;
static int fake_last_signal;
static audit_token_t fake_last_signal_token;
static int fake_kill_result;
static int fake_kill_errno;
static int fake_sysctl_result = -1;
static int fake_sysctl_errno = EPERM;
static struct kinfo_proc fake_kinfo;
static double fake_time;
static int fake_clock_calls;
static int fake_uid = 501;
static int fake_pid = 999;

static int fault_proc_pidinfo(int pid, int flavor, uint64_t arg, void *buffer, int size) {
  (void)pid;
  (void)arg;
  if (flavor == 17) {
    uint64_t id = fake_uniqueids[fake_uniqueid_calls < 2 ? fake_uniqueid_calls : 1];
    fake_uniqueid_calls++;
    if (!id || size < 56) return 0;
    memset(buffer, 0, 56);
    memcpy((char *)buffer + 16, &id, sizeof id);
    return 56;
  }
  if (fake_uncertain_fill && fake_list_fill_calls == fake_uncertain_fill) return 0;
  if (fake_pidinfo_result == (int)sizeof fake_bsdinfo && size >= (int)sizeof fake_bsdinfo)
    memcpy(buffer, &fake_bsdinfo, sizeof fake_bsdinfo);
  return fake_pidinfo_result;
}

static int fault_proc_listallpids(void *buffer, int size) {
  if (buffer == NULL) {
    fake_list_query_calls++;
    return fake_list_query_result;
  }
  fake_list_fill_calls++;
  if (fake_list_fill_mode == 2 || (fake_list_fill_mode == 1 && fake_list_fill_calls == 1))
    return size / (int)sizeof(pid_t);
  if (size >= (int)sizeof(pid_t)) {
    ((pid_t *)buffer)[0] = 42;
    return 1;
  }
  return -1;
}

static int fault_proc_name(int pid, void *buffer, uint32_t size) {
  (void)pid;
  const char name[] = "bad\"\\\nname";
  if (size) snprintf(buffer, size, "%s", name);
  return (int)strlen(name);
}

static int fault_task_name_for_pid(mach_port_name_t target, int pid, mach_port_name_t *task) {
  (void)target;
  (void)pid;
  if (fake_task_result == KERN_SUCCESS) *task = 77;
  else *task = MACH_PORT_NULL;
  return fake_task_result;
}

static kern_return_t fault_task_info(task_name_t task, task_flavor_t flavor, task_info_t out,
                                     mach_msg_type_number_t *count) {
  (void)task;
  (void)flavor;
  if (fake_task_info_result == KERN_SUCCESS) {
    memcpy(out, &fake_token, sizeof fake_token);
    *count = (mach_msg_type_number_t)fake_task_info_count;
  }
  return fake_task_info_result;
}

static kern_return_t fault_mach_port_deallocate(ipc_space_t task, mach_port_name_t name) {
  (void)task;
  (void)name;
  return KERN_SUCCESS;
}

static int fault_sandbox_check(audit_token_t token, const char *operation, int filter, ...) {
  (void)token;
  (void)operation;
  (void)filter;
  static int checks;
  return checks++ % 2 == 0 ? fake_label_check : fake_control_check;
}

static int fault_sandbox_check_pid(pid_t pid, const char *operation, int filter, ...) {
  (void)pid;
  (void)operation;
  (void)filter;
  return fake_pid_checks++ % 2 == 0 ? fake_pid_label_check : fake_pid_control_check;
}

static int fault_proc_signal_with_audittoken(audit_token_t *token, int sig) {
  fake_signal_calls++;
  fake_last_signal = sig;
  fake_last_signal_token = *token;
  return fake_signal_result;
}

static int fault_kill(pid_t pid, int sig) {
  (void)pid;
  (void)sig;
  errno = fake_kill_errno;
  return fake_kill_result;
}

static int fault_sysctl(int *mib, u_int n, void *old, size_t *oldlen, void *newp, size_t newlen) {
  (void)mib;
  (void)n;
  (void)newp;
  (void)newlen;
  errno = fake_sysctl_errno;
  if (fake_sysctl_result == 0 && old && oldlen && *oldlen >= sizeof(struct kinfo_proc)) {
    memcpy(old, &fake_kinfo, sizeof fake_kinfo);
    *oldlen = sizeof fake_kinfo;
  }
  return fake_sysctl_result;
}

static int fault_clock_gettime(clockid_t id, struct timespec *ts) {
  (void)id;
  fake_clock_calls++;
  fake_time += 0.25;
  ts->tv_sec = (time_t)fake_time;
  ts->tv_nsec = (long)((fake_time - ts->tv_sec) * 1000000000.0);
  return 0;
}

static int fault_usleep(useconds_t usec) {
  fake_time += (double)usec / 1000000.0;
  return 0;
}

static uid_t fault_getuid(void) { return (uid_t)fake_uid; }
static pid_t fault_getpid(void) { return (pid_t)fake_pid; }

static void *fault_calloc(size_t count, size_t size) {
  if (fake_calloc_failure) return NULL;
  return calloc(count, size);
}

#define proc_pidinfo fault_proc_pidinfo
#define proc_listallpids fault_proc_listallpids
#define proc_name fault_proc_name
#define task_name_for_pid fault_task_name_for_pid
#define task_info fault_task_info
#define mach_port_deallocate fault_mach_port_deallocate
#define sandbox_check_by_audit_token fault_sandbox_check
#define sandbox_check fault_sandbox_check_pid
#define proc_signal_with_audittoken fault_proc_signal_with_audittoken
#define kill fault_kill
#define sysctl fault_sysctl
#define clock_gettime fault_clock_gettime
#define usleep fault_usleep
#define getuid fault_getuid
#define getpid fault_getpid
#define calloc fault_calloc
#define main label_scan_main
#include "label_scan.c"
#undef main

typedef struct {
  int status;
  char out[32768];
  char err[32768];
} captured_t;

static void read_file(FILE *file, char *buffer, size_t size) {
  rewind(file);
  size_t n = fread(buffer, 1, size - 1, file);
  buffer[n] = '\0';
}

static captured_t invoke(int argc, char **argv) {
  captured_t result = {0};
  fflush(stdout);
  fflush(stderr);
  int saved_out = dup(STDOUT_FILENO);
  int saved_err = dup(STDERR_FILENO);
  FILE *out = tmpfile();
  FILE *err = tmpfile();
  if (saved_out < 0 || saved_err < 0 || !out || !err || dup2(fileno(out), STDOUT_FILENO) < 0 ||
      dup2(fileno(err), STDERR_FILENO) < 0)
    abort();
  result.status = label_scan_main(argc, argv);
  fflush(stdout);
  fflush(stderr);
  read_file(out, result.out, sizeof result.out);
  read_file(err, result.err, sizeof result.err);
  dup2(saved_out, STDOUT_FILENO);
  dup2(saved_err, STDERR_FILENO);
  close(saved_out);
  close(saved_err);
  fclose(out);
  fclose(err);
  return result;
}

static void set_token(pid_t pid, uint32_t version) {
  memset(&fake_token, 0, sizeof fake_token);
  fake_token.val[5] = (uint32_t)pid;
  fake_token.val[7] = version;
}

static void reset_fakes(void) {
  fake_pidinfo_result = (int)sizeof fake_bsdinfo;
  memset(&fake_bsdinfo, 0, sizeof fake_bsdinfo);
  fake_bsdinfo.pbi_pid = 42;
  fake_bsdinfo.pbi_uid = 501;
  fake_bsdinfo.pbi_ruid = 501;
  fake_bsdinfo.pbi_status = SRUN;
  fake_bsdinfo.pbi_start_tvsec = 123;
  fake_bsdinfo.pbi_start_tvusec = 456;
  fake_list_query_result = 1;
  fake_list_fill_mode = 0;
  fake_uncertain_fill = 0;
  fake_uniqueids[0] = fake_uniqueids[1] = 0;
  fake_uniqueid_calls = 0;
  fake_pid_label_check = fake_pid_control_check = 1;
  fake_pid_checks = 0;
  fake_list_fill_calls = fake_list_query_calls = 0;
  fake_calloc_failure = 0;
  fake_task_result = KERN_SUCCESS;
  fake_task_info_result = KERN_SUCCESS;
  fake_task_info_count = TASK_AUDIT_TOKEN_COUNT;
  set_token(42, 77);
  fake_label_check = 0;
  fake_control_check = 1;
  fake_signal_calls = 0;
  fake_signal_result = 0;
  fake_last_signal = 0;
  memset(&fake_last_signal_token, 0, sizeof fake_last_signal_token);
  fake_kill_result = 0;
  fake_kill_errno = 0;
  fake_sysctl_result = -1;
  fake_sysctl_errno = EPERM;
  memset(&fake_kinfo, 0, sizeof fake_kinfo);
  fake_kinfo.kp_proc.p_stat = SZOMB;
  fake_time = 0.0;
  fake_clock_calls = 0;
  fake_uid = 501;
  seen_count = 0;
  seen_overflow = 0;
  seen_uncertain = 0;
}

static void require(int ok, const char *message) {
  if (!ok) {
    fprintf(stderr, "FAIL: %s\n", message);
    exit(1);
  }
}

int main(void) {
  reset_fakes();
  fake_pidinfo_result = 0;
  char *stop_unknown[] = {"label_scan", "label", "control", "stop", "100"};
  captured_t unknown = invoke(5, stop_unknown);
  require(unknown.status != 0, "unknown birth time cannot confirm stop");
  require(strstr(unknown.out, "\"uncertain\":1") != NULL, "unknown birth time is counted uncertain");
  require(strstr(unknown.err, "\"phase\":\"sigstop\"") != NULL, "stop emits raw phase samples");

  reset_fakes();
  fake_pidinfo_result = 0;
  fake_sysctl_result = 0;
  fake_kinfo.kp_proc.p_pid = 42;
  fake_kinfo.kp_proc.p_stat = SRUN;
  fake_kinfo.kp_proc.p_starttime.tv_sec = 50;
  captured_t old_root = invoke(5, stop_unknown);
  require(strstr(old_root.out, "\"uncertain\":0") != NULL, "other-uid process from sysctl is not uncertain");

  reset_fakes();
  fake_pidinfo_result = 0;
  fake_sysctl_result = 0;
  fake_kinfo.kp_proc.p_pid = 42;
  fake_kinfo.kp_proc.p_stat = SRUN;
  fake_kinfo.kp_proc.p_starttime.tv_sec = 200;
  fake_kinfo.kp_eproc.e_ucred.cr_uid = 0;
  fake_kinfo.kp_eproc.e_pcred.p_ruid = (uid_t)fake_uid;
  fake_task_result = KERN_FAILURE;
  row_t late_setuid = classify(42, "label", "control");
  require(late_setuid.cls == UNCERTAIN && late_setuid.bi.pbi_start_tvsec == 200,
          "sysctl metadata keeps setuid with current real uid uncertain and exposes birth time");

  reset_fakes();
  fake_pidinfo_result = 0;
  fake_sysctl_result = 0;
  fake_kinfo.kp_proc.p_pid = 43;
  fake_kinfo.kp_proc.p_stat = SRUN;
  row_t mismatched = classify(42, "label", "control");
  require(mismatched.cls == UNCERTAIN && !mismatched.birth_known, "sysctl pid mismatch is not metadata");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = 0;
  fake_uncertain_fill = 6;
  captured_t transient = invoke(5, stop_unknown);
  require(transient.status == 0 && strstr(transient.out, "\"final_passes\":2") != NULL,
          "uncertain row in the final pass is rescanned within the deadline");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = 0;
  fake_pidinfo_result = 0;
  captured_t persistent = invoke(5, stop_unknown);
  require(persistent.status != 0 && strstr(persistent.out, "\"stop\":\"unconfirmed\"") != NULL,
          "persistent uncertain row still blocks confirmation at the deadline");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = (uid_t)fake_uid;
  fake_task_result = KERN_FAILURE;
  row_t setuid_row = classify(42, "label", "control");
  require(setuid_row.cls == UNCERTAIN, "setuid row without pid identity remains uncertain");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = (uid_t)fake_uid;
  fake_task_result = KERN_FAILURE;
  fake_uniqueids[0] = fake_uniqueids[1] = 900;
  row_t pid_foreign = classify(42, "label", "control");
  require(pid_foreign.cls == FOREIGN && strcmp(pid_foreign.reason, "pid-label-denied") == 0,
          "stable pid identity with label denied is foreign");
  captured_t live_setuid = invoke(5, stop_unknown);
  require(live_setuid.status == 0 && fake_signal_calls == 0, "live outside setuid row does not block stop");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = (uid_t)fake_uid;
  fake_task_result = KERN_FAILURE;
  fake_uniqueids[0] = 900;
  fake_uniqueids[1] = 901;
  row_t reused_pid = classify(42, "label", "control");
  require(reused_pid.cls == UNCERTAIN && strcmp(reused_pid.reason, "pid-identity-changed") == 0,
          "pid reuse across the sandbox checks is not classified");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = (uid_t)fake_uid;
  fake_task_result = KERN_FAILURE;
  fake_uniqueids[0] = 900;
  fake_kill_result = -1;
  fake_kill_errno = ESRCH;
  row_t exited_pid = classify(42, "label", "control");
  require(exited_pid.cls == GONE, "exit during the sandbox checks is gone, not foreign");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = (uid_t)fake_uid;
  fake_task_result = KERN_FAILURE;
  fake_uniqueids[0] = fake_uniqueids[1] = 900;
  fake_pid_label_check = 0;
  row_t unsignalable = classify(42, "label", "control");
  require(unsignalable.cls == UNCERTAIN && strcmp(unsignalable.reason, "pid-label-allowed-unsignalable") == 0,
          "pid-only member stays uncertain");
  fake_uniqueid_calls = 0;
  fake_pid_checks = 0;
  captured_t blocked = invoke(5, stop_unknown);
  require(blocked.status != 0 && fake_signal_calls == 0, "pid-only member blocks confirmation and is never signalled");

  reset_fakes();
  fake_bsdinfo.pbi_uid = 0;
  fake_bsdinfo.pbi_ruid = (uid_t)fake_uid;
  fake_task_result = KERN_FAILURE;
  fake_uniqueids[0] = fake_uniqueids[1] = 900;
  fake_pid_label_check = 7;
  row_t bad_check = classify(42, "label", "control");
  require(bad_check.cls == UNCERTAIN, "unexpected pid sandbox_check result is uncertain");

  reset_fakes();
  row_t remembered = {.pid = 42, .cls = MEMBER, .version = 77, .token = fake_token};
  remember(&remembered);
  set_token(42, 88);
  fake_label_check = 1;
  fake_control_check = 1;
  char *stop_reused[] = {"label_scan", "label", "control", "stop", "100"};
  captured_t reused = invoke(5, stop_reused);
  require(reused.status == 0, "reused pid is not considered the old live member");
  require(fake_signal_calls == 0, "reused pid is not signalled as the old member");
  require(strstr(reused.out, "\"seen_alive\":0") != NULL, "seen identity compares pidversion");

  reset_fakes();
  remembered = (row_t){.pid = 42, .cls = MEMBER, .version = 77, .token = fake_token};
  remember(&remembered);
  fake_task_result = KERN_FAILURE;
  require(seen_alive() == 0 && seen_uncertain == 1, "missing identity API is uncertain");

  reset_fakes();
  fake_list_fill_mode = 1;
  char *all[] = {"label_scan", "label", "control", "all"};
  captured_t retried = invoke(4, all);
  require(retried.status == 0 && fake_list_fill_calls >= 2, "truncated enumeration retries capacity");

  reset_fakes();
  fake_list_query_result = -1;
  captured_t list_error = invoke(4, all);
  require(list_error.status != 0, "all returns nonzero on enumeration failure");

  reset_fakes();
  fake_calloc_failure = 1;
  captured_t allocation_error = invoke(4, all);
  require(allocation_error.status != 0, "allocation failure is an enumeration failure");

  reset_fakes();
  fake_list_fill_mode = 2;
  captured_t permanent_truncation = invoke(4, all);
  require(permanent_truncation.status != 0 && fake_list_fill_calls <= 8,
          "enumeration retries are bounded and truncation is an error");

  reset_fakes();
  fake_label_check = 0;
  fake_control_check = 1;
  char *explicit_pid[] = {"label_scan", "label", "control", "42"};
  captured_t row = invoke(4, explicit_pid);
  require(row.status == 0, "explicit pid scan succeeds");
  require(strstr(row.out, "\"token\":[0,0,0,0,0,42,0,77]") != NULL,
          "row exposes the captured audit token");
  require(strstr(row.out, "\"birth_sec\":123,\"birth_usec\":456") != NULL,
          "row exposes its birth timestamp");
  require(strstr(row.out, "\"name\":\"bad\\\"\\\\\\nname\"") != NULL,
          "process name is escaped as valid JSON");

  reset_fakes();
  fake_signal_result = ESRCH;
  pass_result_t vanished = pass("label", "control", SIGKILL, 100, "sigkill", 0.0, NULL, NULL, 0, 0);
  require(vanished.signal_errors == 0 && vanished.members == 0,
          "member that exits before its signal is gone, not a signal error");

  reset_fakes();
  fake_signal_result = EPERM;
  pass_result_t denied = pass("label", "control", SIGKILL, 100, "sigkill", 0.0, NULL, NULL, 0, 0);
  require(denied.signal_errors == 1, "other signal failures still block confirmation");

  puts("label_scan_faults: PASS");
  return 0;
}
