// SPDX-License-Identifier: MIT OR Apache-2.0
#ifndef NOVA_DRIVER_WIN_TIMER_H
#define NOVA_DRIVER_WIN_TIMER_H

#include <uv.h>

#ifdef _WIN32

/* Public Win32 flag, supported since Windows 10 version 1803. Older SDKs
 * may omit the name. Older systems reject the flag at creation. */
#ifndef CREATE_WAITABLE_TIMER_HIGH_RESOLUTION
#define CREATE_WAITABLE_TIMER_HIGH_RESOLUTION 0x00000002
#endif

typedef struct {
    HANDLE stop;
    HANDLE timer;
    uv_thread_t thread;
    void (*wake)(void);
} NovaDriverWinTimer;

/* This thread owns no loop or fiber state. Its only publication is a wake
 * hint. Even a signal racing with cancel or rearm cannot fire a timer:
 * the loop owner still checks the libuv timer heap and monotonic deadline. */
static void _nova_driver_win_timer_wait(void* arg) {
    NovaDriverWinTimer* timer = arg;
    HANDLE handles[] = {timer->stop, timer->timer};
    // Stop wins when both objects are signaled.
    while (WaitForMultipleObjects(2, handles, FALSE, INFINITE) == WAIT_OBJECT_0 + 1) {
        timer->wake();
    }
}

static void _nova_driver_win_timer_init(NovaDriverWinTimer* timer, void (*wake)(void)) {
    timer->timer = CreateWaitableTimerExW(NULL, NULL, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                         TIMER_MODIFY_STATE | SYNCHRONIZE);
    if (!timer->timer) return;

    timer->stop = CreateEventW(NULL, TRUE, FALSE, NULL);
    timer->wake = wake;
    if (timer->stop && uv_thread_create(&timer->thread, _nova_driver_win_timer_wait, timer) == 0) {
        return;
    }

    if (timer->stop) CloseHandle(timer->stop);
    CloseHandle(timer->timer);
    timer->timer = NULL;
}

static void _nova_driver_win_timer_close(NovaDriverWinTimer* timer) {
    if (!timer->timer) return;

    // Join before closing either wait handle or the driver's async handle.
    SetEvent(timer->stop);
    uv_thread_join(&timer->thread);
    CloseHandle(timer->timer);
    CloseHandle(timer->stop);
    timer->timer = NULL;
}

static void _nova_driver_win_timer_arm(NovaDriverWinTimer* timer, int timeout_ms) {
    if (!timer->timer || timeout_ms <= 0) return;

    LARGE_INTEGER due;
    due.QuadPart = -(LONGLONG)timeout_ms * 10000; // Relative 100 ns units.
    if (!SetWaitableTimer(timer->timer, &due, 0, NULL, NULL, FALSE)) {
        _nova_driver_win_timer_close(timer);
    }
}

static void _nova_driver_win_timer_cancel(NovaDriverWinTimer* timer) {
    if (timer->timer && !CancelWaitableTimer(timer->timer)) {
        _nova_driver_win_timer_close(timer);
    }
}

#endif
#endif
