#!/usr/bin/env python3
"""Run ARM64 engine regressions through the installed Rattle driver, without a network."""
from pathlib import Path
import argparse
import os
import signal
import subprocess as sp
import tempfile

TESTS = Path(__file__).resolve().parent / 'tests'

# Programs that Bazel runs on x86-64, so that both backends agree.
SHARED = TESTS.parents[2] / 'tests'
DEPTH = SHARED / 'config/type_depth.rt'
OPENINGS = TESTS.parents[2] / 'compiler/backend/abi/tables/tests/nested_openings/src/main.rt'
FRAMES = SHARED / 'config/large_frame.rt'
LARGE_ARGUMENT = SHARED / 'ffi/large_argument/src/main.rt'
# How a program ends when it panics, and when a type in it is too deep or its stack is full.
PANIC = -signal.SIGILL
OVERFLOW = -signal.SIGTRAP

# Programs with the real library, and their exit codes. The comment at the top of each says what it checks.
PROGRAMS = {
    'remainder/src/main.rt': 55,
    'sockets/src/main.rt': 42,
    'thread_stack/src/main.rt': 42,
    'casts/src/main.rt': 55,
    'casts/src/rust.rs': 55,
    # Panics.
    SHARED / 'dialect/panics/add.rt': PANIC,
    # Polls a future that has finished.
    SHARED / 'dialect/polls/src/main.rs': PANIC,
    # Recurses deeply in a thread, on a stack of the usual size and on one that it asks for.
    SHARED / 'config/in_thread.rt': 0,
    SHARED / 'config/own_sizes.rt': 0,
    # Prints to a pipe with no reader, which is an error and not the end of the program.
    SHARED / 'library/formatting/failed_print.rt': PANIC,
    # Reads and writes lists of buffers, also empty ones.
    SHARED / 'buffer_lists/src/main.rt': 0,
}

# An unproved build's `as` keeps the low bits, as in Rust, through these items of `core` (#943). The minimal
# fixture cores predate that, so each gets them here.
CASTS = '''
#[intrinsic = "truncating_cast"]
#[lang = "truncating_cast"]
pub fn truncating_cast<From, To>(value: From) -> To;
#[intrinsic = "rounding_cast"]
#[lang = "rounding_cast"]
pub fn rounding_cast<From, To>(value: From) -> To;
#[intrinsic = "saturating_cast"]
#[lang = "saturating_cast"]
pub fn saturating_cast<From, To>(value: From) -> To;
#[lang = "float_cast"]
pub trait FloatCast<To> {
    fn cast(self) -> To;
}
impl FloatCast<f32> for f32 {
    fn cast(self) -> f32 { self }
}
impl FloatCast<f64> for f32 {
    fn cast(self) -> f64 { rounding_cast(self) }
}
impl FloatCast<f32> for f64 {
    fn cast(self) -> f32 { rounding_cast(self) }
}
impl FloatCast<f64> for f64 {
    fn cast(self) -> f64 { self }
}
'''


def private_io_test(source):
    # Use a private file. The bundled test writes to a fixed name under /tmp.
    data = source.read_text().replace('struct Big {', '#[derive(Drop)]\nstruct Big {')
    marker = 'let path: [u8; 27] = ['
    start = data.index(marker) + len(marker)
    end = data.index('];', start)
    name = b'rattle_codegen_scratch.tmp\0'
    assert len(name) == 27
    return data[:start] + ', '.join(map(str, name)) + data[end:]


def check(compiler, folder, suite, args, expected, stdout):
    lib = TESTS / ('features' if suite == 'registers' else suite)
    main = lib / 'app/src/main.rt'
    if suite == 'features':
        code = private_io_test(main)
        main = folder / 'main.rt'
        main.write_text(code)
    if suite == 'registers':
        main = TESTS / 'registers/main.rt'
    core = lib / 'core/src/lib.rt'
    # These minimal fixtures originally targeted the older stage-0 frontend.
    text = core.read_text().replace(
        'spawn_thread(entry: fn(*mut u8), arg: *mut u8, stack: usize)',
        'spawn_thread<T>(entry: unsafe fn(*mut T), arg: *mut T, stack: u64)')
    # Declaring the prelude makes the crate `core`, which alone may declare an intrinsic.
    prelude = 'pub mod prelude {}' if suite == 'smoke' else 'pub mod prelude { pub use crate::Drop; }'
    core = folder / 'core.rt'
    core.write_text(f'#[lang = "prelude"] {prelude}\n' + text + CASTS)
    binary = folder / suite
    sp.run([compiler, 'build', '--unproved', '--target', 'arm64-macos', *args,
            '--crate-name', 'app', '--output', binary, '--library-crates', 'core,std',
            f'core={core}', f'std={lib}/std/src/lib.rt,core',
            f'app={main},core,std'], cwd=folder, check=True, timeout=90)
    sp.run(['codesign', '--verify', binary], cwd=folder, check=True)
    run = sp.run([binary], cwd=folder, capture_output=True, timeout=30)
    if (run.returncode, run.stdout) != (expected, stdout):
        raise SystemExit(f'{suite} {args}: exit={run.returncode}, {run.stdout!r}, {run.stderr!r}')
    print(f'{suite} {args[0]} OK', flush=True)


