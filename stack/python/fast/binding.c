// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

// The Python side of the module `fast`, over the functions of src/lib.rt. No proof covers this file: it is
// the T1 of RFC 0075, and what it has to do is listed there in section 2. It uses the stable ABI alone, so
// one build serves CPython 3.11 and every later one that has the ABI `abi3`.

#ifndef Py_LIMITED_API
#define Py_LIMITED_API 0x030B0000
#endif
#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <xmmintrin.h>

// src/lib.rt. A slice is two arguments, its address and its length.
typedef struct {
    uint64_t count;
    double least, greatest, total;
} Summary;
_Static_assert(sizeof(Summary) == 32 && _Alignof(Summary) == 8, "the layout of Summary in src/lib.rt");
_Static_assert(offsetof(Summary, count) == 0 && offsetof(Summary, least) == 8, "Summary");
_Static_assert(offsetof(Summary, greatest) == 16 && offsetof(Summary, total) == 24, "Summary");

int fast_xor_into(uint8_t *out, size_t out_len, const uint8_t *other, size_t other_len);
int fast_summarize(const double *values, size_t values_len, Summary *out);

// Rattle's code needs the default float mode: round to nearest, with subnormals and no traps.
#define DEFAULT_FLOAT_MODE 0x1F80

// Takes a view of `from`: one dimension, no gaps, items of `size` bytes that Python's `struct` calls
// `format`, on an address that suits them. Returns 0, or -1 with an exception and no view.
static int borrow(PyObject *from, Py_buffer *view, const char *name, char format, Py_ssize_t size, int writable) {
    if (PyObject_GetBuffer(from, view, PyBUF_FULL_RO) != 0) return -1;
    const char *found = view->format == NULL ? "B" : view->format;
    // Native or little-endian, which is one thing here.
    if (found[0] == '@' || found[0] == '=' || found[0] == '<') found++;
    PyObject *kind = PyExc_ValueError;
    const char *problem = NULL;
    if (found[0] != format || found[1] != 0 || view->itemsize != size) {
        kind = PyExc_TypeError;
        problem = format == 'd' ? "%s: expected a buffer of doubles" : "%s: expected a buffer of bytes";
    } else if (writable && view->readonly) {
        kind = PyExc_TypeError;
        problem = "%s: expected a buffer that can be written";
    } else if (view->ndim != 1) {
        problem = "%s: expected one dimension";
    } else if (!PyBuffer_IsContiguous(view, 'C')) {
        problem = "%s: expected a buffer without gaps";
    } else if (view->len != 0 && (uintptr_t)view->buf % (size_t)size != 0) {
        problem = "%s: the buffer is not aligned";
    }
    if (problem == NULL) return 0;
    PyErr_Format(kind, problem, name);
    PyBuffer_Release(view);
    return -1;
}

static int overlap(const Py_buffer *a, const Py_buffer *b) {
    uintptr_t left = (uintptr_t)a->buf, right = (uintptr_t)b->buf;
    if (a->len == 0 || b->len == 0) return 0;
    return left < right + (size_t)b->len && right < left + (size_t)a->len;
}

static PyObject *xor_into(PyObject *module, PyObject *const *args, Py_ssize_t count) {
    (void)module;
    if (count != 2) {
        PyErr_Format(PyExc_TypeError, "xor_into() takes 2 arguments (%zd given)", count);
        return NULL;
    }
    Py_buffer out, other;
    if (borrow(args[0], &out, "out", 'B', 1, 1) != 0) return NULL;
    if (borrow(args[1], &other, "other", 'B', 1, 0) != 0) {
        PyBuffer_Release(&out);
        return NULL;
    }
    int result = -1;
    // Rattle's `&mut` is the only way to its memory while the call runs.
    if (overlap(&out, &other)) {
        PyErr_SetString(PyExc_ValueError, "out and other overlap");
    } else {
        unsigned int mode = _mm_getcsr();
        _mm_setcsr(DEFAULT_FLOAT_MODE);
        result = fast_xor_into(out.buf, (size_t)out.len, other.buf, (size_t)other.len);
        _mm_setcsr(mode);
        if (result != 0) PyErr_SetString(PyExc_ValueError, "out and other differ in length");
    }
    PyBuffer_Release(&other);
    PyBuffer_Release(&out);
    if (result != 0) return NULL;
    // The function, not Py_INCREF: compiled for 3.11, the macro counts in place, and from 3.12 on that would
    // raise the count of an object that never dies with nothing to lower it again.
    Py_IncRef(Py_None);
    return Py_None;
}

static PyObject *summarize(PyObject *module, PyObject *from) {
    (void)module;
    Py_buffer values;
    if (borrow(from, &values, "values", 'd', sizeof(double), 0) != 0) return NULL;
    Summary found;
    memset(&found, 0, sizeof found);
    unsigned int mode = _mm_getcsr();
    _mm_setcsr(DEFAULT_FLOAT_MODE);
    int result = fast_summarize(values.buf, (size_t)values.len / sizeof(double), &found);
    _mm_setcsr(mode);
    PyBuffer_Release(&values);
    switch (result) {
    case 0:
        return Py_BuildValue("(Kddd)", (unsigned long long)found.count, found.least, found.greatest, found.total);
    case 1:
        PyErr_SetString(PyExc_ValueError, "values is empty");
        return NULL;
    default:
        PyErr_SetString(PyExc_ValueError, "one of the values is not a number");
        return NULL;
    }
}

static PyMethodDef methods[] = {
    {"xor_into", (PyCFunction)(void (*)(void))xor_into, METH_FASTCALL,
     "xor_into(out, other)\n--\n\nChanges each byte of out to its exclusive-or with the byte of other."},
    {"summarize", summarize, METH_O,
     "summarize(values)\n--\n\nReturns (count, least, greatest, total) of a buffer of doubles."},
    {NULL, NULL, 0, NULL},
};

// A wheel's tags cannot say which processor its code needs, so the import does.
static int start(PyObject *module) {
    (void)module;
    __builtin_cpu_init();
    if (__builtin_cpu_supports("avx2") && __builtin_cpu_supports("bmi2") && __builtin_cpu_supports("fma")) return 0;
    PyErr_SetString(PyExc_ImportError, "fast needs a processor with AVX2, BMI2 and FMA (x86-64-v3)");
    return -1;
}

static PyModuleDef_Slot slots[] = {{Py_mod_exec, start}, {0, NULL}};

static struct PyModuleDef definition = {
    .m_base = PyModuleDef_HEAD_INIT,
    .m_name = "fast",
    .m_doc = "Two functions written in Rattle.",
    .m_methods = methods,
    .m_slots = slots,
};

PyMODINIT_FUNC PyInit_fast(void) {
    return PyModuleDef_Init(&definition);
}
