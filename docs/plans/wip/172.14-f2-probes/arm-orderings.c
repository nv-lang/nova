#include "nova_rt.h"
#include <assert.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>

enum { rounds = 20000 };
static const Nova_MemOrdering relaxed = { .tag = NOVA_TAG_MemOrdering_Relaxed };
static const Nova_MemOrdering acquire = { .tag = NOVA_TAG_MemOrdering_Acquire };
static const Nova_MemOrdering release = { .tag = NOVA_TAG_MemOrdering_Release };
static const Nova_MemOrdering seq_cst = { .tag = NOVA_TAG_MemOrdering_SeqCst };
static NovaValue_AtomicInt x, y;
static pthread_barrier_t phase;
static int64_t observations[2];
static int64_t payload;
static int mode;

static void phase_wait(void) {
    int result = pthread_barrier_wait(&phase);
    assert(result == 0 || result == PTHREAD_BARRIER_SERIAL_THREAD);
}

static void *worker(void *argument) {
    unsigned lane = *(const unsigned *)argument;
    for (int i = 0; i < rounds; ++i) {
        phase_wait();
        if (mode == 0) {
            if (lane == 0) {
                payload = i + 1;
                Nova_AtomicInt_method_store_MemOrdering(&x, 1, &release);
            } else {
                while (!Nova_AtomicInt_method_load_MemOrdering(&x, &acquire)) {}
                assert(payload == i + 1);
            }
        } else {
            NovaValue_AtomicInt *own = lane == 0 ? &x : &y;
            NovaValue_AtomicInt *peer = lane == 0 ? &y : &x;
            Nova_AtomicInt_method_store_MemOrdering(own, 1, &seq_cst);
            observations[lane] = Nova_AtomicInt_method_load_MemOrdering(peer, &seq_cst);
        }
        phase_wait();
    }
    return NULL;
}

static void run(int scenario) {
    mode = scenario;
    assert(pthread_barrier_init(&phase, NULL, 3) == 0);
    pthread_t workers[2];
    unsigned lanes[2] = {0, 1};
    for (unsigned lane = 0; lane < 2; ++lane)
        assert(pthread_create(&workers[lane], NULL, worker, &lanes[lane]) == 0);
    for (int i = 0; i < rounds; ++i) {
        Nova_AtomicInt_method_store_MemOrdering(&x, 0, &relaxed);
        Nova_AtomicInt_method_store_MemOrdering(&y, 0, &relaxed);
        phase_wait();
        phase_wait();
        if (mode == 1) assert(observations[0] != 0 || observations[1] != 0);
    }
    for (unsigned lane = 0; lane < 2; ++lane)
        assert(pthread_join(workers[lane], NULL) == 0);
    assert(pthread_barrier_destroy(&phase) == 0);
}

int main(void) {
    run(0);
    run(1);
    printf("Release/Acquire and SeqCst: %d rounds each passed\n", rounds);
}
