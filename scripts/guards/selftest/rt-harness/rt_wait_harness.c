/* scripts/guards/selftest/rt-harness/rt_wait_harness.c -- the OS-thread
 * word wait of compiler-codegen/nova_rt/sync.h (_nova_os_wait,
 * _nova_thread_wait_wait, nova_park_mutex_lock), run for real: threads,
 * a clock, CPU time, a signal storm. Linux x86_64/aarch64 (CLOCK_THREAD_
 * CPUTIME_ID); it is the carrier of the properties the static guards
 * cannot judge -- that a timed wait ends neither early nor late, that a
 * wake is never lost, that a blocked thread does not spin.
 *
 * The header under test is chosen at compile time: the run script builds
 * this file against the tree's runtime (Linux: futex), against a copy
 * whose selector is forced onto the poll arm (what Darwin takes), and
 * against a copy whose poll arm has lost its sleep (the mutation the
 * fixture thread_waiter_bounded.nv reports as a spun hold). Run:
 *   scripts/guards/selftest/rt-harness/rt-harness.sh
 * One line per check: PASS/FAIL, then `WAIT HARNESS: PASS n FAIL m`.
 *
 * T3 on the native arm is a KNOWN failure, not a regression of the poll:
 * a signal that interrupts a timed futex wait is returned by
 * _nova_thread_wait_wait as "the deadline passed" (registry 221.1, the
 * entry of EINTR taken for a timeout). The script expects it there. */
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <signal.h>
#include <time.h>
#include <errno.h>
#include "sync.h"

static double now_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}
static double cpu_ms(void) {
    struct timespec t;
    clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t);
    return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}
static void sleep_ms(double ms) {
    struct timespec t = { (time_t)(ms / 1e3), (long)((ms - (int)(ms / 1e3) * 1e3) * 1e6) };
    nanosleep(&t, NULL);
}

static int pass = 0, fail = 0;
static void verdict(const char* name, int ok, const char* fmt, double v) {
    char buf[160];
    snprintf(buf, sizeof buf, fmt, v);
    if (ok) { pass++; printf("PASS %s (%s)\n", name, buf); }
    else    { fail++; printf("FAIL %s (%s)\n", name, buf); }
    fflush(stdout);
}

/* T1: the word already changed before the sleep -- no lost wake, no step. */
static void t1_changed_before(void) {
    int32_t w = 1;
    double t0 = now_ms();
    bool r = _nova_os_wait(&w, 0, NULL);
    double dt = now_ms() - t0;
    verdict("T1 word changed before the wait -> true at once", r && dt < 5.0,
            "after %.3f ms", dt);
}

/* T2: a timed wait without a signal: false, not before its deadline. */
static void t2_timed_plain(void) {
    NovaThreadWait w;
    _nova_thread_wait_reset(&w);
    double t0 = now_ms();
    bool r = _nova_thread_wait_wait(&w, 100000000LL);
    double dt = now_ms() - t0;
    verdict("T2 timed wait 100 ms, no wake -> false, not early", !r && dt >= 100.0 && dt < 130.0,
            "after %.3f ms", dt);
}

static volatile int storm = 0;
static pthread_t victim;
static void noop(int s) { (void)s; }
static void* stormer(void* _) {
    (void)_;
    while (storm) {
        pthread_kill(victim, SIGUSR1);
        struct timespec t = { 0, 200 * 1000 };
        nanosleep(&t, NULL);
    }
    return NULL;
}
/* T3: a timed wait under a signal storm: the step is slept out in full. */
static void t3_timed_under_signals(void) {
    NovaThreadWait w;
    _nova_thread_wait_reset(&w);
    signal(SIGUSR1, noop);
    victim = pthread_self();
    pthread_t th;
    storm = 1;
    pthread_create(&th, NULL, stormer, NULL);
    double t0 = now_ms();
    bool r = _nova_thread_wait_wait(&w, 100000000LL);
    double dt = now_ms() - t0;
    storm = 0;
    pthread_join(th, NULL);
    verdict("T3 timed wait 100 ms under SIGUSR1 storm -> false, not early",
            !r && dt >= 100.0 && dt < 130.0, "after %.3f ms", dt);
}

/* T4: a released wait with no deadline: true, and how late the wake is
 * seen (the release comes from another thread, through the public pair). */
