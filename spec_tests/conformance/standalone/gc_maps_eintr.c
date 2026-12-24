/* SPDX-License-Identifier: MIT OR Apache-2.0
 * Linux, from the repository root, with libgc-dev installed:
 * cc -O1 -ffunction-sections -fdata-sections -Wl,--gc-sections -Icompiler-codegen \
 *   spec_tests/conformance/standalone/gc_maps_eintr.c -o "${TMPDIR:?}/maps-test"
 * Only this translation unit supplies the map and observes root publication.
 */
#if defined(__linux__)
#define _GNU_SOURCE
#define NOVA_GC_BOEHM
#define GC_THREADS
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>
#include <gc/gc_mark.h>

static int opens_left, reads_left, interrupt_at, part, closes, pushes;
static int maps_open(const char *path, int flags) {
    if (strcmp(path, "/proc/self/maps") || flags != O_RDONLY) return -1;
    if (opens_left > 0) {
        --opens_left;
        errno = EINTR;
        return -1;
    }
    return 42;
}

static ssize_t maps_read(int fd, void *buf, size_t size) {
    static const char *parts[] = { "1000-1100 r--p\n20", "00-3000 rw-p\n" };
    if (part == interrupt_at && reads_left > 0) {
        --reads_left;
        errno = EINTR;
        return -1;
    }
    if (fd != 42 || part == 2) return 0;
    const char *chunk = parts[part++];
    if (strlen(chunk) > size) return 0;
    memcpy(buf, chunk, strlen(chunk));
    return (ssize_t)strlen(chunk);
}

static int maps_close(int fd) {
    if (fd == 42) ++closes;
    return 0;
}

static void observe_range(void *lo, void *hi) {
    pushes += (uintptr_t)lo == 0x2000 && (uintptr_t)hi == 0x3000 ? 1 : -1;
}

#define open maps_open
#define read maps_read
#define close maps_close
#define GC_push_all observe_range
#include "nova_rt/fiber_arena.c"
#undef GC_push_all
#undef close
#undef read
#undef open

int main(void) {
    _nova_main_stack_probe = (char *)(uintptr_t)0x2456;
    for (int i = 0; i < 5; ++i) {
        opens_left = i == 1 ? 2 : 0;
        reads_left = i == 2 ? 2 : i >= 3 ? i - 2 : 0;
        interrupt_at = i >= 3 ? 1 : 0;
        part = closes = pushes = 0;
        _nova_push_main_stack_vma();
        if (part != 2 || closes != 1 || pushes != 1) return i + 1;
    }
    return 0;
}
#endif
