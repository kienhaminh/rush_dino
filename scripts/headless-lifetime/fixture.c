#include "fixture.h"

static int signal_mode(const char *token_csv, const char *signal_text)
{
    audit_token_t token;
    uint64_t signal_number;
    if (parse_token(token_csv, &token) != 0 ||
        parse_decimal(signal_text, strlen(signal_text), INT_MAX, &signal_number) != 0 ||
        signal_number == 0 || signal_number >= NSIG) {
        fprintf(stderr, "fixture: expected eight unsigned token fields and a signal in [1,%d)\n",
                NSIG);
        return 2;
    }
    errno = 0;
    int result = proc_signal_with_audittoken(&token, (int)signal_number);
    int call_error = result == 0 ? 0 : errno;
    int written = dprintf(STDOUT_FILENO,
                          "{\"kind\":\"signal\",\"pid\":%u,\"signum\":%" PRIu64
                          ",\"rc\":%d,\"errno\":%d}\n",
                          token.val[5], signal_number, result, call_error);
    if (written < 0) {
        return fail("write signal result", errno);
    }
    return result == 0 ? 0 : 1;
}

static int observe_mode(const char *token_csv)
{
    audit_token_t token;
    if (parse_token(token_csv, &token) != 0) return 2;
    char path[PROC_PIDPATHINFO_MAXSIZE];
    errno = 0;
    int count = proc_pidpath_audittoken(&token, path, sizeof(path));
    int error = count > 0 ? 0 : errno;
    printf("{\"kind\":\"observe\",\"rc\":%d,\"errno\":%d}\n", count, error);
    return count > 0 ? 0 : 1;
}

int main(int argc, char **argv)
{
    alarm(FIXTURE_BACKSTOP_SECONDS);
    if (argc == 2 && strcmp(argv[1], "groups") == 0) {
        return groups_mode();
    }
    if (argc == 3 && strcmp(argv[1], "identity") == 0) {
        return identity_mode(argv[2]);
    }
    if (argc == 4 && strcmp(argv[1], "job") == 0) {
        return job_mode(argv[2], argv[3]);
    }
    if (argc == 3 && strcmp(argv[1], "observe") == 0) {
        return observe_mode(argv[2]);
    }
    if (argc == 4 && strcmp(argv[1], "signal") == 0) {
        return signal_mode(argv[2], argv[3]);
    }
    if (argc == 5 && strcmp(argv[1], "--job-child") == 0) {
        uint64_t deadline;
        if (parse_decimal(argv[4], strlen(argv[4]), UINT64_MAX, &deadline) != 0) {
            fprintf(stderr, "fixture: invalid internal deadline\n");
            return 2;
        }
        return job_child(argv[2], argv[3], deadline);
    }
    fprintf(stderr,
            "usage: fixture groups | identity METHOD | job DIR MODE | signal TOKEN_CSV SIGNUM | observe TOKEN_CSV\n");
    return 2;
}

