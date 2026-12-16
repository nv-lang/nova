/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/* №656: internal reader of the two diagnostic counters. Not part of the
 * public runtime surface (nova_rt.h): the state dump and the runtime's own
 * C probe include this header. */
#ifndef NOVA_RT_DIAG656_H
#define NOVA_RT_DIAG656_H
/* Two loads in two statements -- first_run, then spawn_dispatched. Each is
 * an acquire load (nova_aint_load); the increments are acq-rel RMWs. No
 * order is established between the two values beyond program order of the
 * reads themselves, and together they are NOT a snapshot: a running worker
 * may change either between them or right after. */
void nova_diag656_read(long long* first_run, long long* spawn_dispatched);
#endif
