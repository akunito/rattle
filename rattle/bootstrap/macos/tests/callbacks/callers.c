// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

// For each signature, `call_` calls a pointer with the values below, and `check_` is a function that expects them.
// src/main.rt has the same values.

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

typedef struct { uint8_t a, b, c; } Three;
typedef struct { float x, y; } Point;
typedef struct { float x, y, z; } Floats;
typedef struct { double a, b, c, d; } Quad;
typedef struct { uint32_t a, b, c; } Twelve;
typedef struct { uint64_t low, high; } Pair;
typedef struct { double weight; int32_t count; } Mixed;
typedef struct { uint8_t bytes[21]; } Large;
typedef struct { unsigned __int128 it; } Wide;

#define SAME(a, b) (memcmp(&(a), &(b), sizeof(a)) == 0)

static const Point POINT = {1.5f, -2.5f};
static const Floats FLOATS = {1.0f, 2.0f, 3.0f};
static const Quad QUAD = {1.0, 2.0, 3.0, 4.0};
static const Three THREE = {1, 2, 3};
static const Twelve TWELVE = {4, 5, 6};
static const Pair PAIR = {7, 8};
static const Large LARGE = {{9, [20] = 10}};
#define WIDE (((unsigned __int128)11 << 64) + 12)

#define FUNCTION(name, result_type, parameters, values, is_right, result, otherwise)  \
  result_type call_##name(result_type (*it) parameters) { return it values; }         \
  result_type check_##name parameters {                                               \
    if (is_right) return result;                                                      \
    return otherwise;                                                                 \
  }

// Nine and more words, of which Darwin packs the last.
FUNCTION(narrow, int16_t,
         (uint8_t a, int8_t b, uint16_t c, int16_t d, uint32_t e, int32_t f, uint64_t g, int64_t h, uint8_t i,
          int16_t j, bool k, uint32_t l, int8_t m, uint64_t n),
         (200, -1, 60000, -2, 4000000000u, -3, 1ull << 63, -4, 201, -5, true, 4000000001u, -6, 1ull << 62),
         a == 200 && b == -1 && c == 60000 && d == -2 && e == 4000000000u && f == -3 && g == 1ull << 63 && h == -4 &&
             i == 201 && j == -5 && k && l == 4000000001u && m == -6 && n == 1ull << 62,
         -7, 0)

FUNCTION(floating, float,
         (double a, float b, double c, float d, double e, float f, double g, float h, float i, float j, double k,
          int32_t l),
         (1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12),
         a == 1 && b == 2 && c == 3 && d == 4 && e == 5 && f == 6 && g == 7 && h == 8 && i == 9 && j == 10 && k == 11 &&
             l == 12,
         13.5f, 0)

// The second Quad has too few registers, and then nothing after it gets one.
FUNCTION(lanes, Quad, (Point a, Quad b, Quad c, Floats d, float e), (POINT, QUAD, QUAD, FLOATS, 5),
         SAME(a, POINT) && SAME(b, QUAD) && SAME(c, QUAD) && SAME(d, FLOATS) && e == 5, QUAD, (Quad){0})

FUNCTION(points, Point, (Point a, Floats b), (POINT, FLOATS), SAME(a, POINT) && SAME(b, FLOATS), POINT, (Point){0})
FUNCTION(floats, Floats, (Floats a), (FLOATS), SAME(a, FLOATS), FLOATS, (Floats){0})

FUNCTION(structs, Twelve, (Three a, Twelve b, Large c, Pair d, Three e, Twelve f, Three g, Large h),
         (THREE, TWELVE, LARGE, PAIR, THREE, TWELVE, THREE, LARGE),
         SAME(a, THREE) && SAME(b, TWELVE) && SAME(c, LARGE) && SAME(d, PAIR) && SAME(e, THREE) && SAME(f, TWELVE) &&
             SAME(g, THREE) && SAME(h, LARGE),
         TWELVE, (Twelve){0})

FUNCTION(small, Three, (Mixed a), ((Mixed){1.5, -2}), a.weight == 1.5 && a.count == -2, THREE, (Three){0})
FUNCTION(large, Large, (Pair a, uint8_t b), (PAIR, 1), SAME(a, PAIR) && b == 1, LARGE, (Large){0})
FUNCTION(mixed, Mixed, (void), (), true, ((Mixed){1.5, -2}), (Mixed){0})

// AAPCS64 starts these at an even register, and Darwin doesn't.
FUNCTION(wide, unsigned __int128,
         (uint32_t a, unsigned __int128 b, uint32_t c, Wide d, uint32_t e, unsigned __int128 f, uint32_t g, Wide h),
         (1, WIDE, 2, (Wide){WIDE}, 3, WIDE, 4, (Wide){WIDE}),
         a == 1 && b == WIDE && c == 2 && d.it == WIDE && e == 3 && f == WIDE && g == 4 && h.it == WIDE, WIDE, 0)

FUNCTION(yes, bool, (bool a), (true), a, true, false)
FUNCTION(byte, int8_t, (int8_t a), (-128), a == -128, -128, 0)

static const uint32_t NUMBERS[3] = {1, 2, 3};

// One register is left for the slice's address.
FUNCTION(slice, uint32_t,
         (int a, int b, int c, int d, int e, int f, int g, const uint32_t *start, uintptr_t length, int h),
         (1, 1, 1, 1, 1, 1, 1, NUMBERS, 3, 4),
         a + b + c + d + e + f + g == 7 && start[0] == 1 && start[2] == 3 && length == 3 && h == 4, 6, 0)

static int calls;
void check_nothing(void) { calls++; }
int call_nothing(void (*it)(void)) {
  it();
  return calls;
}
