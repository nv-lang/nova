/* SPDX-License-Identifier: MIT OR Apache-2.0 */
#include "p2548_shim.h"

#include <stdlib.h>

/* Each acquisition owns a distinct cell for the fixture process.
 * Abort on allocation failure so every returned handle denotes a live cell. */
nova_int p2548_acquire(void) {
    nova_int *cell = malloc(sizeof *cell);
    if (cell == NULL) {
        abort();
    }
    *cell = 0;
    return (nova_int)(intptr_t)cell;
}

/* Access just the cell named by the handle, with no retained reference. */
nova_int p2548_touch(nova_int h) {
    const nova_int *cell = (const nova_int *)(intptr_t)h;
    return *cell;
}
