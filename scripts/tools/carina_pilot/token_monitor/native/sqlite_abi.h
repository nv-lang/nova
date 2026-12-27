/* SPDX-License-Identifier: MIT OR Apache-2.0 */
#ifndef CARINA_PILOT_SQLITE_ABI_H
#define CARINA_PILOT_SQLITE_ABI_H

/* Declarations for the system SQLite ABI used by the Nova binding. */
int sqlite3_open_v2(const unsigned char *, void **, int, void *);
int sqlite3_close(void *);
int sqlite3_busy_timeout(void *, int);
int sqlite3_exec(void *, const unsigned char *, void *, void *, void *);
int sqlite3_prepare_v2(void *, const unsigned char *, int, void **, void *);
int sqlite3_step(void *);
int sqlite3_finalize(void *);
int sqlite3_column_count(void *);
const unsigned char *sqlite3_column_text(void *, int);
int sqlite3_column_bytes(void *, int);

#endif
