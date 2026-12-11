/* SPDX-License-Identifier: Apache-2.0
 * Static, non-privileged entry point for the Ubuntu-managed Symul package.
 * The package manager alone owns application binaries and the AppArmor policy.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#ifndef SYMUL_MANAGED_COMMIT
#error "Set SYMUL_MANAGED_COMMIT to the exact 40-digit source commit"
#endif
_Static_assert(sizeof(SYMUL_MANAGED_COMMIT) == 41, "Expected full commit");

#define COHORT "/usr/lib/symul/versions/" SYMUL_MANAGED_COMMIT
#define BROWSER COHORT "/symul"
#define CEF COHORT "/cef"
#define CEF_LIB CEF "/libcef.so"
#define MANAGED_ENTRY "/usr/bin/symul-managed"

static const char *const inherited[] = {
    "HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR", "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS", "LANG", "LANGUAGE", "LC_ALL", "LC_CTYPE",
    "LC_MESSAGES", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE",
};

static int fail(const char *message) {
    fprintf(stderr, "Symul: %s\n", message);
    return 1;
}

static int trusted(const char *path, int is_directory) {
    struct stat sb;
    if (lstat(path, &sb) || sb.st_uid != 0 || sb.st_gid != 0 ||
        (sb.st_mode & (S_IWGRP | S_IWOTH | S_ISUID | S_ISGID))) {
        return 0;
    }
    return is_directory ? S_ISDIR(sb.st_mode) : S_ISREG(sb.st_mode);
}

static int trusted_install(void) {
    const char *const directories[] = {
        "/", "/usr", "/usr/bin", "/usr/lib", "/usr/lib/symul",
        "/usr/lib/symul/versions", COHORT, CEF, CEF "/locales",
    };
    for (size_t i = 0; i < sizeof(directories) / sizeof(directories[0]); ++i) {
        if (!trusted(directories[i], 1)) {
            return 0;
        }
    }
    return trusted(MANAGED_ENTRY, 0) && trusted(BROWSER, 0) &&
        trusted(CEF_LIB, 0) && trusted(CEF "/resources.pak", 0);
}

static int user_directory(const char *path, uid_t uid, int create, int exact_private) {
    struct stat sb;
    if (create && mkdir(path, 0700) && errno != EEXIST) {
        return 0;
    }
    if (lstat(path, &sb) || !S_ISDIR(sb.st_mode) || sb.st_uid != uid) {
        return 0;
    }
    return exact_private ? (sb.st_mode & 07777) == 0700
                         : !(sb.st_mode & (S_IWGRP | S_IWOTH));
}

static int join(char out[PATH_MAX], const char *left, const char *tail) {
    int len = snprintf(out, PATH_MAX, "%s/%s", left, tail);
    return len > 0 && len < PATH_MAX;
}

static int user_profile(char profile[PATH_MAX], uid_t uid) {
    const char *data_home = getenv("XDG_DATA_HOME");
    char local[PATH_MAX], user_data[PATH_MAX], root[PATH_MAX];
    if (!data_home || data_home[0] != '/') {
        const char *home = getenv("HOME");
        if (!home || home[0] != '/' || !user_directory(home, uid, 0, 0) ||
            !join(local, home, ".local") || !user_directory(local, uid, 1, 0) ||
            !join(user_data, local, "share") || !user_directory(user_data, uid, 1, 0)) {
            return 0;
        }
        data_home = user_data;
    } else if (!user_directory(data_home, uid, 1, 0)) {
        return 0;
    }
    return join(root, data_home, "symul-ubuntu-managed") &&
        user_directory(root, uid, 1, 1) && join(profile, root, "profile") &&
        user_directory(profile, uid, 1, 1);
}

static int prepare_environment(const char *profile) {
    char *value[sizeof(inherited) / sizeof(inherited[0])] = {0};
    size_t count = sizeof(value) / sizeof(value[0]);
    int success = 0;
    for (size_t i = 0; i < count; ++i) {
        const char *source = getenv(inherited[i]);
        if (source && !(value[i] = strdup(source))) {
            goto done;
        }
    }
    if (clearenv()) {
        goto done;
    }
    for (size_t i = 0; i < count; ++i) {
        if (value[i] && setenv(inherited[i], value[i], 1)) {
            goto done;
        }
    }
    success = !setenv("PATH", "/usr/bin:/bin", 1) &&
        !setenv("SYMUL_PROFILE_DIR", profile, 1) &&
        !setenv("SYMUL_CEF_RESOURCES", CEF, 1) &&
        !setenv("LD_LIBRARY_PATH", CEF, 1) &&
        !setenv("LD_PRELOAD", CEF_LIB, 1);
done:
    for (size_t i = 0; i < count; ++i) {
        free(value[i]);
    }
    return success;
}

int main(int argc, char **argv) {
    (void)argv;
    uid_t uid = getuid();
    char profile[PATH_MAX];
    if (argc != 1 || !uid || geteuid() != uid || getgid() != getegid()) {
        return fail("Open the packaged browser from your normal user session without arguments.");
    }
    if (strspn(SYMUL_MANAGED_COMMIT, "0123456789abcdef") != 40 || !trusted_install()) {
        return fail("The managed browser files could not be verified. Reinstall the Ubuntu package.");
    }
    umask(077);
    if (!user_profile(profile, uid)) {
        return fail("Could not open a private Symul profile owned by this user.");
    }
    if (!prepare_environment(profile)) {
        return fail("Could not prepare the browser session.");
    }
    char program[] = BROWSER;
    char *child[] = {program, NULL};
    execv(BROWSER, child);
    return fail("Could not open the installed Symul browser.");
}
