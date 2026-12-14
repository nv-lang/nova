// SPDX-License-Identifier: MIT OR Apache-2.0
// Compile with cl /TC /Icompiler-codegen/nova_rt from the repo root.
// The default MSVC C dialect is part of this regression.
#include "nova_msvc_compat.h"
#include <stdint.h>
#include <stdio.h>
static int errors;
#define CHECK(T, op, a, b, want, flag)                                         \
  do {                                                                         \
    T out;                                                                     \
    int ov = __builtin_##op##_overflow((T)(a), (T)(b), &out);                  \
    if (ov != (flag) || out != (T)(want)) {                                    \
      ++errors;                                                                \
      printf("FAIL %s %s %s %s\n", #T, #op, #a, #b);                           \
    }                                                                          \
  } while (0)
#define SIGNED(T, MIN, MAX)                                                    \
  CHECK(T, add, 48, 2, 50, 0);                                                 \
  CHECK(T, add, MAX, 1, MIN, 1);                                               \
  CHECK(T, sub, MIN, 1, MAX, 1);                                               \
  CHECK(T, mul, MIN, -1, MIN, 1);                                              \
  CHECK(T, mul, -2, 3, -6, 0);                                                 \
  CHECK(T, sub, 1, 2, -1, 0)
#define UNSIGNED(T, MAX)                                                       \
  CHECK(T, add, 48, 2, 50, 0);                                                 \
  CHECK(T, add, MAX, 1, 0, 1);                                                 \
  CHECK(T, sub, 0, 1, MAX, 1);                                                 \
  CHECK(T, mul, MAX, 2, MAX - 1, 1);                                           \
  CHECK(T, mul, MAX, 1, MAX, 0);                                               \
  CHECK(T, sub, MAX, 1, MAX - 1, 0)
int main(void) {
  SIGNED(int8_t, INT8_MIN, INT8_MAX);
  SIGNED(int16_t, INT16_MIN, INT16_MAX);
  SIGNED(int32_t, INT32_MIN, INT32_MAX);
  SIGNED(int64_t, INT64_MIN, INT64_MAX);
  UNSIGNED(uint8_t, UINT8_MAX);
  UNSIGNED(uint16_t, UINT16_MAX);
  UNSIGNED(uint32_t, UINT32_MAX);
  UNSIGNED(uint64_t, UINT64_MAX);
  printf("failures=%d/48\n", errors);
  return errors != 0;
}
