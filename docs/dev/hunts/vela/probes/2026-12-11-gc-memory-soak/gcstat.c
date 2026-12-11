/* LD_PRELOAD: libgc statistics of the process, one line per interval on stderr.
 *   GCSTAT t=<s> rss_kib=<n> heap=<B> free=<B> since_gc=<B> gc_no=<n> unmapped=<B> total=<B>
 * X4B_STAT_SECS=<n>   interval (default 60)
 * X4B_GCOLLECT=<n>    GC_gcollect() every n seconds
 * X4B_GCONCE=<n>      one GC_gcollect() at t=n, measured right before and after:
 *                     GCONCE before|after t=... rss_kib=... heap=... free=... gc_no=... unmapped=... */
#include <gc.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
static double now_s(void) {
    struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1e9;
}
static unsigned long rss_kib(void) {
    long pages = sysconf(_SC_PAGESIZE); unsigned long a, b;
    FILE* f = fopen("/proc/self/statm", "r");
    if (!f) return 0;
    int n = fscanf(f, "%lu %lu", &a, &b); fclose(f);
    return n == 2 ? b * (unsigned long)pages / 1024 : 0;
}
static void line(const char* tag, double t) {
    fprintf(stderr, "%s t=%.0f rss_kib=%lu heap=%lu free=%lu since_gc=%lu gc_no=%lu unmapped=%lu total=%lu\n",
            tag, t, rss_kib(), (unsigned long)GC_get_heap_size(), (unsigned long)GC_get_free_bytes(),
            (unsigned long)GC_get_bytes_since_gc(), (unsigned long)GC_get_gc_no(),
            (unsigned long)GC_get_unmapped_bytes(), (unsigned long)GC_get_total_bytes());
    fflush(stderr);
}
static void* stat_thread(void* arg) {
    (void)arg;
    const char* se = getenv("X4B_STAT_SECS"); long st = se ? atol(se) : 60;
    const char* ge = getenv("X4B_GCOLLECT"); long gc = ge ? atol(ge) : 0;
    const char* oe = getenv("X4B_GCONCE"); long once_at = oe ? atol(oe) : -1;
    double t0 = now_s(), last_gc = t0, last_st = t0;
    int once = 0;
    for (;;) {
        sleep(1);
        double t = now_s();
        if (!once && once_at >= 0 && t - t0 >= once_at) {
            once = 1;
            line("GCONCE-before", t - t0);
            GC_gcollect();
            line("GCONCE-after", now_s() - t0);
        }
        if (gc && t - last_gc >= gc) { GC_gcollect(); last_gc = t; }
        if (t - last_st >= st) { last_st = t; line("GCSTAT", t - t0); }
    }
    return NULL;
}
__attribute__((constructor)) static void x4b_stat_init(void) {
    pthread_t th;
    if (pthread_create(&th, NULL, stat_thread, NULL) == 0) pthread_detach(th);
}
