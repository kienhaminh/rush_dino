#include <CoreFoundation/CoreFoundation.h>
#include <Security/Security.h>
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc.h>
#include <sys/proc_info.h>

static const char *const service_name = "org.rushdino.h02.synthetic";
static const char *const account_name = "synthetic-only";
static const char *const password = "h02-temporary-keychain-password";
static const char *const secret = "H02_SYNTHETIC_CREDENTIAL_DO_NOT_USE";

static CFStringRef cf_string(const char *value) {
    return CFStringCreateWithCString(kCFAllocatorDefault, value, kCFStringEncodingUTF8);
}

static int seed_keychain(const char *path) {
    SecKeychainRef keychain = NULL;
    OSStatus status = SecKeychainCreate(path, (UInt32)strlen(password), password, false, NULL, &keychain);
    if (status != errSecSuccess) {
        fprintf(stderr, "keychain_create_status=%d\n", (int)status);
        return 2;
    }

    CFMutableDictionaryRef query = CFDictionaryCreateMutable(
        kCFAllocatorDefault, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFStringRef service = cf_string(service_name);
    CFStringRef account = cf_string(account_name);
    CFDataRef value = CFDataCreate(kCFAllocatorDefault, (const UInt8 *)secret, (CFIndex)strlen(secret));
    CFDictionarySetValue(query, kSecClass, kSecClassGenericPassword);
    CFDictionarySetValue(query, kSecAttrService, service);
    CFDictionarySetValue(query, kSecAttrAccount, account);
    CFDictionarySetValue(query, kSecValueData, value);
    CFDictionarySetValue(query, kSecUseKeychain, keychain);
    status = SecItemAdd(query, NULL);
    fprintf(stderr, "keychain_seed_status=%d\n", (int)status);

    CFRelease(value);
    CFRelease(account);
    CFRelease(service);
    CFRelease(query);
    CFRelease(keychain);
    return status == errSecSuccess ? 0 : 3;
}

static int read_keychain(const char *path) {
    SecKeychainSetUserInteractionAllowed(false);
    SecKeychainRef keychain = NULL;
    OSStatus status = SecKeychainOpen(path, &keychain);
    if (status != errSecSuccess) {
        printf("credential_api=denied phase=open status=%d\n", (int)status);
        return 10;
    }

    CFMutableDictionaryRef query = CFDictionaryCreateMutable(
        kCFAllocatorDefault, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFStringRef service = cf_string(service_name);
    CFStringRef account = cf_string(account_name);
    const void *keychain_values[] = { keychain };
    CFArrayRef keychains = CFArrayCreate(kCFAllocatorDefault, keychain_values, 1, &kCFTypeArrayCallBacks);
    CFDictionarySetValue(query, kSecClass, kSecClassGenericPassword);
    CFDictionarySetValue(query, kSecAttrService, service);
    CFDictionarySetValue(query, kSecAttrAccount, account);
    CFDictionarySetValue(query, kSecReturnData, kCFBooleanTrue);
    CFDictionarySetValue(query, kSecMatchSearchList, keychains);
    CFDictionarySetValue(query, kSecUseAuthenticationUI, kSecUseAuthenticationUIFail);

    CFTypeRef result = NULL;
    status = SecItemCopyMatching(query, &result);
    int found = 0;
    if (status == errSecSuccess && result && CFGetTypeID(result) == CFDataGetTypeID()) {
        CFDataRef data = (CFDataRef)result;
        found = CFDataGetLength(data) == (CFIndex)strlen(secret)
            && memcmp(CFDataGetBytePtr(data), secret, strlen(secret)) == 0;
    }

    if (result) CFRelease(result);
    CFRelease(keychains);
    CFRelease(account);
    CFRelease(service);
    CFRelease(query);
    CFRelease(keychain);
    if (found) {
        printf("credential_api=accessible\n");
        return 0;
    }
    printf("credential_api=denied phase=query status=%d\n", (int)status);
    return 10;
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "identity-self") == 0) {
        struct proc_bsdinfo info;
        int count = proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &info, sizeof(info));
        if (count != sizeof(info)) return 70;
        printf("{\"pid\":%u,\"pgid\":%u,\"status\":%u,\"start_sec\":%llu,\"start_usec\":%llu}\n",
               info.pbi_pid, info.pbi_pgid, info.pbi_status,
               (unsigned long long)info.pbi_start_tvsec,
               (unsigned long long)info.pbi_start_tvusec);
        return 0;
    }
    if (argc == 3 && strcmp(argv[1], "identity") == 0) {
        pid_t pid = (pid_t)strtol(argv[2], NULL, 10);
        struct proc_bsdinfo info;
        int count = proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, sizeof(info));
        if (count != sizeof(info)) return 71;
        printf("{\"pid\":%u,\"pgid\":%u,\"status\":%u,\"start_sec\":%llu,\"start_usec\":%llu}\n",
               info.pbi_pid, info.pbi_pgid, info.pbi_status,
               (unsigned long long)info.pbi_start_tvsec,
               (unsigned long long)info.pbi_start_tvusec);
        return 0;
    }
    if (argc != 3) {
        fprintf(stderr, "usage: keychain_probe seed|read|delete KEYCHAIN_PATH | identity PID\n");
        return 64;
    }
    if (strcmp(argv[1], "delete") == 0) {
        SecKeychainRef keychain = NULL;
        OSStatus status = SecKeychainOpen(argv[2], &keychain);
        if (status == errSecSuccess) {
            status = SecKeychainDelete(keychain);
            CFRelease(keychain);
        }
        fprintf(stderr, "keychain_delete_status=%d\n", (int)status);
        return status == errSecSuccess ? 0 : 4;
    }
    if (strcmp(argv[1], "seed") == 0) return seed_keychain(argv[2]);
    if (strcmp(argv[1], "read") == 0) return read_keychain(argv[2]);
    fprintf(stderr, "unknown mode\n");
    return 64;
}
