// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

use std::fs;
use std::path::PathBuf;

use crate::lex;
use crate::parse;
use crate::run::{self, Options};
use crate::write::{self, Written};

/// The module for `header`, whose text needs no preprocessor.
fn module(header: &str) -> Written {
    let text = format!("# 1 \"a.h\"\n{header}\n");
    write::module(&lex::read(&text), &|file: &str| file == "a.h", "a.h")
}

fn rattle(header: &str) -> String {
    module(header).rattle
}

fn has(header: &str, line: &str) {
    let text = rattle(header);
    assert!(text.lines().any(|found| found.trim_start() == line), "no line {line} in:\n{text}");
}

/// `header` declares `name`, and it is left out for `reason`.
fn left_out(header: &str, name: &str, reason: &str) {
    let written = module(header);
    let found = written.left_out.iter().find(|(left, _)| left == name);
    assert!(found.is_some_and(|(_, found)| found.contains(reason)), "{name} in {:?}", written.left_out);
    assert!(!written.rattle.contains(&format!("fn {name}(")), "{}", written.rattle);
    assert!(written.rattle.contains(&format!("//! - `{name}`: ")), "{}", written.rattle);
}

#[cfg(unix)]
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("bindgen-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

#[cfg(unix)]
fn options(folder: &PathBuf, header: &str, compiler: &[&str]) -> Options {
    let path = folder.join("sample.h");
    fs::write(&path, header).unwrap();
    Options {
        header: path.display().to_string(),
        allowlist: Vec::new(),
        compiler: compiler.iter().map(|word| word.to_string()).collect(),
    }
}

#[test]
fn numbers_in_any_spelling_get_their_type() {
    has("long unsigned int a(short, signed char, char);", "pub fn a(arg1: c_short, arg2: c_schar, arg3: c_char) -> c_ulong;");
    has("unsigned b(long long int x, unsigned long long);", "pub fn b(x: c_longlong, arg2: c_ulonglong) -> c_uint;");
    has("_Bool c(float f, double d);", "pub fn c(f: c_float, d: c_double) -> bool;");
    has("typedef unsigned long size_t; typedef unsigned char uint8_t; size_t d(uint8_t);", "pub fn d(arg1: u8) -> usize;");
}

#[test]
fn a_declarator_is_read_from_the_inside_out() {
    has("char *const *a(const char *const *words);", "pub fn a(words: *const *const c_char) -> *const *mut c_char;");
    has("struct s { int grid[2][3]; int *row[4]; int (*rows)[4]; };", "pub grid: [[c_int; 3]; 2],");
    has("struct s { int grid[2][3]; int *row[4]; int (*rows)[4]; };", "pub row: [*mut c_int; 4],");
    has("struct s { int grid[2][3]; int *row[4]; int (*rows)[4]; };", "pub rows: *mut [c_int; 4],");
    has("int (*find(const char *name))(int, long);", "pub fn find(name: *const c_char) -> Option<extern \"C\" fn(c_int, c_long) -> c_int>;");
    has("void a(int values[4], int by(int));", "pub fn a(values: *mut c_int, by: Option<extern \"C\" fn(c_int) -> c_int>);");
}

#[test]
fn a_pointer_to_a_function_may_be_null() {
    let header = "typedef int (*compare)(const void *, const void *); typedef void handler(int); handler *set(handler *next, compare by);";
    has(header, "pub type compare = Option<extern \"C\" fn(*const c_void, *const c_void) -> c_int>;");
    has(header, "pub fn set(next: Option<extern \"C\" fn(c_int)>, by: compare) -> Option<extern \"C\" fn(c_int)>;");
    // Its arguments can't be said, so it is an address.
    has("void on(int (*print)(const char *, ...));", "pub fn on(print: *const c_void);");
}

#[test]
fn what_rattle_cannot_say_is_left_out_with_its_reason() {
    left_out("int print(const char *format, ...);", "print", "variadic");
    left_out("int all(const char *format, __builtin_va_list more);", "all", "`va_list`");
    left_out("long double wide(void);", "wide", "`long double`");
    left_out("double _Complex both(void);", "both", "complex");
    left_out("static inline int one(void) { return 1; } int two(void);", "one", "inline or static");
    left_out("extern int errors;", "errors", "a variable");
    left_out("int far(void) __attribute__((ms_abi));", "far", "`ms_abi`");
    left_out("int new_one(void) __asm__(\"\" \"open$NEW\");", "new_one", "`open$NEW`");
    left_out("struct s; struct s make(void);", "make", "`s` isn't defined");
}

#[test]
fn a_struct_that_cannot_be_laid_out_is_opaque() {
    for (header, reason) in [
        ("struct s { unsigned on : 1; };", "a bit-field"),
        ("struct s { char a; int b; } __attribute__((packed));", "`packed`"),
        ("struct __attribute__((__aligned__(64))) s { int b; };", "`aligned`"),
        ("struct s { char a; int b __attribute__((aligned(16))); };", "`aligned`"),
        ("struct s { char a; _Alignas(16) int b; };", "`_Alignas`"),
        ("#pragma pack(push, 1)\nstruct s { char a; int b; };\n#pragma pack(pop)", "`#pragma pack`"),
        ("struct s { int a; long double b; };", "`long double`"),
        ("struct t { int on : 1; }; struct s { struct t held; };", "a bit-field"),
    ] {
        let header = format!("{header}\nstruct s *get(void); void put(struct s by_value);");
        let written = module(&header);
        assert!(written.rattle.contains("pub struct s {\n    _private: [u8; 0],\n}"), "{}", written.rattle);
        assert!(written.rattle.contains("pub fn get() -> *mut s;"), "{}", written.rattle);
        assert!(!written.rattle.contains("fn put"), "{}", written.rattle);
        assert!(written.left_out.iter().any(|(name, found)| name == "put" && found.contains(reason)), "{:?}", written.left_out);
    }
    // After the pop, the compiler's own layout is back.
    has("#pragma pack(push, 1)\n#pragma pack(pop)\nstruct s { char a; int b; };", "pub b: c_int,");
    has("#pragma pack(1)\n#pragma pack()\nstruct s { char a; int b; };", "pub b: c_int,");
}

#[test]
fn a_union_is_its_bytes_and_is_not_passed_by_value() {
    let header = "union u { char c[9]; double d; }; struct s { int a; union u b; }; void by(union u *at); void in_struct(struct s by_value);";
    has(header, "pub bytes: [u64; 2],");
    has(header, "pub b: u,");
    has(header, "pub fn by(at: *mut u);");
    left_out(header, "in_struct", "union");
}

#[test]
fn structs_without_a_name_are_named_after_what_holds_them() {
    let header = "typedef struct { int a; struct { char c; } in, *at; union { float f; }; } outer;";
    has(header, "pub struct outer {");
    has(header, "pub in_: outer__bindgen_ty_1,");
    has(header, "pub at: *mut outer__bindgen_ty_1,");
    has(header, "pub __bindgen_anon_1: outer__bindgen_ty_2,");
    // A tag and a typedef of the same name can be two types.
    let header = "struct a { int x; }; typedef struct b { int y; } a; union u { int x; }; typedef int u; enum e { E }; typedef int e; void f(struct a *a, a *b, union u *c, enum e *d);";
    has(header, "pub fn f(a: *mut struct_a, b: *mut a, c: *mut union_u, d: *mut enum_e);");
    has("struct s { struct { int a; } *only; };", "pub only: *mut s__bindgen_ty_1,");
    let header = "struct node { int a; }; typedef struct node *node; node next(struct node *of);";
    has(header, "pub type node = *mut struct_node;");
    has(header, "pub fn next(of: *mut struct_node) -> node;");
}

#[test]
fn enums_are_integers_with_their_constants() {
    let header = "enum color { RED, GREEN = 5, BLUE }; typedef enum { LOW = -1, HIGH } level; enum { LOOSE = 1 << 4 }; enum color mix(level by);";
    has(header, "pub type color = c_uint;");
    has(header, "pub const BLUE: color = 6;");
    has(header, "pub type level = c_int;");
    has(header, "pub const HIGH: level = 0;");
    has(header, "pub const LOOSE: c_uint = 16;");
    has(header, "pub fn mix(by: level) -> color;");
    has("enum big { SMALL, LARGE = 0x100000000 };", "pub type big = c_ulong;");
    has("typedef unsigned char uint8_t; enum small : uint8_t { ONE = 1 };", "pub type small = u8;");
}

#[test]
fn macros_are_constants_with_cs_type_and_value() {
    let header = "#define SUM 1 + 2\n#define PRODUCT SUM * 2\n#define TEXT \"a\" \"\\n\\x7f\"\n#define MASK (~0u << 4)\n#define LOWEST (-2147483647 - 1)\n#define WIDE 0xffffffffffffffff\n#define HALF -.5f\n#define TENTH 1e-1";
    // The text of a macro is replaced, and not its value: 1 + 2 * 2.
    has(header, "pub const PRODUCT: c_int = 5;");
    has(header, "pub const TEXT: &[u8; 4] = b\"a\\n\\x7f\\0\";");
    has(header, "pub const MASK: c_uint = 4294967280;");
    has(header, "pub const LOWEST: c_int = -2147483648;");
    has(header, "pub const WIDE: c_ulong = 18446744073709551615;");
    has(header, "pub const HALF: c_float = -0.5;");
    has(header, "pub const TENTH: c_double = 1.0e-1;");
    let none = rattle("#define A\n#define B int\n#define C(x) 1\n#define D D\n#define E (1 / 0)\n#define F C(2)\n#define G 1\n#undef G\n#define H 1.0L\nint i(void);");
    assert!(!none.contains("pub const"), "{none}");
}

#[test]
fn integers_follow_cs_conversions() {
    for (text, value) in [
        ("-1 < 0u", 0),
        ("-1 < 0l", 1),
        ("1 ? 2 : 3 + 4", 2),
        ("10 - 4 - 3", 3),
        ("-1l < 0u", 1),
        ("7 / -2", -3),
        ("-7 / 2", -3),
        ("-7 % 3", -1),
        ("017 + 0b11 + 0x1F", 49),
        ("!0 + !5", 1),
        ("1 | 6 & 4 ^ 1", 5),
        ("(1 << 31 >> 31) == 0", 2),
        ("sizeof(char *) * 2", 16),
        ("(unsigned char)300", 44),
        ("(signed char)200", -56),
        ("'a' + '\\n'", 107),
        ("4294967295u + 1", 0),
        ("2147483647 + 1", 2),
        ("1 << 32", 2),
    ] {
        let source = lex::read(&format!("#define IT {text}"));
        let header = parse::read(&source);
        let (found, _) = parse::evaluate(source.macros[0].body.clone(), header);
        // 2 stands for no value, where C has none or the compilers' differ.
        let undefined = value == 2 && !text.contains('?');
        assert_eq!(found.map(|found| found.number), if undefined { None } else { Some(value) }, "{text}");
    }
}

#[test]
fn only_the_headers_own_declarations_are_written_and_the_types_they_need() {
    let text = "# 1 \"a.h\"\n# 1 \"b.h\" 1\n#define THEIRS 1\nstruct used { int a; };\nstruct unused { int a; };\nint theirs(void);\n# 2 \"a.h\" 2\nint ours(struct used *by);\n";
    let written = write::module(&lex::read(text), &|file: &str| file == "a.h", "a.h").rattle;
    assert!(written.contains("pub struct used") && written.contains("pub fn ours"), "{written}");
    assert!(!written.contains("unused") && !written.contains("theirs") && !written.contains("THEIRS"), "{written}");
}

#[test]
fn names_that_rattle_keeps_get_an_underscore_and_their_symbol() {
    let header = "int match(int fn, int self); int renamed(void) __asm__(\"real\"); struct type { int in; };";
    let text = rattle(header);
    assert!(text.contains("    #[link_name = \"match\"]\n    pub fn match_(fn_: c_int, self_: c_int) -> c_int;\n"), "{text}");
    assert!(text.contains("    #[link_name = \"real\"]\n    pub fn renamed() -> c_int;\n"), "{text}");
    assert!(text.contains("pub struct type_ {\n    pub in_: c_int,\n}"), "{text}");
    // macOS puts an underscore before every name, and a label has it.
    has("#define __USER_LABEL_PREFIX__ _\nint renamed(void) __asm(\"_real\");", "#[link_name = \"real\"]");
}

#[test]
fn a_declaration_that_cannot_be_read_does_not_take_its_neighbors() {
    let written = module("int before(void);\nunknown_t broken(int a, (;[)}) { x; }\nint after(void);\n_Noreturn void stop(void);");
    assert!(written.rattle.contains("pub fn before()") && written.rattle.contains("pub fn stop() -> !;"), "{}", written.rattle);
    assert!(written.left_out.iter().any(|(name, reason)| name == "line 2" && reason.contains("`unknown_t`")), "{:?}", written.left_out);
    let deep = format!("int {}b{};\nint after(void);", "(*".repeat(200), ")".repeat(200));
    let written = module(&deep);
    assert!(written.left_out.iter().any(|(_, reason)| reason.contains("nested too deeply")), "{:?}", written.left_out);
    has(&deep, "pub fn after() -> c_int;");
}

/// The lines of the module that start so.
fn lines(header: &str, start: &str) -> Vec<String> {
    rattle(header).lines().map(|line| line.trim_start().to_string()).filter(|line| line.starts_with(start)).collect()
}

/// The value that a macro of this text gets, and its type in C.
fn value(text: &str) -> Option<(i128, &'static str)> {
    let source = lex::read(&format!("typedef struct {{ char a; int b; }} pair; struct unknown;\n#define IT {text}"));
    let header = parse::read(&source);
    let (found, _) = parse::evaluate(source.macros[0].body.clone(), header);
    found.map(|found| (found.number, ["int", "unsigned", "long", "unsigned long"][found.unsigned as usize + 2 * found.long as usize]))
}

#[test]
fn a_literal_gets_the_first_type_that_holds_it() {
    for (text, wanted) in [
        ("0", Some((0, "int"))),
        ("2147483647", Some((2147483647, "int"))),
        ("2147483648", Some((2147483648, "long"))),
        ("0x7fffffff", Some((0x7fffffff, "int"))),
        ("0x80000000", Some((0x80000000, "unsigned"))),
        ("0X100000000", Some((0x100000000, "long"))),
        ("0x8000000000000000", Some((1 << 63, "unsigned long"))),
        ("037777777777", Some((0xffffffff, "unsigned"))),
        ("0b101", Some((5, "int"))),
        ("1u", Some((1, "unsigned"))),
        ("4294967296U", Some((1 << 32, "unsigned long"))),
        ("1L", Some((1, "long"))),
        ("1ll", Some((1, "long"))),
        ("1ul", Some((1, "unsigned long"))),
        ("1LU", Some((1, "unsigned long"))),
        ("1ull", Some((1, "unsigned long"))),
        ("1llu", Some((1, "unsigned long"))),
        ("1'000", Some((1000, "int"))),
        // No type of C has it, or C has no such literal.
        ("9223372036854775808", None),
        ("0x10000000000000000", None),
        ("1lul", None),
        ("08", None),
        ("12ab", None),
    ] {
        assert_eq!(value(text), wanted, "{text}");
    }
}

#[test]
fn every_operator_has_cs_value_and_type() {
    for (text, wanted) in [
        ("2 == 2", Some((1, "int"))),
        ("2 != 2", Some((0, "int"))),
        ("2l < 2l", Some((0, "int"))),
        ("2 > 1", Some((1, "int"))),
        ("2 > 2", Some((0, "int"))),
        ("2 <= 2", Some((1, "int"))),
        ("3 <= 2", Some((0, "int"))),
        ("2 >= 2", Some((1, "int"))),
        ("1 >= 2", Some((0, "int"))),
        ("5 && 0", Some((0, "int"))),
        ("5l && 6", Some((1, "int"))),
        ("5 || 0", Some((1, "int"))),
        ("0 || 0", Some((0, "int"))),
        ("6 | 3", Some((7, "int"))),
        ("6 ^ 3", Some((5, "int"))),
        ("6 & 3", Some((2, "int"))),
        ("6 - 7", Some((-1, "int"))),
        ("6u - 7", Some((4294967295, "unsigned"))),
        ("6 * 7l", Some((42, "long"))),
        ("7 % 4", Some((3, "int"))),
        ("7 % 0", None),
        ("7 / 0", None),
        ("2147483647 * 2", None),
        ("2147483647l * 2", Some((4294967294, "long"))),
        ("1 << 3l", Some((8, "int"))),
        ("1l << 40", Some((1 << 40, "long"))),
        ("1u << 40l", None),
        ("5u > -1", Some((0, "int"))),
        ("1 << -1", None),
        ("1l << 64", None),
        ("-8 >> 1", Some((-4, "int"))),
        ("-8 << 1", None),
        ("0x80000000 << 1", Some((0, "unsigned"))),
        ("-1u", Some((4294967295, "unsigned"))),
        ("-(-2147483647 - 1)", None),
        ("~5", Some((-6, "int"))),
        ("~5u", Some((4294967290, "unsigned"))),
        ("+5", Some((5, "int"))),
        ("!5l", Some((0, "int"))),
        ("1 ? 2 : 3u", Some((2, "unsigned"))),
        ("1 ? -1 : 3u", Some((4294967295, "unsigned"))),
        ("0 ? 2 : 3l", Some((3, "long"))),
        ("0 ? 2l : 3", Some((3, "long"))),
        ("0 ? 1u : -1l", Some((-1, "long"))),
        ("0 ? 1 : 0 ? 2 : 3", Some((3, "int"))),
        ("1 = 2", None),
        ("1 2", None),
        ("(1", None),
        ("nothing", None),
    ] {
        assert_eq!(value(text), wanted, "{text}");
    }
}

#[test]
fn operators_bind_as_in_c() {
    for (text, wanted) in [
        ("1 || 0 && 0", 1),
        ("0 && 1 | 1", 0),
        ("7 ^ 2 | 7", 7),
        ("3 ^ 1 & 0", 3),
        ("2 & 2 == 2", 0),
        ("3 == 2 < 3", 0),
        ("1 < 1 << 1", 1),
        ("1 << 2 + 1", 8),
        ("2 + 3 * 4", 14),
        ("20 / 5 / 2", 2),
        ("20 - 2 * 3 - 1", 13),
        ("(20 - 2) * 3", 54),
        ("!1 + 1", 1),
    ] {
        assert_eq!(value(text), Some((wanted, "int")), "{text}");
    }
}

#[test]
fn a_cast_keeps_the_bits_that_fit() {
    for (text, wanted) in [
        ("(_Bool)5", Some((1, "int"))),
        ("(short)40000", Some((-25536, "int"))),
        ("(unsigned short)-1", Some((65535, "int"))),
        ("(char)127", Some((127, "int"))),
        ("(int)4294967295u", Some((-1, "int"))),
        ("(unsigned)-1", Some((4294967295, "unsigned"))),
        ("(long)-1", Some((-1, "long"))),
        ("(unsigned long)-1", Some((u64::MAX as i128, "unsigned long"))),
        ("(double)1", None),
        ("(float)1", None),
        ("(int *)0", None),
        ("(pair)0", None),
        // The cast is of the 1 alone.
        ("(unsigned char)255 + 1", Some((256, "int"))),
    ] {
        assert_eq!(value(text), wanted, "{text}");
    }
}

#[test]
fn sizeof_is_known_for_every_type_that_is_laid_out() {
    for (text, wanted) in [
        ("sizeof(_Bool)", Some(1)),
        ("sizeof(unsigned char)", Some(1)),
        ("sizeof(short)", Some(2)),
        ("sizeof(int)", Some(4)),
        ("sizeof(float)", Some(4)),
        ("sizeof(double)", Some(8)),
        ("sizeof(long long)", Some(8)),
        ("sizeof(int (*)(void))", Some(8)),
        ("sizeof(short[3][5])", Some(30)),
        ("sizeof(pair)", Some(8)),
        ("_Alignof(pair)", Some(4)),
        ("__alignof__(short[8])", Some(2)),
        ("sizeof(union { char a[9]; int b; })", Some(12)),
        ("sizeof(struct { char a; long b; char c; })", Some(24)),
        ("sizeof(enum { ONE })", Some(4)),
        ("sizeof(void)", None),
        ("sizeof(struct unknown)", None),
        ("sizeof(1)", None),
    ] {
        assert_eq!(value(text), wanted.map(|size| (size, "unsigned long")), "{text}");
    }
}

#[test]
fn an_escape_is_its_byte_and_a_character_that_compilers_differ_on_has_no_value() {
    for (text, wanted) in [
        (r"'A'", Some(65)),
        (r"'\t'", Some(9)),
        (r"'\n'", Some(10)),
        (r"'\r'", Some(13)),
        (r"'\a'", Some(7)),
        (r"'\b'", Some(8)),
        (r"'\f'", Some(12)),
        (r"'\v'", Some(11)),
        (r"'\e'", Some(27)),
        (r"'\\'", Some(92)),
        (r"'\''", Some(39)),
        (r"'\?'", Some(63)),
        (r"'\0'", Some(0)),
        (r"'\101'", Some(65)),
        (r"'\x4a'", Some(74)),
        (r"'\377'", None),
        (r"'\400'", None),
        (r"'\x'", None),
        (r"'\x100'", None),
        (r"'\q'", None),
        (r"'ab'", None),
        (r"L'a'", None),
        (r"u8'a'", None),
    ] {
        assert_eq!(value(text), wanted.map(|value| (value, "int")), "{text}");
    }
    // The fourth digit is a character of its own, and so is what follows a \x.
    has(r#"#define T "\1012\x4g\"\\""#, r#"pub const T: &[u8; 7] = b"A2\x04g\"\\\0";"#);
    assert!(lines("#define T \"a\" L\"b\"\n#define V \"\\q\"", "pub const").is_empty());
    // The letter before a quote is a part of the literal, and no macro.
    for letter in ["L", "u", "U", "u8"] {
        assert!(lines(&format!("#define {letter}\n#define T {letter}\"b\""), "pub const").is_empty(), "{letter}");
    }
}

#[test]
fn a_float_is_written_with_its_type_and_digits() {
    for (text, wanted) in [
        ("1.", "c_double = 1.0;"),
        (".25", "c_double = 0.25;"),
        ("1.5F", "c_float = 1.5;"),
        ("1e5", "c_double = 1.0e5;"),
        ("1E+5f", "c_float = 1.0e+5;"),
        ("2.5e-3", "c_double = 2.5e-3;"),
        ("((-2.5))", "c_double = -2.5;"),
        ("(-(2.5))", ""),
        ("1.5l", ""),
        ("0x1p3", ""),
        ("0x1.8p3", ""),
        ("1.5 + 1", ""),
        ("0x1e", "c_int = 30;"),
    ] {
        let found = lines(&format!("#define IT {text}"), "pub const IT: ");
        assert_eq!(found.first().map_or("", |line| &line["pub const IT: ".len()..]), wanted, "{text}");
    }
}

#[test]
fn a_macro_counts_as_it_was_last_defined() {
    let header = "#define LATE 1\n#define FIRST 1\n#undef LATE\n# define  LATE FIRST + 1\n#define FIRST 5\n#define WAS 1\n#define WAS(x) x\n#define SPACED (2)";
    assert_eq!(lines(header, "pub const"), ["pub const LATE: c_int = 6;", "pub const FIRST: c_int = 5;", "pub const SPACED: c_int = 2;"]);
    // A constant or a function that has the name already is not written twice.
    let header = "enum { ONE = 1 };\nint two(void);\n#define ONE ONE\n#define two 2\n#define THREE (ONE + 2)";
    assert_eq!(lines(header, "pub const"), ["pub const ONE: c_uint = 1;", "pub const THREE: c_int = 3;"]);
    // Macros that name each other end, and so do ones that grow without measure.
    assert!(lines("#define A B\n#define B A", "pub const").is_empty());
    let mut grows = "#define M0 1 + 1\n".to_string();
    for at in 1..12 {
        grows.push_str(&format!("#define M{at} M{} + M{}\n", at - 1, at - 1));
    }
    let found = lines(&grows, "pub const");
    assert_eq!((found.len(), found.last().map(|line| line.as_str())), (8, Some("pub const M7: c_int = 256;")));
}

#[test]
fn a_place_is_the_file_and_line_of_the_last_marker() {
    let text = "# 1 \"a.h\"\nint a(void);\n#define X 1\nbroken_1 x;\n# 9 \"b.h\" 1\nbroken_2 x;\n#line 40 \"a.h\"\n\nbroken_3 x;\n#pragma once\nbroken_4 x;\n";
    let source = lex::read(text);
    assert_eq!(source.files, ["", "a.h", "b.h"]);
    let written = write::module(&source, &|file: &str| file == "a.h", "a.h");
    let places: Vec<&str> = written.left_out.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(places, ["line 3", "line 41", "line 43"]);
}

#[test]
fn a_pack_counts_until_it_is_taken_back() {
    let opaque = |before: &str| {
        let text = rattle(&format!("{before}\nstruct s {{ char a; int b; }};"));
        text.contains("Rattle can't lay it out, since `s` has a `#pragma pack`, so only pointers to it are of use.")
    };
    for packed in ["#pragma pack(4)", "#pragma pack(2)\n#pragma pack(push)", "#pragma pack(1)\n#pragma pack(push, 8)\n#pragma pack(pop)", "#pragma pack(4)\n#pragma pack(push, 1)\n#pragma pack(push, 2)\n#pragma pack(pop)\n#pragma pack(pop)", "# pragma pack(push, 1)"] {
        assert!(opaque(packed), "{packed}");
    }
    for plain in [
        "#pragma pack(8)",
        "#pragma pack(16)",
        "#pragma pack(1)\n#pragma pack()",
        "#pragma pack(push, 1)\n#pragma pack(push, 2)\n#pragma pack(pop)\n#pragma pack(pop)",
        "#pragma pack(1)\n#pragma pack(pop)",
        "#pragma packed(1)",
        "#pragma once",
    ] {
        assert!(!opaque(plain), "{plain}");
    }
}

#[test]
fn every_word_for_a_number_has_its_type() {
    for (c, wanted) in [
        ("signed", "c_int"),
        ("unsigned", "c_uint"),
        ("short int", "c_short"),
        ("int unsigned short", "c_ushort"),
        ("unsigned char", "c_uchar"),
        ("__signed__ char", "c_schar"),
        ("long int", "c_long"),
        ("bool", "bool"),
        ("volatile long const long", "c_longlong"),
        ("register int", "c_int"),
    ] {
        has(&format!("void f({c} x);"), &format!("pub fn f(x: {wanted});"));
    }
    for (c, wanted) in [
        ("size_t", "usize"),
        ("uintptr_t", "usize"),
        ("ssize_t", "isize"),
        ("ptrdiff_t", "isize"),
        ("intptr_t", "isize"),
        ("int8_t", "i8"),
        ("int16_t", "i16"),
        ("int32_t", "i32"),
        ("int64_t", "i64"),
        ("uint8_t", "u8"),
        ("uint16_t", "u16"),
        ("uint32_t", "u32"),
        ("uint64_t", "u64"),
        ("other_t", "other_t"),
    ] {
        has(&format!("typedef long {c}; void f({c} x);"), &format!("pub fn f(x: {wanted});"));
    }
    for (c, reason) in [
        ("__int128", "the type `int128`"),
        ("unsigned __int128", "the type `int128`"),
        ("_Float128", "the type `Float128`"),
        ("_Atomic int", "an `_Atomic` type"),
        ("int _Atomic", "an `_Atomic` type"),
        ("_Atomic(int)", "an `_Atomic` type"),
        ("_BitInt(7)", "`_BitInt`"),
        ("__typeof__(1 + 1)", "`__typeof__`"),
        ("float __complex__", "a complex number"),
    ] {
        left_out(&format!("void f({c} x);"), "f", reason);
    }
}

#[test]
fn a_const_belongs_to_what_it_stands_beside() {
    has("void f(const int *a, int const *b, int *const c, int *const *d, const int *volatile const *e);", "pub fn f(a: *const c_int, b: *const c_int, c: *mut c_int, d: *const *mut c_int, e: *const *const c_int);");
    has("void f(int *restrict a, char *__restrict _Nonnull b);", "pub fn f(a: *mut c_int, b: *mut c_char);");
    has("const char *f(const int **a);", "pub fn f(a: *mut *const c_int) -> *const c_char;");
    has("void f(const int a[], int *const b[2], const int *c[2]);", "pub fn f(a: *const c_int, b: *const *mut c_int, c: *mut *const c_int);");
    // The result's const isn't the pointer's.
    has("void f(int (*a)[2], const int (*b)[2]);", "pub fn f(a: *mut [c_int; 2], b: *const [c_int; 2]);");
}

#[test]
fn a_parameters_array_is_a_pointer_whatever_its_brackets_say() {
    has("void f(int a[static 4], int b[const], int c[restrict static 2], int d[*], int e[2 + 1][5]);", "pub fn f(a: *mut c_int, b: *mut c_int, c: *mut c_int, d: *mut c_int, e: *mut [c_int; 5]);");
    has("void f(int [3], int (int), int ());", "pub fn f(arg1: *mut c_int, arg2: Option<extern \"C\" fn(c_int) -> c_int>, arg3: Option<extern \"C\" fn() -> c_int>);");
    has("void f(int (*p)[]);", "pub fn f(p: *mut c_int);");
    left_out("void f(__attribute__((aligned(16))) int a);", "f", "`aligned`");
    let written = module("struct s { int a[-1]; };\nvoid f(void (*on)(int), ...);");
    assert_eq!(written.left_out.iter().map(|(name, reason)| (name.as_str(), reason.as_str())).collect::<Vec<_>>(), [
        ("f", "it is variadic: declare it by hand for each list of arguments"),
        ("line 1", "an array's length is below 0"),
    ]);
}

#[test]
fn declarations_of_one_function_are_put_together() {
    let header = "void f(); void f(int a) __asm__(\"g\"); __attribute__((noreturn)) void f(); void f();";
    assert_eq!(lines(header, "pub fn"), ["pub fn f(a: c_int) -> !;"]);
    assert_eq!(lines(header, "#[link_name"), ["#[link_name = \"g\"]"]);
    for never in ["[[noreturn]] void f(void);", "__declspec(noreturn) void f(void);", "void f(void) __attribute__((__noreturn__));", "[[_Noreturn]] void f(void);", "void (f)(void) __attribute__((noreturn));"] {
        assert_eq!(lines(never, "pub fn"), ["pub fn f() -> !;"], "{never}");
    }
    // An attribute's arguments are not attributes.
    has("void f(void) __attribute__((section(\"x\"), access(noreturn, aligned)));", "pub fn f();");
    // Without the macro of macOS, a label is the symbol as it is.
    has("void f(void) __asm(\"_real\");", "#[link_name = \"_real\"]");
    has("void f(void) __asm(\"re\" \"al\");", "#[link_name = \"real\"]");
    left_out("void f(void) __asm(\"\");", "f", "its symbol");
    left_out("inline int f(void);", "f", "inline or static");
}

#[test]
fn what_declares_nothing_is_passed_over() {
    let header = ";;_Static_assert(sizeof(int) == 4, \"int\"); __asm__(\"nop\"); int; struct s { ; _Static_assert(1, \"\"); int a;; };\nstruct s f(void) { if (1) { return (struct s) { 2 }; } }\nint x = f((1, 2), 3), y[] = { 1, 2 }, g(void);";
    let written = module(header);
    let left: Vec<&str> = written.left_out.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(left, ["x", "y"], "{:?}", written.left_out);
    assert!(written.rattle.contains("pub struct s {\n    pub a: c_int,\n}"), "{}", written.rattle);
    assert_eq!(lines(header, "pub fn"), ["pub fn f() -> s;", "pub fn g() -> c_int;"]);
    assert_eq!(lines("unknown_t broken(int a) { x; }\nint after(void);", "pub fn"), ["pub fn after() -> c_int;"]);
    let written = module("int (^block)(int);\nint a(void);\nint b(void)");
    assert!(written.left_out.contains(&("line 1".to_string(), "a block".to_string())), "{:?}", written.left_out);
    assert!(written.left_out.contains(&("line 3".to_string(), "expected `;`, and found the end".to_string())), "{:?}", written.left_out);
    assert!(written.rattle.contains("pub fn a()"), "{}", written.rattle);
}

#[test]
fn an_enum_has_the_type_that_compilers_choose() {
    for (names, wanted) in [
        ("A = 4294967295", "c_uint"),
        ("A = 4294967296", "c_ulong"),
        ("A = -1, B = 2147483647", "c_int"),
        ("A = -1, B = 2147483648", "c_long"),
        ("A = -2147483649", "c_long"),
        ("A = 1,", "c_uint"),
        ("A __attribute__((deprecated)) = 3, B", "c_uint"),
    ] {
        has(&format!("enum e {{ {names} }};"), &format!("pub type e = {wanted};"));
    }
    // The number after the largest unsigned int is a long, and not 0 again.
    assert_eq!(lines("enum e { A = 4294967295u, B, C };", "pub const"), ["pub const A: e = 4294967295;", "pub const B: e = 4294967296;", "pub const C: e = 4294967297;"]);
    assert_eq!(lines("enum e { A = 2147483647, B };", "pub const"), ["pub const A: e = 2147483647;", "pub const B: e = 2147483648;"]);
    for (body, reason) in [
        ("{ A = 0xffffffffffffffff, B }", "the value of `B` is too large"),
        ("{ A B }", "expected `,` or `}`, and found `B`"),
        ("{ 1 }", "expected a constant's name, and found `1`"),
        (": void { A }", "an enum's type isn't an integer"),
    ] {
        assert_eq!(module(&format!("enum e {body};")).left_out, [("line 1".to_string(), reason.to_string())], "{body}");
    }
}

#[test]
fn a_struct_holds_only_what_c_puts_into_it() {
    // An enum declares its constants there, and a struct with a tag is only declared, too.
    has("struct s { enum { ONE = 1 }; struct t { long a; }; union { int b; float c; }; };", "pub const ONE: c_uint = 1;");
    assert_eq!(lines("struct s { enum { ONE = 1 }; struct t { long a; }; union { int b; float c; }; };", "pub __bindgen_anon"), ["pub __bindgen_anon_1: s__bindgen_ty_1,"]);
    // No struct holds itself, and none holds one that comes later.
    for header in ["struct s { struct s in; };", "struct t; struct s { struct t in[2]; }; struct t { struct s in; };"] {
        let text = rattle(header);
        assert!(text.contains("`s` has a field whose type isn't defined before it"), "{text}");
    }
    has("struct s { struct s *next; };", "pub next: *mut s,");
}

#[test]
fn a_typedef_may_be_repeated() {
    assert_eq!(lines("typedef int a; typedef a b; typedef a a; typedef b a; b f(a x);", "pub "), ["pub type a = c_int;", "pub type b = a;", "pub fn f(x: a) -> b;"]);
}

#[test]
fn a_name_that_the_module_uses_itself_gets_an_underscore() {
    has("typedef float c_float; void f(c_float x);", "pub type c_float_ = c_float;");
    has("typedef int Option; void f(Option x);", "pub fn f(x: Option_);");
    has("void f(int _, int a$b, int yield, int Self);", "pub fn f(__: c_int, a_b: c_int, yield_: c_int, Self_: c_int);");
    has("enum { match = 1 };", "pub const match_: c_uint = 1;");
    has("typedef unsigned char u8; void f(u8 x);", "pub fn f(x: c_uchar);");
    has("typedef int bool_t; typedef struct u32 { int a; } u32; void f(u32 *x);", "pub fn f(x: *mut u32_);");
}

#[test]
fn a_type_that_is_only_declared_is_opaque() {
    let text = rattle("struct s; union u; typedef struct t t; void f(struct s *a, union u *b, t *c);");
    for name in ["s", "u", "t"] {
        let wanted = format!("/// The header doesn't define it, so only pointers to it are of use.\n#[repr(C)]\npub struct {name} {{\n    _private: [u8; 0],\n}}\n");
        assert_eq!(text.matches(&wanted).count(), 1, "{text}");
    }
    has("typedef long double wide; void f(wide *a, wide (*b)[2]);", "pub fn f(a: *mut c_void, b: *mut c_void);");
    left_out("typedef long double wide;\nvoid wider(wide by);", "wider", "a `long double`");
    for (header, name, reason) in [
        ("typedef long double wide;", "wide", "it has a `long double`"),
        ("typedef __attribute__((aligned(16))) int wide;", "wide", "it has the attribute `aligned`"),
    ] {
        assert_eq!(module(header).left_out, [(name.to_string(), reason.to_string())], "{header}");
    }
    let twice = module("typedef long double wide; typedef wide wider;").left_out;
    assert_eq!(twice.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["wide", "wider"]);
}

#[test]
fn what_registers_would_hold_otherwise_is_not_passed_by_value() {
    for body in ["struct s { };", "struct s { int n; int data[]; };", "struct s { union { int a; } in[2]; };", "union s { int a; };"] {
        let word = &body[..body.find(' ').unwrap()];
        left_out(&format!("{body}\n{word} s make(void);"), "make", "by value");
        left_out(&format!("{body}\nvoid put(int a, {word} s b);"), "put", "by value");
    }
    has("struct s { int a[2]; }; struct s f(struct s x);", "pub fn f(x: s) -> s;");
}

#[test]
fn the_check_asserts_what_was_laid_out() {
    let check = module("struct s { char a; short b[3]; struct { long c; }; char data[]; };\nunion u { char a; int b; };\n#define LOW (-5)\n#define BIG 0xffffffffffffffff\n#define ONE 1l\n#define TWO 2u\n#define ODD \"ab\"\nenum e { E };").check;
    for wanted in [
        "sizeof(struct s) == 16, \"the size of struct s\"",
        "__alignof__(struct s) == 8, \"the alignment of struct s\"",
        "__builtin_offsetof(struct s, a) == 0, \"the place of a in struct s\"",
        "__builtin_offsetof(struct s, b) == 2, \"the place of b in struct s\"",
        "sizeof(((struct s *)0)->b) == 6, \"the size of b in struct s\"",
        "__builtin_offsetof(struct s, data) == 16, \"the place of data in struct s\"",
        "sizeof(((struct s *)0)->data[0]) == 1, \"the size of data[0] in struct s\"",
        "sizeof(enum e) == 4, \"the size of enum e\"",
        "sizeof(union u) == 4, \"the size of union u\"",
        "__builtin_offsetof(union u, b) == 0, \"the place of b in union u\"",
        "(LOW) == (-4 - 1), \"LOW\"",
        "(BIG) == 18446744073709551615ul, \"BIG\"",
        "(ONE) == 1l, \"ONE\"",
        "(TWO) == 2u, \"TWO\"",
        "sizeof(ODD) == 3, \"ODD\"",
    ] {
        assert!(check.lines().any(|line| line == format!("_Static_assert({wanted});")), "{wanted} in\n{check}");
    }
}

#[test]
fn the_module_reads_as_one_written_by_hand() {
    assert_eq!(
        rattle("int one(void);\nint x;"),
        "//! Made by bindgen from `a.h`. Change the header, and not this file.\n//!\n//! Left out:\n//! - `x`: Rattle can't name a variable of foreign code.\n\n#![allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]\n\nuse std::ffi::c_int;\n\nunsafe extern \"C\" {\n    pub fn one() -> c_int;\n}\n"
    );
    let text = rattle("void f(long a, int b);\n#define A 1\nstruct s { _Bool on; };");
    assert!(text.ends_with("\n\nuse std::ffi::{c_int, c_long};\n\npub const A: c_int = 1;\n\n#[repr(C)]\n#[derive(Clone, Copy)]\npub struct s {\n    pub on: bool,\n}\n\nunsafe extern \"C\" {\n    pub fn f(a: c_long, b: c_int);\n}\n"), "{text}");
    assert!(!rattle("struct s { _Bool on; };").contains("use std::ffi"));
    for (number, of) in [("1", "c_int"), ("1u", "c_uint"), ("1l", "c_long"), ("1ul", "c_ulong"), ("1.0", "c_double")] {
        assert!(rattle(&format!("#define A {number}")).contains(&format!("use std::ffi::{of};\n\npub const A: {of} = 1")), "{number}");
    }
    // A line of more than 120 characters is broken.
    let name = |length: usize| "n".repeat(length);
    for (length, whole) in [(98, true), (99, false)] {
        let text = rattle(&format!("void f(int {});", name(length)));
        let line = format!("    pub fn f({}: c_int);\n", name(length));
        assert_eq!(text.contains(&line), whole, "{text}");
        assert_eq!(text.contains(&format!("    pub fn f(\n        {}: c_int,\n    );\n", name(length))), !whole, "{text}");
        assert_eq!(line.len() <= 121, whole);
    }
}

#[test]
fn the_command_line_ends_with_the_compilers_arguments() {
    let words = |line: &str| line.split(' ').map(|word| word.to_string()).collect::<Vec<String>>();
    let (options, output) = run::arguments(&words("a.h -o a.rs --allowlist-file b.h -- -I x")).ok().unwrap();
    assert_eq!((options.header.as_str(), output.as_deref()), ("a.h", Some("a.rs")));
    assert_eq!((options.allowlist.len(), options.compiler.len()), (1, 2));
    let (options, output) = run::arguments(&words("--output a.rs a.h")).ok().unwrap();
    assert_eq!((options.header.as_str(), output.as_deref()), ("a.h", Some("a.rs")));
    for wrong in ["-o a.rs", "a.h b.h", "a.h -o", "a.h --what", "--what"] {
        assert!(run::arguments(&words(wrong)).is_err(), "{wrong}");
    }
    assert!(run::ends_with("b.h", "b.h") && run::ends_with(r"C:\include\b.h", "b.h"));
    assert!(run::ends_with("/usr/include/b.h", "b.h") && !run::ends_with("/usr/include/lib.h", "b.h"));
}

/// What the tests with a C compiler read.
#[cfg(unix)]
const SAMPLE: &str = "#include <stddef.h>
#include <stdint.h>
#define SCALE (1 << 3)
#define GREETING \"hello\"
typedef struct { char tag; double x, y; } point;
struct shape { point corners[2]; const char *name; uint8_t kind; union { int32_t i; double d; } extra; struct { short a, b; }; };
typedef int (*compare)(const void *, const void *);
enum order { FIRST, LAST = 9 };
double span(point p, float by);
size_t name_length(const struct shape *of);
int smaller(int a, int b, compare by);
enum order last(void);
";

#[cfg(unix)]
#[test]
fn the_c_compiler_agrees_with_every_layout_and_constant() {
    let folder = folder("agrees");
    let written = run::generate(&options(&folder, SAMPLE, &[])).unwrap();
    assert!(written.left_out.is_empty(), "{:?}", written.left_out);
    for needed in ["sizeof(struct shape) == ", "offsetof(struct shape, extra) == ", "(SCALE) == 8", "LAST == 9,", "sizeof(GREETING) == 6"] {
        assert!(written.check.contains(needed), "{needed} in {}", written.check);
    }
    // The flag packs every struct, and nothing in the header says so.
    let error = run::generate(&options(&folder, SAMPLE, &["-fpack-struct=1"])).err().unwrap();
    assert!(error.contains("doesn't agree") && error.contains("the size of point"), "{error}");
    // The flag makes the enum one byte, and only the element of the array shows it.
    let short_enums = "struct a { long n; enum { A, B } data[]; };\n";
    let error = run::generate(&options(&folder, short_enums, &["-fshort-enums"])).err().unwrap();
    assert!(error.contains("doesn't agree") && error.contains("the size of data[0] in struct a"), "{error}");
    let error = run::generate(&options(&folder, "#include <missing.h>\n", &[])).err().unwrap();
    assert!(error.contains("can't read the header"), "{error}");
    let error = run::generate(&options(&folder, "#error the first\n#error the second\n", &[])).err().unwrap();
    assert!(error.contains("the first") && error.contains("the second"), "{error}");
    let missing = Options { header: folder.join("none.h").display().to_string(), allowlist: Vec::new(), compiler: Vec::new() };
    let error = run::generate(&missing).err().unwrap();
    assert!(error.contains("none.h: no such file"), "{error}");
    fs::remove_dir_all(&folder).unwrap();
}

#[cfg(unix)]
#[test]
fn an_array_without_a_length_has_its_place_and_its_element_checked() {
    let folder = folder("flexible");
    let header = "struct packet { long id; char kind; char data[]; };\ntypedef char payload[];\nstruct message { long id; payload data; };\nint send_packet(const struct packet *p);\n";
    let written = run::generate(&options(&folder, header, &[])).unwrap();
    assert!(written.rattle.contains("pub data: [c_char; 0],"), "{}", written.rattle);
    assert!(written.rattle.contains("pub fn send_packet(p: *const packet) -> c_int;"), "{}", written.rattle);
    for tag in ["struct packet", "struct message"] {
        assert!(written.check.contains(&format!("offsetof({tag}, data)")), "the place of data in {tag}: {}", written.check);
        assert!(written.check.contains(&format!("sizeof((({tag} *)0)->data[0]) == 1")), "the size of data[0] in {tag}: {}", written.check);
    }
    fs::remove_dir_all(&folder).unwrap();
}

#[cfg(unix)]
#[test]
fn a_header_of_includes_alone_asks_for_the_files_that_declare() {
    let folder = folder("umbrella");
    fs::write(folder.join("inner.h"), "int inside(void);\n").unwrap();
    let macros = run::generate(&options(&folder, "#define ONLY 1\n", &[])).unwrap();
    assert!(macros.rattle.contains("pub const ONLY: c_int = 1;"), "{}", macros.rattle);
    let mut options = options(&folder, "#define GUARD\n#include \"inner.h\"\n", &[]);
    let error = run::generate(&options).err().unwrap();
    assert!(error.contains("--allowlist-file") && error.contains("inner.h"), "{error}");
    options.allowlist = vec!["inner.h".to_string()];
    assert!(run::generate(&options).unwrap().rattle.contains("pub fn inside() -> c_int;"));
    options.allowlist = vec!["other.h".to_string()];
    let error = run::generate(&options).err().unwrap();
    assert!(error.contains("doesn't include other.h"), "{error}");
    fs::remove_dir_all(&folder).unwrap();
}

/// Builds C's side with the C compiler and a caller of the written module with rustc, and runs them.
#[cfg(all(unix, panic = "unwind"))]
#[test]
fn a_program_calls_c_through_the_written_module() {
    use std::process::Command;
    let folder = folder("calls");
    let written = run::generate(&options(&folder, SAMPLE, &[])).unwrap();
    fs::write(folder.join("sample.rs"), &written.rattle).unwrap();
    fs::write(
        folder.join("sample.c"),
        "#include \"sample.h\"
#include <string.h>
double span(point p, float by) { return p.tag == 'p' ? (p.x + p.y) * by : -1; }
size_t name_length(const struct shape *of) { return of->kind == 3 && of->extra.d == 2.5 && of->b == -7 && of->corners[1].y == 4 ? strlen(of->name) : 0; }
int smaller(int a, int b, compare by) { return by ? (by(&a, &b) < 0 ? a : b) : -1; }
enum order last(void) { return LAST; }
",
    )
    .unwrap();
    fs::write(
        folder.join("main.rs"),
        "mod sample;
use sample::*;
use std::ffi::{c_int, c_void};
extern \"C\" fn by_value(a: *const c_void, b: *const c_void) -> c_int {
    unsafe { *a.cast::<c_int>() - *b.cast::<c_int>() }
}
fn main() {
    let at = |x, y| point { tag: b'p' as _, x, y };
    let shape = shape {
        corners: [at(1.0, 2.0), at(3.0, 4.0)],
        name: GREETING.as_ptr().cast(),
        kind: 3,
        extra: shape__bindgen_ty_1 { bytes: [2.5f64.to_bits()] },
        __bindgen_anon_1: shape__bindgen_ty_2 { a: 1, b: -7 },
    };
    unsafe {
        assert_eq!(span(at(1.5, 2.0), 2.0), 7.0);
        assert_eq!(name_length(&shape), 5);
        assert_eq!(smaller(4, SCALE, Some(by_value)), 4);
        assert_eq!(smaller(4, SCALE, None), -1);
        assert_eq!(last(), LAST);
    }
}
",
    )
    .unwrap();
    for (program, words) in [("cc", ["-c", "sample.c", "-o", "sample.o"].as_slice()), ("rustc", ["--edition=2024", "-Clink-arg=sample.o", "main.rs", "-o", "main"].as_slice())] {
        let done = Command::new(program).args(words).current_dir(&folder).output().unwrap();
        assert!(done.status.success(), "{program}: {}", String::from_utf8_lossy(&done.stderr));
    }
    let done = Command::new(folder.join("main")).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    fs::remove_dir_all(&folder).unwrap();
}