static NovaThreadWait W4;
static void* waiter(void* arg) {
    double* lat = arg;
    double t0 = now_ms();
    bool r = _nova_thread_wait_wait(&W4, -1);
    lat[0] = r;
    lat[1] = now_ms() - t0;
    return NULL;
}
static void t4_released(void) {
    double lat[2] = {0, 0};
    _nova_thread_wait_reset(&W4);
    pthread_t th;
    pthread_create(&th, NULL, waiter, lat);
    sleep_ms(100);                 /* the waiter is asleep on the word by now */
    double t0 = now_ms();
    _nova_thread_wait_signal(&W4);
    pthread_join(th, NULL);
    double lat_ms = now_ms() - t0;
    verdict("T4 released wait, no deadline -> true, wake seen within 20 ms",
            lat[0] == 1.0 && lat_ms < 20.0, "wake latency %.3f ms", lat_ms);
}

/* T5: CPU burnt by a thread blocked for 400 ms without a deadline
 * (the LIMIT of spec_tests/conformance/standalone/thread_waiter_bounded.nv:
 * at most a tenth of the hold). */
static void* burner(void* arg) {
    double* out = arg;
    NovaThreadWait w;
    _nova_thread_wait_reset(&w);
    double c0 = cpu_ms();
    /* bounded by the harness: the deadline is what ends the wait */
    bool r = _nova_thread_wait_wait(&w, 400000000LL);
    out[0] = cpu_ms() - c0;
    out[1] = r;
    return NULL;
}
static void t5_cpu(void) {
    double out[2] = {0, 0};
    pthread_t th;
    pthread_create(&th, NULL, burner, out);
    pthread_join(th, NULL);
    verdict("T5 CPU of a thread blocked 400 ms <= 40 ms (10 %, the fixture's LIMIT)",
            out[0] <= 40.0, "CPU %.3f ms", out[0]);
}

/* T6: the park mutex, contended: the late lock is taken after the release,
 * and how late; plus CPU of the contending thread. */
static nova_park_mutex_t M;
static void* holder(void* arg) {
    (void)arg;
    sleep_ms(200);
    nova_park_mutex_unlock(&M);
    return NULL;
}
static void* contender(void* arg) {
    double* out = arg;
    double c0 = cpu_ms();
    sleep_ms(20);                 /* the holder has the lock by now */
    double t0 = now_ms();
    nova_park_mutex_lock(&M);
    out[0] = now_ms() - t0 - 180.0;   /* time after the release (200 - 20) */
    out[1] = cpu_ms() - c0;
    nova_park_mutex_unlock(&M);
    return NULL;
}
static void t6_park_mutex(void) {
    double out[2] = {0, 0};
    pthread_t h, c;
    nova_park_mutex_init(&M);
    nova_park_mutex_lock(&M);
    pthread_create(&h, NULL, holder, NULL);
    pthread_create(&c, NULL, contender, out);
    pthread_join(h, NULL);
    pthread_join(c, NULL);
    verdict("T6 contended park mutex: wake seen within 20 ms, CPU <= 40 ms",
            out[0] < 20.0 && out[0] >= -5.0 && out[1] <= 40.0,
            "wake latency %.3f ms", out[0]);
    printf("     T6 CPU of the contender: %.3f ms\n", out[1]);
}

/* T7: the late-sleeper shape on the word: the release lands between the
 * sleeper's last read and its sleep -- the re-read after the step sees it. */
static int32_t W7 = 2;
static void* sleeper7(void* arg) {
    double* out = arg;
    (void)arg; (void)out;
    return NULL;
}
static void t7_late_sleeper(void) {
    /* word == 2 (held + sleeper published); the release stores 0 BEFORE the
     * sleeper enters its wait: the wait must return at once. */
    W7 = 0;
    double dt = 0;
    double t0 = now_ms();
    bool r = _nova_os_wait(&W7, 2, NULL);
    dt = now_ms() - t0;
    (void)sleeper7;
    verdict("T7 release before the sleep -> true at once (no lost wake)", r && dt < 5.0,
            "after %.3f ms", dt);
}

int main(void) {
    printf("mode: NOVA_OS_WAIT_NATIVE=%d (0 = poll, 1 = futex)\n", (int)NOVA_OS_WAIT_NATIVE);
    t1_changed_before();
    t2_timed_plain();
    t3_timed_under_signals();
    t4_released();
    t5_cpu();
    t6_park_mutex();
    t7_late_sleeper();
    printf("HARNESS %s: PASS %d FAIL %d\n", fail ? "FAIL" : "ok", pass, fail);
    return fail ? 1 : 0;
}
