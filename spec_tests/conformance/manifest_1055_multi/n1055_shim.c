/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/* Registry No.1055 shim: `nova_fn_n1055_shim_add` is compiled from this file
 * only when the multi-line `c_shims` reaches the build, includes a header
 * found only through the multi-line `include_dirs`, and calls a function that
 * lives in the archive built from `vendor_src_dirs` under the name in `libs`. */
#include "nova_rt/nova_rt.h"
#include "n1055_inc.h"

nova_int nova_fn_n1055_shim_add(nova_int a, nova_int b) {
    return a + b + n1055_vendor_answer();
}
