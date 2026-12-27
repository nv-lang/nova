/* SPDX-License-Identifier: MIT OR Apache-2.0 */
#ifndef P2548_SHIM_H
#define P2548_SHIM_H

#include "nova_rt/nova_rt.h"

nova_int p2548_acquire(void);
nova_int p2548_touch(nova_int h);

#endif /* P2548_SHIM_H */