def build(compiler, folder, source, *args):
    """Builds a program with the real library, and gives the compiler's run and the program's path."""
    lib = TESTS.parents[2] / 'library'
    crates = {'core': '', 'os': ',core', 'global': ',core', 'access': ',core,os',
              'alloc': ',core,global', 'heap': ',core,os,access,alloc',
              'std': ',core,os,access,heap,global,alloc'}
    binary = folder / 'app'
    binary.unlink(missing_ok=True)
    built = sp.run([compiler, 'build', '--unproved', *args,
                    '--crate-name', 'app', '--output', binary, '--library-crates', ','.join(crates),
                    *(f'{name}={lib}/{name}/src/lib.rt{uses}' for name, uses in crates.items()),
                    f'app={TESTS / source},core,os,std'], cwd=folder, capture_output=True, text=True, timeout=90)
    return built, binary


def name_of(source):
    return source.relative_to(TESTS.parents[2]) if isinstance(source, Path) else source


def check_program(compiler, folder, args, source, expected, *arguments):
    """A program whose exit code is `expected` with these arguments. Its input is its own source."""
    built, binary = build(compiler, folder, source, '--target', 'arm64-macos', *args)
    if built.returncode != 0:
        raise SystemExit(f'{source} {args} is not built: {built.stderr}')
    with open(TESTS / source, 'rb') as text:
        run = sp.run([binary, *arguments], cwd=folder, stdin=text, capture_output=True, timeout=30)
    if run.returncode != expected:
        raise SystemExit(f'{source} {args} {arguments}: exit={run.returncode}, not {expected}, {run.stderr!r}')
    print(f'{name_of(source)} {args[0]} OK', flush=True)


def check_many_threads(compiler, folder, args):
    """The system frees a thread's stack when the thread ends. What is left of one is at least a page of 16 KiB."""
    source = 'many_threads/src/main.rt'
    built, binary = build(compiler, folder, source, '--target', 'arm64-macos', *args)
    if built.returncode != 0:
        raise SystemExit(f'{source} {args} is not built: {built.stderr}')
    _, status, used = os.wait4(sp.Popen([binary], cwd=folder).pid, 0)
    if status != 0 or used.ru_maxrss > 32 << 20:
        raise SystemExit(f'{source} {args}: status {status}, {used.ru_maxrss} bytes')
    print(f'{source} {args[0]} OK', flush=True)


def check_system_calls(compiler, folder, args):
    """What becomes of a system call: it is made, or `std` goes on without it, or the program is refused."""
    (folder / 'original').write_text('twelve bytes')
    link = folder / 'link'
    link.unlink(missing_ok=True)
    link.symlink_to('original')
    # It also has a function that makes a refused call, but that `main` can't reach.
    check_program(compiler, folder, args, 'system_calls/src/main.rt', 55)

    mac = {'epoll_create1': 'macOS has nothing like it', 'getrusage': "the compiler can't translate it for macOS yet"}
    linux = {'getrusage': "the compiler can't translate it for Linux on ARM64 yet"}
    for target, system, calls in (('arm64-macos', 'macOS', mac), ('aarch64-linux', 'Linux on ARM64', linux)):
        built, binary = build(compiler, folder, 'system_calls/src/refused.rt', '--target', target, *args)
        lines = [f"error: the program can reach system calls that it can't make on {system}:",
                 *(f'  `{call}`: {reason}' for call, reason in calls.items())]
        if built.returncode == 0 or sorted(built.stderr.splitlines()) != sorted(lines) or binary.exists():
            raise SystemExit(f'refused calls {target} {args}: exit={built.returncode}, {built.stderr!r}')
        print(f'refused calls {target} {args[0]} OK', flush=True)


