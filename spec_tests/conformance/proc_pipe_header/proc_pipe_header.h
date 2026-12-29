/* SPDX-License-Identifier: MIT OR Apache-2.0 */
#ifndef NOVA_TEST_PROC_PIPE_HEADER_H
#define NOVA_TEST_PROC_PIPE_HEADER_H

#include "nova_rt/process.h"

/* Taking an address requires a visible declaration even when the C driver
 * suppresses implicit-function diagnostics. sizeof does not use a pipe. */
static inline nova_int proc_pipe_header_probe(void) {
    return sizeof(&proc_pipe_read) > 0
        && sizeof(&proc_pipe_write) > 0
        && sizeof(&proc_pipe_close) > 0;
}

#endif
