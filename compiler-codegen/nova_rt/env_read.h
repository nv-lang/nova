// SPDX-License-Identifier: MIT OR Apache-2.0
#ifndef NOVA_ENV_READ_H
#define NOVA_ENV_READ_H
#include <stdlib.h>

/* Internal runtime settings can be read before GC startup. Keep the CRT
 * snapshot alive until the consumer finishes parsing, including diagnostics.
 * On POSIX the process owns the string returned by getenv. */
static inline const char* nova_env_read(const char* key) {
#if defined(_WIN32) && defined(_MSC_VER)
    char* value = NULL;
    if (_dupenv_s(&value, NULL, key) != 0) return NULL;
    return value;
#else
    return getenv(key);
#endif
}

static inline void nova_env_release(const char* value) {
#if defined(_WIN32) && defined(_MSC_VER)
    free((void*)value);
#else
    (void)value;
#endif
}

static inline int nova_env_present(const char* key) {
    const char* value = nova_env_read(key);
    int present = value != NULL;
    nova_env_release(value);
    return present;
}

static inline char nova_env_first(const char* key) {
    const char* value = nova_env_read(key);
    char first = value ? value[0] : 0;
    nova_env_release(value);
    return first;
}
#endif