def check_generator(compiler, folder, args):
    """The generator makes a copy of code for each set of types, and refuses a program that needs too many."""
    # This one has such code too, but `main` can't reach it.
    check_program(compiler, folder, args, 'generator/src/main.rt', 55)
    # Code that depends on the type behind a `dyn` value.
    check_program(compiler, folder, args, 'generator/src/upcast.rt', 3)
    check_program(compiler, folder, args, 'generator/src/generic_method.rt', 10)
    check_program(compiler, folder, args, 'generator/src/trait_arguments.rt', 55)
    # A type that is too deep isn't refused: the program aborts if it gets there. tests/config/BUILD.bazel
    # runs the same cases on x86-64, so that the backends agree on the depth.
    for what in ('type', 'argument', 'witness'):
        check_program(compiler, folder, args, DEPTH, 0, what)
        check_program(compiler, folder, args, DEPTH, OVERFLOW, what, 'past')
    # The same goes for a function whose locals no stack has room for.
    for case in ('8_gib', '256_tib', '4_eib', '12_eib'):
        check_program(compiler, folder, args, FRAMES, OVERFLOW, case)
    check_program(compiler, folder, args, FRAMES, 14, 'fits')
    # And for a call to C whose arguments don't fit the stack.
    check_program(compiler, folder, args, LARGE_ARGUMENT, OVERFLOW, 'past')
    check_program(compiler, folder, args, LARGE_ARGUMENT, 42, 'fits')
    refused = {
        'generator/src/many_copies.rt':
            'error: the program uses one generic function with more than 65536 sets of types, and the compiler makes '
            'a copy for each on ARM64; a function that calls itself with types made from its own type parameters can '
            'cause this',
        OPENINGS:
            'error: a function opens `dyn` values inside one another, and on ARM64 it would need more than 65536 '
            'copies of its code for the types that can be behind them'}
    # C and the program call a function in different ways, so a pointer that both could use needs code of its own.
    needs = "error: the program needs {}, which the compiler can't make for ARM64 yet"
    refused |= {'generator/src/pointer_for_c.rt': needs.format('a pointer for C to `app::at_the_end`'),
                'generator/src/call_of_pointer.rt': needs.format('a call through a pointer to an `extern "C"` function'),
                'generator/src/foreign_static.rt': needs.format('the address of the foreign static `app::environ`'),
                'generator/src/own_import.rt': 'error: the program imports `add_one` from C and has it itself, and the compiler '
                                                "can't join the two for ARM64 yet"}
    for source, error in refused.items():
        for target in ('arm64-macos', 'aarch64-linux'):
            built, binary = build(compiler, folder, source, '--target', target, *args)
            if built.returncode == 0 or built.stderr.strip() != error or binary.exists():
                raise SystemExit(f'{source} {target} {args}: exit={built.returncode}, {built.stderr!r}')
            print(f'{name_of(source)} {target} {args[0]} refused OK', flush=True)


def check_debug_info(compiler, folder):
    """The ARM64 backend writes no line tables, so `-g` has to fail and not be ignored."""
    source = folder / 'debug_info.rt'
    source.write_text('fn main() {}\n')
    for target in ('arm64-macos', 'aarch64-linux'):
        for args in ([], ['--baseline'], ['-O3'], ['--incremental']):
            binary = folder / 'debug_info'
            run = sp.run([compiler, 'build', '--unproved', '-g', '--target', target, *args, '--crate-name', 'app',
                          '--output', binary, f'app={source}'], cwd=folder, capture_output=True, text=True,
                         stdin=sp.DEVNULL, timeout=30)
            if run.returncode == 0 or 'the ARM64 backend writes no line tables' not in run.stderr or binary.exists():
                raise SystemExit(f'-g {target} {args}: exit={run.returncode}, {run.stderr!r}')
        print(f'-g {target} refused OK', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('compiler', type=Path)
    compiler = parser.parse_args().compiler.resolve()
    with tempfile.TemporaryDirectory() as temp:
        check_debug_info(compiler, Path(temp))
        for args in (['--baseline'], ['-O3', '--whole-program', '--no-fallback']):
            check(compiler, Path(temp), 'smoke', args, 55, b'Hello from native Rattle ARM64 on macOS!\n')
            check(compiler, Path(temp), 'features', args, 0, b'ALL 7 SUITES PASSED OK!\n')
            check(compiler, Path(temp), 'registers', args, 0, b'')
            for source, expected in PROGRAMS.items():
                check_program(compiler, Path(temp), args, source, expected)
            check_many_threads(compiler, Path(temp), args)
            check_system_calls(compiler, Path(temp), args)
            check_generator(compiler, Path(temp), args)


if __name__ == '__main__':
    main()
