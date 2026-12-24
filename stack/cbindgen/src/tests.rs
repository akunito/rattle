// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(all(unix, panic = "unwind"))]
use std::process::Command;

use crate::names::{self, Crate};
use crate::run;
use crate::write::{self, Written};

/// The crate whose files are these, the root first.
fn read(files: &[(&str, &str)]) -> Result<Crate, String> {
    let files: BTreeMap<PathBuf, String> = files.iter().map(|(name, text)| (PathBuf::from(name), text.to_string())).collect();
    names::read_crate(Path::new("src/lib.rs"), &|file: &Path| Ok(files.get(file).cloned()))
}

fn header_of(files: &[(&str, &str)]) -> Written {
    write::header(&read(files).unwrap(), "sample")
}

fn header(source: &str) -> String {
    let written = header_of(&[("src/lib.rs", source)]);
    assert!(written.left_out.is_empty(), "{:?}", written.left_out);
    written.header
}

#[track_caller]
fn has(header: &str, line: &str) {
    assert!(header.lines().any(|found| found.trim_start() == line), "no line {line} in:\n{header}");
}

/// The declaration of `f`, an exported function with these parameters and this result.
fn declared(signature: &str) -> String {
    let source = format!("{TYPES}\n#[unsafe(no_mangle)]\npub extern \"C\" fn f{signature} {{ loop {{}} }}\n");
    let text = header(&source);
    text.lines().find(|line| line.ends_with(");") && line.contains("f(")).unwrap_or(&text).to_string()
}

/// `f` with this signature is left out for `reason`.
#[track_caller]
fn left_out(signature: &str, reason: &str) {
    let written = header_of(&[("src/lib.rs", &format!("{TYPES}\n#[unsafe(no_mangle)]\npub extern \"C\" fn f{signature} {{ loop {{}} }}\n"))]);
    assert!(written.left_out.len() == 1 && written.left_out[0].1.contains(reason), "{:?}", written.left_out);
    assert!(!written.header.contains("f(") && written.header.contains("\n * - `f`: "), "{}", written.header);
}

const TYPES: &str = "
use std::ffi::{c_char, c_int, c_long, c_void};
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::ptr::NonNull;
#[repr(C)] #[derive(Clone, Copy)] pub struct Pair { a: u8, b: f64 }
pub struct Hidden { list: Vec<u8> }
#[repr(C)] pub struct Of<T> { it: T }
#[repr(C)] pub struct Holds { it: Hidden }
#[repr(C)] pub struct Text { length: usize, bytes: [u8] }
#[repr(C)] pub struct Empty {}
#[repr(C, align(64))] pub struct Aligned { a: u8 }
#[repr(C)] pub union Either { a: u8, b: u32 }
#[repr(u8)] pub enum Shape { Dot, Circle(f32) }
#[repr(transparent)] pub struct Handle<'a>(NonNull<Hidden>, PhantomData<&'a Hidden>);
type Call = extern \"C\" fn(c_int) -> *const c_char;
type Bytes = [u8];
";

#[test]
fn numbers_and_pointers_have_their_types_in_c() {
    for (signature, wanted) in [
        ("(a: u8, b: i16, c: u32, d: i64)", "void f(uint8_t a, int16_t b, uint32_t c, int64_t d);"),
        ("(a: usize, b: isize, c: bool, d: char)", "void f(size_t a, ptrdiff_t b, bool c, uint32_t d);"),
        ("(a: f32, b: f64) -> c_long", "long f(float a, double b);"),
        ("(a: std::ffi::c_uint) -> core::ffi::c_uchar", "unsigned char f(unsigned int a);"),
        ("() -> i128", "__int128 f(void);"),
        ("() -> !", "void f(void);"),
        ("(a: *const c_char, b: *mut c_void)", "void f(const char *a, void *b);"),
        ("(a: *const *mut u8, b: *mut *const u8)", "void f(uint8_t *const *a, const uint8_t **b);"),
        ("<'a>(a: &'a Pair, b: &'a mut Pair) -> &'a u8", "const uint8_t *f(const Pair *a, Pair *b);"),
        ("(a: NonNull<Pair>, b: Option<NonNull<Pair>>, c: Option<&Pair>)", "void f(Pair *a, Pair *b, const Pair *c);"),
        ("(a: *const [[u8; 3]; 2], b: &mut MaybeUninit<Pair>)", "void f(const uint8_t (*a)[2][3], Pair *b);"),
        ("(a: Pair, b: Handle<'_>, c: Option<Handle<'_>>) -> Pair", "Pair f(Pair a, Hidden *b, Hidden *c);"),
        ("(a: &[c_char], b: &mut [Pair])", "void f(const char *a, size_t a_len, Pair *b, size_t b_len);"),
        ("(a: &[u8], a_len: u8)", "void f(const uint8_t *a, size_t a_len, uint8_t a_len_);"),
        ("(a_len: u8, a: &[u8])", "void f(uint8_t a_len, const uint8_t *a, size_t a_len_);"),
        ("(_: u8, mut b: u8, (c, d): &(u8, u8))", "void f(uint8_t arg1, uint8_t b, const void *arg3);"),
        ("(a: *const Vec<u8>, b: *mut (u8, u8), c: &())", "void f(const void *a, void *b, const void *c);"),
    ] {
        assert_eq!(declared(signature), wanted, "{signature}");
    }
}

#[test]
fn a_function_pointer_is_declared_from_the_inside_out() {
    for (signature, wanted) in [
        ("(a: Call, b: Option<Call>)", "void f(const char *(*a)(int arg1), const char *(*b)(int arg1));"),
        ("(a: Option<unsafe extern \"C\" fn(at: *mut c_void, &[u8])>)", "void f(void (*a)(void *at, const uint8_t *arg2, size_t arg2_len));"),
        ("(a: &Call, b: *mut Call)", "void f(const char *(*const *a)(int arg1), const char *(**b)(int arg1));"),
        ("() -> Call", "const char *(*f(void))(int arg1);"),
        ("(a: extern \"C\" fn(&Hidden))", "void f(void (*a)(const Hidden *arg1));"),
        ("(a: &[Call; 2])", "void f(const char *(*const (*a)[2])(int arg1));"),
    ] {
        assert_eq!(declared(signature), wanted, "{signature}");
    }
}

#[test]
fn what_has_no_form_in_c_is_left_out_with_its_reason() {
    for (signature, reason) in [
        ("(a: Hidden)", "`Hidden`, which isn't `repr(C)`"),
        ("(a: Of<u8>)", "`Of`, which has a generic parameter"),
        ("(a: Holds)", "`Holds`, which holds `Hidden`"),
        ("(a: Either)", "a union"),
        ("(a: Aligned)", "repr(C, align(64))"),
        ("() -> Shape", "the result has `Shape`, which holds a variant with fields"),
        ("(a: Empty)", "no field"),
        ("(a: Box<u8>)", "`Box`"),
        ("(a: &str)", "a pointer to `str`"),
        ("(a: *const dyn Fn(u8) -> u8, b: u8)", "a pointer to a `dyn`"),
        ("(a: &Text)", "a pointer to `Text`, which ends with a slice"),
        ("(a: *const [u8])", "a pointer to a slice"),
        ("(a: *const Bytes)", "a pointer to a slice"),
        ("(a: &Cell<[u8]>)", "a pointer to a slice"),
        ("(a: &std::path::Path)", "a pointer to `Path`"),
        ("(a: [u8])", "a parameter has a slice"),
        ("() -> &'static [u8]", "a pointer to a slice"),
        ("(a: fn(u8))", "isn't `extern \"C\"`"),
        ("(a: extern \"win64\" fn(u8))", "`extern \"win64\"`"),
        ("(a: Option<u8>)", "an `Option` of something other"),
        ("(a: Option<Option<&u8>>)", "an `Option` of something other"),
        ("(a: [u8; 4])", "an array by value"),
        ("() -> [u8; 4]", "an array by value"),
        ("(a: (u8, u8))", "the tuple `(u8, u8)`"),
        ("(a: ())", "takes no place"),
        ("(a: c_void)", "`c_void` by value"),
        ("(a: other::Thing)", "`other::Thing`, which is another crate's"),
        ("(a: crate::missing::Thing)", "which isn't found"),
        ("<T>(a: *const T)", "a generic parameter"),
        ("(#[cfg(unix)] a: u8)", "cfg(unix)"),
        ("(#[cfg(feature = \"x\")] a: u8)", "cfg(feature=\"x\")"),
    ] {
        left_out(signature, reason);
    }
}

#[test]
fn only_what_is_exported_to_c_is_declared() {
    let written = header_of(&[(
        "src/lib.rs",
        "
        pub extern \"C\" fn inside(a: u8) {}
        #[unsafe(no_mangle)] pub extern \"C\" fn first() {}
        #[no_mangle] extern fn second() {}
        #[unsafe(export_name = \"third\")] unsafe extern \"C\" fn other() {}
        #[unsafe(no_mangle)] pub fn ours() {}
        #[unsafe(no_mangle)] extern \"win64\" fn theirs() {}
        #[cfg(unix)] #[unsafe(no_mangle)] extern \"C\" fn sometimes() {}
        #[cfg_attr(windows, unsafe(no_mangle))] extern \"C\" fn seldom() {}
        #[cfg(windows)] mod windows { #[unsafe(no_mangle)] extern \"C\" fn there() {} }
        #[cfg(windows)] mod absent;
        #[unsafe(export_name = \"a.b\")] extern \"C\" fn dotted() {}
        #[unsafe(no_mangle)] extern \"C\" fn double() {}
        pub struct S;
        impl S { #[unsafe(no_mangle)] pub extern \"C\" fn method() {} #[cfg(test)] #[unsafe(no_mangle)] extern \"C\" fn helper() {} }
        unsafe extern \"C\" { fn imported(); }
        macro_rules! make { () => { #[unsafe(no_mangle)] extern \"C\" fn made() {} } }
        #[cfg(test)] mod tests { #[unsafe(no_mangle)] extern \"C\" fn tested() {} }
        #[cfg(test)] mod more_tests;
        ",
    )]);
    let calls: Vec<&str> = written.header.lines().filter(|line| line.ends_with(");")).collect();
    assert_eq!(calls, ["void first(void);", "void second(void);", "void third(void);"]);
    let names: Vec<&str> = written.left_out.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["ours", "theirs", "sometimes", "seldom", "a.b", "double", "method", "there"]);
    for (name, reason) in [("ours", "isn't `extern"), ("theirs", "win64"), ("sometimes", "cfg(unix)"), ("seldom", "cfg(windows)"), ("there", "cfg(windows)")] {
        assert!(written.left_out.iter().any(|(left, found)| left == name && found.contains(reason)), "{:?}", written.left_out);
    }
}

#[test]
fn a_contract_is_no_part_of_the_signature() {
    let text = header(
        "
        #[unsafe(no_mangle)]
        pub extern \"C\" fn half(n: u32) -> u32
            requires { n ≡ n }
            requires* { n ≡ n }
            ensures { result ≡ n }
        { if n > 1 { n / 2 } else { 0 } }
        #[unsafe(no_mangle)] pub extern \"C\" fn after<'a>(n: &'a u32) -> &'a u32 where 'a: 'a { n }
        ",
    );
    has(&text, "uint32_t half(uint32_t n);");
    has(&text, "const uint32_t *after(const uint32_t *n);");
}

#[test]
fn a_struct_has_its_fields_only_if_c_can_know_them() {
    let text = header(
        "
        #[repr(C)] pub struct Outer { inner: Inner, next: *mut Outer, rows: [[u8; 3]; WIDTH * 2], places: [Place; 2], name: &'static [u8], end: std::marker::PhantomData<u8> }
        const WIDTH: usize = 2;
        #[repr(C)] pub struct Inner(pub u8, f32);
        #[repr(C)] pub struct Place { x: f32 }
        #[repr(C)] pub struct Odd { a: u8, wide: Vec<u8> }
        pub struct Ours { a: u8 }
        #[unsafe(no_mangle)] extern \"C\" fn get(outer: &Outer, odd: &Odd, ours: &Ours) {}
        ",
    );
    has(&text, "uint8_t rows[4][3];");
    has(&text, "Place places[2];");
    has(&text, "const uint8_t *name;");
    has(&text, "size_t name_len;");
    has(&text, "Outer *next;");
    has(&text, "float field1;");
    assert!(!text.contains("end;") && !text.contains("struct Odd {") && !text.contains("struct Ours {"), "{text}");
    assert!(text.contains("since it holds `Vec`. */\ntypedef struct Odd Odd;\n"), "{text}");
    // What a struct holds comes before it.
    assert!(text.find("struct Inner {").unwrap() < text.find("struct Outer {").unwrap(), "{text}");
}

#[test]
fn an_enum_is_its_integer_and_its_names() {
    let text = header(
        "
        const FIRST: i8 = -3;
        #[repr(i8)] pub enum Level { Low = FIRST, Mid, /** The most. */ High = 1 + 4 }
        #[repr(u64)] pub enum Big { Small, Large = 1 << 40 }
        #[repr(C)] pub enum Plain { Yes, No }
        #[unsafe(no_mangle)] extern \"C\" fn f(level: Level, big: Big, plain: Plain) {}
        ",
    );
    has(&text, "typedef int8_t Level;");
    has(&text, "Level_Low = -3,");
    has(&text, "Level_Mid = -2,");
    has(&text, "/** The most. */");
    has(&text, "Level_High = 5,");
    has(&text, "#define Big_Large ((Big)1099511627776ull)");
    has(&text, "} Plain;");
}

#[test]
fn a_name_means_what_its_module_says() {
    let root = "
        mod a;
        pub mod b { pub struct Point { hidden: u8 } pub use super::a::inner::Unit as Renamed; pub use self::Point as Own; }
        use a::*;
        use b::{self as c, Renamed};
        type Alias = c::Point;
        #[unsafe(no_mangle)] extern \"C\" fn from_glob(p: Point, u: Renamed) {}
        #[unsafe(no_mangle)] extern \"C\" fn from_alias(p: *const Alias, q: &c::Own) {}
    ";
    let a = "
        #[repr(C)] pub struct Point { x: u8 }
        pub mod inner;
        #[unsafe(no_mangle)] extern \"C\" fn upward(p: crate::a::Point, q: &super::b::Point, r: self::inner::Unit) {}
    ";
    let inner = "
        #[repr(C)] pub struct Unit { u: super::Point }
        #[unsafe(no_mangle)] extern \"C\" fn higher(p: &super::super::b::Point) {}
    ";
    let written = header_of(&[("src/lib.rs", root), ("src/a.rs", a), ("src/a/inner.rs", inner)]);
    assert!(written.left_out.is_empty(), "{:?}", written.left_out);
    let text = written.header;
    has(&text, "void from_glob(Point p, Unit u);");
    // The two types of one name get two.
    has(&text, "void from_alias(const b_Point *p, const b_Point *q);");
    has(&text, "void upward(Point p, const b_Point *q, Unit r);");
    has(&text, "void higher(const b_Point *p);");
    has(&text, "typedef struct b_Point b_Point;");
    // A crate's name isn't taken for the function or the type of that name, and nothing goes round in circles.
    let written = header_of(&[("src/lib.rs", "use log::log; use me::you as me; #[unsafe(no_mangle)] extern \"C\" fn f(a: log, b: me) {}")]);
    assert!(written.left_out[0].1.contains("`log::log`, which is another crate's"), "{:?}", written.left_out);
}

#[test]
fn a_name_that_depends_on_the_system_is_not_guessed() {
    let source = "
        mod a { #[repr(C)] pub struct It { x: u8 } #[repr(C)] pub struct Other { x: u8 } }
        #[cfg(unix)] use a::It;
        #[cfg(windows)] use a::Other as It;
        #[cfg(windows)] use a::*;
        #[unsafe(no_mangle)] extern \"C\" fn f(it: It) {}
        #[unsafe(no_mangle)] extern \"C\" fn g(it: Other) {}
        #[unsafe(no_mangle)] extern \"C\" fn h(it: *const It) {}
        #[cfg(windows)] mod w { #[repr(C)] pub struct In { x: u8 } pub mod deep { #[repr(C)] pub struct Deep { x: u8 } } }
        #[unsafe(no_mangle)] extern \"C\" fn i(it: w::In) {}
        #[unsafe(no_mangle)] extern \"C\" fn j(it: w::deep::Deep) {}
        #[unsafe(no_mangle)] extern \"C\" fn k(it: *const w::In) {}
    ";
    let written = header_of(&[("src/lib.rs", source)]);
    assert_eq!(written.left_out.iter().map(|(name, _)| name.as_str()).collect::<Vec<&str>>(), ["f", "g", "i", "j"]);
    has(&written.header, "void h(const void *it);");
    has(&written.header, "void k(const void *it);");
}

#[test]
fn each_module_has_one_file() {
    let root = "mod a; mod b { mod c; } #[path = \"else/where.rs\"] mod d;";
    let call = |name: &str| format!("#[unsafe(no_mangle)] extern \"C\" fn {name}() {{}}");
    let (a, c, d) = (call("a"), call("c"), call("d"));
    let text = header_of(&[("src/lib.rs", root), ("src/a/mod.rt", &a), ("src/b/c.rt", &c), ("src/else/where.rs", &d)]).header;
    for name in ["a", "c", "d"] {
        has(&text, &format!("void {name}(void);"));
    }
    for (files, reason) in [
        (vec![("src/lib.rs", "mod a;")], "module a: it has no file"),
        (vec![("src/lib.rs", "mod a;"), ("src/a.rs", ""), ("src/a/mod.rs", "")], "module a: both"),
        (vec![("src/lib.rs", "mod a;"), ("src/a.rs", "fn f() { (] }")], "src/a.rs: a `]` closes nothing"),
        (vec![("src/lib.rs", "/* /* */")], "a comment has no end"),
        (vec![("src/lib.rs", "#[path = \"b.rs\"] mod a;")], "module a: no src/b.rs"),
    ] {
        let error = read(&files).err().unwrap_or_default();
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn constants_are_macros_with_their_value_and_width() {
    let text = header(
        "
        /// The most.
        pub const LIMIT: u64 = 1 << 3;
        pub const LEAST: i32 = i32::MIN;
        pub const LOWEST: i64 = -9_223_372_036_854_775_808;
        pub const MIXED: std::ffi::c_int = -(LIMIT as i32) * 2 + 0x10 - 7 % 4;
        pub const CAST: u8 = -1i32 as u8;
        pub const KEPT: u32 = (0xFFu8 >> 4) as u32;
        pub const LEFT: u8 = 10 - 3 - 2;
        pub const BYTE: u8 = 200;
        pub const WIDE: u32 = 4_000_000_000;
        pub const RATE: f32 = -1.5e3;
        pub const WHOLE: f64 = 2f64;
        pub const ON: bool = true;
        const PRIVATE: u8 = 1;
        pub const LOST: u32 = (1 << 9) as u32;
        pub const BITS: u32 = ((128 << 1) >> 1 | 1u8) as u32;
        pub const OVER: u8 = 0xFFu8 << 4;
        pub const NOT: u8 = !0;
        pub const TEXT: &str = \"a\";
        pub const ROUND: u8 = ROUND;
        pub const a: u8 = 1;
        pub const INT32_MAX: i32 = 1;
        pub const NULL: i32 = 1;
        #[unsafe(no_mangle)] extern \"C\" fn f(a: u8) {}
        ",
    );
    let macros: Vec<&str> = text.lines().filter(|line| line.starts_with("#define") && !line.ends_with("_H")).collect();
    assert_eq!(
        macros,
        [
            "#define LIMIT 8ull",
            "#define LEAST (-2147483647 - 1)",
            "#define LOWEST (-9223372036854775807ll - 1)",
            "#define MIXED (-3)",
            "#define CAST 255",
            "#define KEPT 15u",
            "#define LEFT 5",
            "#define BYTE 200",
            "#define WIDE 4000000000u",
            "#define RATE (-1.5e3f)",
            "#define WHOLE 2.0",
            "#define ON true",
        ]
    );
    has(&text, "/** The most. */");
}

#[test]
fn a_comment_cannot_be_ended_by_the_source() {
    let text = header("/// a */ int evil; /* b\n/// c\n#[unsafe(no_mangle)] extern \"C\" fn f(a: &u8) {}");
    assert!(text.contains("/**\n * a * / int evil; / * b\n * c\n *\n * Never null: `a`.\n */\nvoid f(const uint8_t *a);"), "{text}");
    let written = header_of(&[("src/lib.rs", "#[unsafe(export_name = \"a */ int evil; /*\")] extern \"C\" fn f() {}")]);
    assert_eq!(written.header.matches("*/").count(), 3, "{}", written.header);
    let written = header_of(&[("src/lib.rs", "#[unsafe(export_name = \"a\\nb\")] extern \"C\" fn f() {}")]);
    has(&written.header, "* - `a b`: C can't have a function of that name");
}

#[test]
fn names_that_c_keeps_get_an_underscore() {
    let text = header(
        "
        #[repr(C)] pub struct class { r#new: u8, class: u8, int32_t: u8 }
        #[repr(C)] pub struct point { x: u8 }
        #[repr(C)] pub struct spot { x: u8 }
        #[unsafe(no_mangle)] extern \"C\" fn point(template: class, point: point, r#struct: u8) {}
        #[unsafe(no_mangle)] extern \"C\" fn _show(spot: &spot) {}
        ",
    );
    // A parameter would hide the type of its name.
    assert!(text.contains("/** Never null: `spot_`. */\nvoid _show(const spot *spot_);\n"), "{text}");
    has(&text, "void point(class_ template_, point_ point, uint8_t struct_);");
    has(&text, "uint8_t new_;");
    has(&text, "uint8_t class__;");
    has(&text, "uint8_t int32_t_;");
}

#[test]
fn text_that_only_looks_like_code_is_no_code() {
    let text = header(
        "
        // #[unsafe(no_mangle)] extern \"C\" fn a() {}
        /* /* */ #[unsafe(no_mangle)] extern \"C\" fn b() {} */
        const C: &str = \"}} #[unsafe(no_mangle)] extern \\\"C\\\" fn c() {}\";
        const D: &str = r#\"\" } #[unsafe(no_mangle)] extern \"C\" fn d() {}\"#;
        const E: (char, char, u8, &[u8]) = ('}', '\\'', b'{', b\"{\");
        fn g<'a>(it: &'a str) -> impl Fn() + 'a { move || { let _ = (1..2, 1.0, it); } }
        type Big = dyn Fn(u8) -> u8;
        thread_local! { static X: u8 = const { 0 }; }
        static Y: u8 = { 1 };
        #[unsafe(no_mangle)] extern \"C\" fn last() {}
        ",
    );
    assert_eq!(text.lines().filter(|line| line.ends_with(");")).collect::<Vec<&str>>(), ["void last(void);"]);
}

#[test]
fn deep_nesting_ends() {
    let deep = |open: &str, close: &str| format!("{}{}{}", open.repeat(5000), "u8", close.repeat(5000));
    for source in [
        format!("#[unsafe(no_mangle)] extern \"C\" fn f(a: {}) {{}}", deep("&", "")),
        format!("#[unsafe(no_mangle)] extern \"C\" fn f(a: {}) {{}}", deep("(", ")")),
        format!("#[unsafe(no_mangle)] extern \"C\" fn f(a: *const [u8; {}]) {{}}", deep("(", ")").replace("u8", "1")),
    ] {
        let written = header_of(&[("src/lib.rs", &source)]);
        assert_eq!(written.left_out.len() + written.header.matches("\nvoid f(").count(), 1, "{:.60}", source);
    }
    let _ = header_of(&[("src/lib.rs", &format!("use {};", deep("{", "}")))]);
    let _ = header_of(&[("src/lib.rs", &deep("mod a {", "}").replace("u8", ""))]);
}

#[test]
fn modules_that_bring_in_each_other_are_searched_once() {
    let mut source = String::from("pub struct Last; #[unsafe(no_mangle)] extern \"C\" fn f(a: &m0::Last, b: *const m0::Absent) {}\n");
    for module in 0..40 {
        source.push_str(&format!("pub use m{module}::*;\nmod m{module} {{ pub use super::*; "));
        for other in 0..40 {
            source.push_str(&format!("pub use super::m{other}::*; "));
        }
        source.push_str("}\n");
    }
    has(&header(&source), "void f(const Last *a, const void *b);");
}

#[test]
fn a_name_is_found_behind_many_globs() {
    let mut source = String::from("#[unsafe(no_mangle)] extern \"C\" fn f(a: &Last, b: types::c_int) {}\nmod types { pub use std::ffi::*; }\n");
    for module in 0..30 {
        source.push_str(&format!("use m{module}::*; mod m{module} {{ pub struct It{module}; }}\n"));
    }
    source.push_str("use last::*; mod last { pub struct Last; }\n");
    has(&header(&source), "void f(const Last *a, int b);");
    // A path that starts with two colons is another crate's, whatever this one has.
    let source = "mod other { #[repr(C)] pub struct It { x: u8 } } #[unsafe(no_mangle)] extern \"C\" fn f(a: ::other::It) {}";
    let written = header_of(&[("src/lib.rs", source)]);
    assert!(written.left_out[0].1.contains("`other::It`, which is another crate's"), "{:?}", written.left_out);
}

#[test]
fn what_only_the_crate_sees_is_no_macro_and_still_a_field() {
    let text = header(
        "
        #![doc = \"Of the crate.\"]
        pub(crate) const HIDDEN: u8 = 1;
        pub(in crate::a) const INSIDE: u8 = 1;
        pub const SHOWN: u8 = HIDDEN + 1;
        #[repr(C)] pub struct It { pub(crate) a: u8, pub(super) b: u8, pub(in crate::a) c: u8, pub(self) d: u8, pub e: u8 }
        #[unsafe(no_mangle)] pub(crate) extern \"C\" fn f(a: &It) {}
        ",
    );
    assert!(text.contains("struct It {\n    uint8_t a;\n    uint8_t b;\n    uint8_t c;\n    uint8_t d;\n    uint8_t e;\n};\n"), "{text}");
    has(&text, "#define SHOWN 2");
    has(&text, "void f(const It *a);");
    assert!(!text.contains("HIDDEN") && !text.contains("INSIDE") && !text.contains("Of the crate"), "{text}");
}

#[test]
fn a_type_that_is_not_read_hides_no_later_field_or_parameter() {
    for signature in ["(a: *const <Pair as Clone>::It, b: u8)", "(a: &Of<u8>::It, b: u8)", "(a: *const Of<*const <Pair as Clone>::It, u8>, b: u8)"] {
        left_out(signature, "It");
    }
    left_out("(a: *const [<Pair as Clone>::It], b: u8)", "a parameter has `");
    let text = header(
        "
        #[repr(C)] pub struct Late { a: *const <Pair as Clone>::It, b: u8 }
        #[unsafe(no_mangle)] extern \"C\" fn f(a: &Late) {}
        ",
    );
    assert!(text.contains("typedef struct Late Late;") && !text.contains("struct Late {"), "{text}");
}

#[test]
fn a_struct_that_points_to_itself_is_read_once() {
    let text = header(
        "
        #[repr(C)] pub struct Calls {
            open: extern \"C\" fn(*mut Calls, *mut Calls, *mut Calls) -> *mut Calls,
            close: extern \"C\" fn(*mut Calls, *mut Calls, *mut Calls) -> *mut Calls,
        }
        #[repr(transparent)] pub struct Link(Option<std::ptr::NonNull<Link>>);
        #[unsafe(no_mangle)] extern \"C\" fn f(a: &Calls, b: Link) {}
        ",
    );
    has(&text, "Calls *(*open)(Calls *arg1, Calls *arg2, Calls *arg3);");
    has(&text, "void f(const Calls *a, void *b);");
}

#[test]
fn a_macro_that_is_named_by_its_path_ends_where_it_ends() {
    let text = header(
        "
        std::thread_local! { static A: u8 = const { 0 }; }
        #[unsafe(no_mangle)] extern \"C\" fn first() {}
        ::other::make!(struct B; fn b() {});
        #[unsafe(no_mangle)] extern \"C\" fn second() {}
        ",
    );
    has(&text, "void first(void);");
    has(&text, "void second(void);");
}

#[test]
fn a_mark_at_the_start_of_a_file_is_no_part_of_it() {
    for start in ["\u{feff}", "#!/usr/bin/env run\n", "\u{feff}#!/usr/bin/env run\n", "#![allow(unused)]\n", "#! [allow(unused)]"] {
        has(&header(&format!("{start}#[unsafe(no_mangle)] extern \"C\" fn first() {{}} const A: u8 = 1;")), "void first(void);");
    }
}

#[test]
fn what_depends_on_a_test_build_is_as_it_is_without_one() {
    let written = header_of(&[(
        "src/lib.rs",
        "
        #[cfg_attr(not(test), unsafe(no_mangle))] extern \"C\" fn outside(a: &It) {}
        #[cfg_attr(not(test), doc = \"Said.\", repr(C))] struct It { x: u8, #[cfg(test)] y: u8 }
        #[cfg_attr(test, unsafe(no_mangle))] extern \"C\" fn inside() {}
        #[cfg(not(test))] #[unsafe(no_mangle)] extern \"C\" fn also() {}
        ",
    )]);
    assert!(written.left_out.is_empty(), "{:?}", written.left_out);
    assert!(written.header.contains("/** Said. */\nstruct It {\n    uint8_t x;\n};"), "{}", written.header);
    has(&written.header, "void outside(const It *a);");
    has(&written.header, "void also(void);");
    assert!(!written.header.contains("inside"), "{}", written.header);
}

#[test]
fn a_path_in_a_block_of_a_module_starts_in_its_folder() {
    let call = |name: &str| format!("#[unsafe(no_mangle)] extern \"C\" fn {name}() {{}}");
    let (b, d, e) = (call("b"), call("d"), format!("mod f; {}", call("e")));
    let files = [
        ("src/lib.rs", "mod a { #[path = \"x.rs\"] mod b; } mod c;"),
        ("src/a/x.rs", &b),
        ("src/c.rs", "#[path = \"y.rs\"] mod d; mod inner { #[path = \"z.rs\"] mod e; }"),
        ("src/y.rs", &d),
        ("src/c/inner/z.rs", &e),
        ("src/c/inner/f.rs", &call("f")),
    ];
    let text = header_of(&files).header;
    for name in ["b", "d", "e", "f"] {
        has(&text, &format!("void {name}(void);"));
    }
}

#[test]
fn the_guard_is_a_name_that_no_constant_has() {
    let source = "pub const APP_H: u32 = 1; pub const _3D_GO_H: u32 = 1; #[unsafe(no_mangle)] extern \"C\" fn f() {}";
    for (title, guard) in [("app", "APP_H"), ("3d-go", "_3D_GO_H")] {
        let text = write::header(&read(&[("src/lib.rs", source)]).unwrap(), title).header;
        assert!(text.contains(&format!("\n#ifndef {guard}\n#define {guard}\n")), "{text}");
        assert_eq!(text.matches(&format!("#define {guard}")).count(), 1, "{text}");
        has(&text, "extern \"C\" {");
    }
}

#[test]
fn each_number_type_has_its_own_in_c() {
    for (ours, theirs) in [
        ("u8", "uint8_t"),
        ("u16", "uint16_t"),
        ("u32", "uint32_t"),
        ("u64", "uint64_t"),
        ("u128", "unsigned __int128"),
        ("usize", "size_t"),
        ("i8", "int8_t"),
        ("i16", "int16_t"),
        ("i32", "int32_t"),
        ("i64", "int64_t"),
        ("i128", "__int128"),
        ("isize", "ptrdiff_t"),
        ("f32", "float"),
        ("f64", "double"),
        ("bool", "bool"),
        ("char", "uint32_t"),
        ("c_char", "char"),
        ("std::ffi::c_schar", "signed char"),
        ("std::os::raw::c_uchar", "unsigned char"),
        ("other::c_short", "short"),
        ("c_ushort", "unsigned short"),
        ("c_int", "int"),
        ("c_uint", "unsigned int"),
        ("c_long", "long"),
        ("c_ulong", "unsigned long"),
        ("c_longlong", "long long"),
        ("c_ulonglong", "unsigned long long"),
        ("c_float", "float"),
        ("c_double", "double"),
    ] {
        assert_eq!(declared(&format!("(a: {ours})")), format!("void f({theirs} a);"));
    }
    left_out("(a: other::u8)", "`other::u8`, which is another crate's");
}

/// The text of the macro for the constant `X` with this type and value.
fn constant(ty: &str, value: &str) -> Option<String> {
    let text = header(&format!(
        "
        use std::ffi::*; use inside::*;
        type Small = u8; type Smaller = Small;
        const TWO: u8 = 2; const LESS: i16 = -300; const CHAIN: i16 = LESS - 1;
        mod inside {{ pub const DEEP: u32 = super::TWO as u32 + 5; pub mod more {{ pub const DEEPER: u32 = NEAR * 2; const NEAR: u32 = super::DEEP; }} }}
        #[cfg(unix)] const SOMETIMES: u8 = 1;
        #[cfg(unix)] type Odd = u8;
        pub const X: {ty} = {value};
        #[unsafe(no_mangle)] extern \"C\" fn f() {{}}
        "
    ));
    text.lines().find_map(|line| line.strip_prefix("#define X ")).map(|text| text.to_string())
}

#[test]
fn a_constant_is_worked_out_as_rattle_does() {
    for (ty, value, wanted) in [
        ("u8", "0xFf", "255"),
        ("u8", "0o17", "15"),
        ("u8", "0b1_01", "5"),
        ("u8", "7u8", "7"),
        ("u16", "u16::MAX", "65535"),
        ("i8", "i8::MIN", "(-128)"),
        ("i8", "i8::MAX", "127"),
        ("i16", "i16::MIN", "(-32768)"),
        ("i64", "i64::MAX", "9223372036854775807ll"),
        ("isize", "-5", "(-5ll)"),
        ("usize", "usize::MAX", "18446744073709551615ull"),
        ("u32", "u64::BITS", "64u"),
        ("u32", "i8::BITS", "8u"),
        ("u8", "0xE+1", "15"),
        ("u32", "300 << 1u8", "600u"),
        ("u32", "((1 as u8) << 4) as u32", "16u"),
        ("u32", "u32::MAX", "4294967295u"),
        ("i32", "-2147483647", "(-2147483647)"),
        ("i64", "-2147483648", "(-2147483647ll - 1)"),
        // Each operator, and which goes first.
        ("i32", "7 / 2 + 7 % 4 * 3", "12"),
        ("i32", "-7 / 2", "(-3)"),
        ("i32", "-7 >> 1", "(-4)"),
        ("i32", "1 | 6 ^ 3 & 5", "7"),
        ("i32", "8 | 6 ^ 2", "12"),
        ("i32", "1 + 1 << 2", "8"),
        ("i32", "12 & 4 + 3", "4"),
        ("i32", "(1 + 2) * 3", "9"),
        ("i32", "- (4)", "(-4)"),
        ("i32", "- -4", "4"),
        ("i32", "100 >> 3 >> 1", "6"),
        // A cast binds more tightly than what follows, and less than a minus.
        ("i32", "-1i32 as u8 as i32 + 1", "256"),
        ("i32", "200u8 as i8 as i32", "(-56)"),
        ("u16", "200i32 as c_uchar as u16", "200"),
        ("i32", "200i32 as c_schar as i32", "(-56)"),
        ("i32", "40000i32 as c_short as i32", "(-25536)"),
        ("i32", "-1i32 as c_ushort as i32", "65535"),
        ("i64", "-1i32 as c_uint as i64 - 1", "4294967294ll"),
        ("i64", "4294967295i64 as c_int as i64", "(-1ll)"),
        ("u64", "-1i32 as c_ulong", "18446744073709551615ull"),
        ("u64", "-1i32 as c_ulonglong", "18446744073709551615ull"),
        ("i64", "u64::MAX as c_long", "(-1ll)"),
        ("i64", "u64::MAX as c_longlong", "(-1ll)"),
        // A name, from here or from a module.
        ("Smaller", "TWO + 1", "3"),
        ("i32", "CHAIN as i32 * 2", "(-602)"),
        ("u32", "DEEP + inside::DEEP + more::DEEPER", "28u"),
        ("bool", "false", "false"),
        ("f64", "1_000.5", "1000.5"),
        ("f32", "3f32", "3.0f"),
        ("c_float", "2.5", "2.5f"),
        ("c_double", "-1E+5", "(-1E+5)"),
    ] {
        assert_eq!(constant(ty, value).as_deref(), Some(wanted), "{ty} = {value}");
    }
}

#[test]
fn a_constant_that_is_not_worked_out_is_no_macro() {
    for (ty, value) in [
        ("u8", "256"),
        ("i8", "-129"),
        ("u8", "255 + 1 - 1"),
        ("u8", "TWO - 3 + 2"),
        ("i32", "1 / 0"),
        ("i32", "1 % 0"),
        ("i32", "1 << 64"),
        ("i32", "1 >> 64"),
        ("i32", "1 << -1"),
        ("i32", "1 2"),
        ("i32", "1 +"),
        ("i32", "1 as f32 as i32"),
        ("i32", "1 as"),
        ("u32", "SOMETIMES as u32"),
        ("Odd", "1"),
        ("u32", "ABSENT"),
        ("u32", "Small"),
        ("u32", "u32::ZERO"),
        ("u32", "1u7"),
        ("u32", "'a' as u32"),
        ("u128", "1"),
        ("bool", "!true"),
        ("bool", "yes"),
        ("char", "1"),
        ("f32", "0x10"),
        ("f64", "1.0 + 2.0"),
        ("f64", "1.0 / 3.0"),
    ] {
        assert_eq!(constant(ty, value), None, "{ty} = {value}");
    }
}

#[test]
fn an_enum_keeps_the_values_that_it_has() {
    let text = header(
        "
        #[repr(i64)] pub enum Wide { /** Less. */ Less = -5_000_000_000, More, Least = i64::MIN, One = 1 }
        #[repr(u32)] pub enum Most { Top = 4294967295 }
        #[repr(C)] /** Said. */ pub enum Plain { A = 5, B }
        #[unsafe(no_mangle)] extern \"C\" fn f(a: Wide, b: Most, c: Plain) {}
        ",
    );
    has(&text, "typedef int64_t Wide;");
    assert!(text.contains("/** Less. */\n#define Wide_Less ((Wide)(-5000000000ll))\n#define Wide_More ((Wide)(-4999999999ll))\n"), "{text}");
    has(&text, "#define Wide_Least ((Wide)(-9223372036854775807ll - 1))");
    has(&text, "Wide_One = 1,");
    assert!(text.contains("typedef uint32_t Most;\n#define Most_Top ((Most)4294967295ull)\n"), "{text}");
    assert!(text.contains("/** Said. */\ntypedef enum {\n    Plain_A = 5,\n    Plain_B = 6,\n} Plain;\n"), "{text}");
}

#[test]
fn an_enum_whose_values_are_not_known_has_only_its_name() {
    for (source, reason) in [
        ("#[repr(C)] enum It { A = 3_000_000_000 }", "a value that isn't read, of `A`"),
        ("#[repr(u8)] enum It { A, B = !0 }", "a value that isn't read, of `B`"),
        ("#[repr(u8)] enum It { A, #[cfg(unix)] B }", "a variant that is only there under `cfg(unix)`"),
        ("#[repr(u8)] enum It { A, B { x: u8 } }", "a variant with fields"),
        ("#[repr(u8)] enum It {}", "no variant"),
        ("#[repr(u128)] enum It { A }", "values as `repr(u128)` says"),
    ] {
        let text = header(&format!("{source} #[unsafe(no_mangle)] extern \"C\" fn f(a: &It) {{}}"));
        assert!(text.contains(&format!("since it holds {reason}. */\ntypedef struct It It;\n")), "{text}");
        assert!(!text.contains("It_"), "{text}");
    }
    let text = header("#[repr(u8)] enum It { A, #[cfg(test)] B, C } #[unsafe(no_mangle)] extern \"C\" fn f(a: It) {}");
    assert!(text.contains("    It_A = 0,\n    It_C = 1,\n"), "{text}");
}

#[test]
fn a_struct_that_c_cannot_know_says_why() {
    for (source, reason) in [
        ("#[repr(C)] struct It { a: u8, #[cfg(unix)] b: u8 }", "a field that is only there under `cfg(unix)`"),
        ("#[repr(C)] #[repr(packed)] struct It { a: u8 }", "its fields as `repr(C, packed)` says"),
        ("#[repr(C)] struct It { a: std::ffi::c_void }", "`c_void` by value"),
        ("#[repr(C)] struct It { a: &'static [()] }", "a slice of what takes no place"),
        ("#[repr(C)] struct It { a: [u8; 0] }", "an array that takes no place"),
        ("#[repr(C)] struct It { a: [(); 2] }", "an array that takes no place"),
        ("#[repr(C)] struct It { a: [u8; !0] }", "an array whose length isn't read"),
        ("#[repr(C)] struct It { a: extern \"C\" fn() -> [u8; 2] }", "an array as a result"),
        ("#[repr(C)] struct It;", "no field"),
    ] {
        let text = header(&format!("{source} #[unsafe(no_mangle)] extern \"C\" fn f(a: &It) {{}}"));
        assert!(text.contains(&format!("since it holds {reason}. */\ntypedef struct It It;\n")), "{text}");
        assert!(!text.contains("struct It {"), "{text}");
    }
    let text = header("/** Said. */ struct It { a: u8 } #[unsafe(no_mangle)] extern \"C\" fn f(a: &It) {}");
    assert!(text.contains("/** Said. */\ntypedef struct It It;\n"), "{text}");
    assert!(!text.contains("Only its address"), "{text}");
}

#[test]
fn the_text_of_a_comment_is_kept() {
    let text = header(
        "
        //// No comment.
        /*** Nor this. */
        #[doc = \" One. \"]
        /// Two.
        ///
        ///   Three.
        ///
        #[unsafe(no_mangle)] extern \"C\" fn first() {}
        /**
         * Four.
         * Five.
         */
        #[unsafe(no_mangle)] extern \"C\" fn second() -> &'static u8 {}
        /** Six. */
        #[unsafe(no_mangle)] extern \"C\" fn third(a: &u8, b: &u8) {}
        //! Inner.
        #[repr(C)] pub struct It {
            /// Seven.
            a: u8,
            b: u8,
        }
        #[unsafe(no_mangle)] extern \"C\" fn fourth(a: *const It) {}
        ",
    );
    assert!(text.contains("\n/**\n * One.\n * Two.\n *\n *   Three.\n */\nvoid first(void);"), "{text}");
    assert!(text.contains("\n/**\n * Four.\n * Five.\n *\n * The result is never null.\n */\nconst uint8_t *second(void);"), "{text}");
    assert!(text.contains("\n/**\n * Six.\n *\n * Never null: `a`, `b`.\n */\nvoid third("), "{text}");
    assert!(text.contains("struct It {\n    /** Seven. */\n    uint8_t a;\n    uint8_t b;\n};\n"), "{text}");
    assert!(!text.contains("No comment") && !text.contains("Nor this") && !text.contains("Inner"), "{text}");
}

#[test]
fn a_string_and_a_character_end_where_they_end() {
    let text = header(
        r###"
        const A: &str = "\" \\"; const B: &[u8] = b"\" { "; const C: &CStr = c"} \"";
        const D: &str = r"\"; const E: &str = r##"}"# }"##; const F: &[u8] = br"{\"; const G: &CStr = cr#"" {"#;
        const H: (char, char, char, u8) = ('\'','}', '"', '\u{7B}', b'\'');
        fn a<'a, 'b>(r#type: &'a u8, b: &'b u8) { 'c: loop { break 'c } }
        const I: f64 = 1.5e+3 - 0xE+1 + 1.;
        #[unsafe(export_name = r"raw")] extern "C" fn b() {}
        #[unsafe(export_name = "plain")] extern "C" fn c() {}
        "###,
    );
    has(&text, "void raw(void);");
    has(&text, "void plain(void);");
    let written = header_of(&[("src/lib.rs", "#[unsafe(export_name = \"\\u{41}\")] extern \"C\" fn c() {}")]);
    assert_eq!(written.functions, 0);
    for (source, reason) in [
        ("const A: &str = \"a;", "a string has no end"),
        ("const A: &str = b\"a;", "a string has no end"),
        ("const A: u8 = b'a;", "a byte has no end"),
        ("fn f() {", "a bracket isn't closed"),
        ("fn f() }", "a `}` closes nothing"),
        ("fn f(]", "a `]` closes nothing"),
    ] {
        assert_eq!(read(&[("src/lib.rs", source)]).err().unwrap_or_default(), format!("src/lib.rs: {reason}"));
    }
}

#[test]
fn a_crate_is_named_after_its_folder() {
    let folder = folder("my-crate");
    let name = folder.file_name().unwrap().to_string_lossy().replace('-', "_");
    let first = format!("/* Written by cbindgen from the crate `{name}`. Don't change it by hand. */\n");
    assert!(run::generate(&folder).err().unwrap_or_default().contains("no src/lib.rt or src/lib.rs"));
    for root in ["main.rs", "lib.rs"] {
        let root = folder.join("src").join(root);
        fs::write(&root, "#[unsafe(no_mangle)] extern \"C\" fn one() {}").unwrap();
        for place in [&folder, &root] {
            let header = run::generate(place).unwrap().header;
            assert!(header.starts_with(&first), "{header}");
        }
        fs::remove_file(&root).unwrap();
    }
    fs::write(folder.join("alone.rs"), "#[unsafe(no_mangle)] extern \"C\" fn one(a: u7) {}").unwrap();
    let written = run::generate(&folder.join("alone.rs")).unwrap();
    assert!(written.header.starts_with(&first) && written.functions == 0 && written.left_out.len() == 1);
    assert!(run::generate(&folder.join("absent")).is_err());
    fs::remove_dir_all(&folder).unwrap();
}

fn words(line: &str) -> Vec<String> {
    line.split(' ').filter(|word| !word.is_empty()).map(|word| word.to_string()).collect()
}

#[test]
fn the_command_line_names_one_crate() {
    let read = run::arguments(&words("app -o app.h --verify")).unwrap();
    assert!(read.place == "app" && read.output == Some("app.h".to_string()) && read.verify);
    for (line, reason) in [("", "no crate"), ("a b", "more than one"), ("a -o", "needs a file"), ("a --all", "unknown option"), ("a --verify", "needs the header")] {
        assert!(run::arguments(&words(line)).unwrap_err().contains(reason), "{line}");
    }
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cbindgen-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("src")).unwrap();
    folder
}

#[test]
fn a_header_that_is_out_of_date_is_found() {
    let folder = folder("verify");
    let root = folder.join("src/lib.rt");
    fs::write(&root, "#[unsafe(no_mangle)] extern \"C\" fn one() {}").unwrap();
    let there = folder.join("a.h").display().to_string();
    let first = run::generate(&folder).unwrap().header;
    assert_eq!(run::generate(&root).unwrap().header, first);
    fs::write(&there, first.replace('\n', "\r\n")).unwrap();
    assert_eq!(run::verify(&there, &first), Ok(()));
    fs::write(&root, "#[unsafe(no_mangle)] extern \"C\" fn two() {}").unwrap();
    assert!(run::verify(&there, &run::generate(&folder).unwrap().header).unwrap_err().contains("write it again"));
    fs::write(&root, "extern \"C\" fn one() {}").unwrap();
    assert!(run::generate(&folder).err().unwrap_or_default().contains("exports no function"));
    fs::remove_dir_all(&folder).unwrap();
}

#[cfg(all(unix, panic = "unwind"))]
fn succeeds(command: &mut Command) -> String {
    let done = command.output().unwrap();
    assert!(done.status.success(), "{command:?}\n{}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).to_string()
}

/// C, which has only the header, calls a crate that rustc builds.
#[cfg(all(unix, panic = "unwind"))]
#[test]
fn a_c_program_calls_the_crate_through_the_header() {
    let folder = folder("calls");
    fs::write(folder.join("src/lib.rs"), CALLED).unwrap();
    fs::write(folder.join("main.c"), CALLER).unwrap();
    let written = run::generate(&folder).unwrap();
    assert!(written.left_out.is_empty(), "{:?}", written.left_out);
    fs::write(folder.join("called.h"), &written.header).unwrap();
    for (language, standard) in [("c", "-std=c99"), ("c", "-std=gnu17"), ("c++", "-std=c++11")] {
        succeeds(Command::new("cc").args(["-x", language, standard, "-fsyntax-only", "-Wall", "-Wextra", "-Werror"]).arg(folder.join("called.h")));
    }
    let library = folder.join("libcalled.a");
    succeeds(Command::new("rustc").args(["--edition", "2024", "--crate-type", "staticlib", "-A", "warnings", "-o"]).arg(&library).arg(folder.join("src/lib.rs")));
    let program = folder.join("main");
    let mut link = Command::new("cc");
    link.args(["-Wall", "-Werror", "-o"]).arg(&program).arg(folder.join("main.c")).arg(&library).args(["-lpthread", "-ldl", "-lm"]);
    succeeds(&mut link);
    assert_eq!(succeeds(&mut Command::new(&program)), "ok\n");
    fs::remove_dir_all(&folder).unwrap();
}

#[cfg(all(unix, panic = "unwind"))]
const CALLED: &str = r#"
use std::ffi::{c_int, c_void, CStr, c_char};
pub const SIZE: usize = 5;
pub const MOST: i64 = i64::MAX;
pub struct Store { items: Vec<i64> }
#[repr(C)] #[derive(Clone, Copy)]
pub struct Mixed { a: u8, b: f64, c: [i16; SIZE], kind: Kind, d: Small }
#[repr(C)] #[derive(Clone, Copy)] pub struct Small { x: f32, y: f32 }
#[repr(u8)] #[derive(Clone, Copy, PartialEq)] pub enum Kind { None, Some = 200, Last }
type Each = extern "C" fn(*mut c_void, i64) -> bool;

#[unsafe(no_mangle)] pub extern "C" fn store_new() -> Box2 { Box2(std::ptr::NonNull::from(Box::leak(Box::new(Store { items: Vec::new() })))) }
#[repr(transparent)] pub struct Box2(std::ptr::NonNull<Store>);
#[unsafe(no_mangle)] pub extern "C" fn store_free(store: Option<Box2>) -> bool { store.is_some_and(|it| { drop(unsafe { Box::from_raw(it.0.as_ptr()) }); true }) }
#[unsafe(no_mangle)] pub extern "C" fn store_add(store: &mut Store, values: &[i64]) -> usize { store.items.extend_from_slice(values); store.items.len() }
#[unsafe(no_mangle)] pub extern "C" fn store_each(store: &Store, each: Option<Each>, data: *mut c_void) -> c_int {
    let Some(each) = each else { return -1 };
    store.items.iter().take_while(|it| each(data, **it)).count() as c_int
}
#[unsafe(export_name = "mixed_next")] pub extern "C" fn next(it: Mixed, by: &Mixed) -> Mixed {
    let mut c = it.c; c[4] += by.c[4];
    Mixed { a: it.a + 1, b: it.b * by.b, c, kind: if it.kind == Kind::Some { Kind::Last } else { Kind::None }, d: it.d }
}
#[unsafe(no_mangle)] pub extern "C" fn swapped(it: Small) -> Small { Small { x: it.y, y: it.x } }
#[unsafe(no_mangle)] pub unsafe extern "C" fn length(text: *const c_char) -> usize { unsafe { CStr::from_ptr(text) }.to_bytes().len() }
#[unsafe(no_mangle)] pub extern "C" fn mixed_size() -> usize { std::mem::size_of::<Mixed>() }
"#;

#[cfg(all(unix, panic = "unwind"))]
const CALLER: &str = r#"
#include "called.h"
#include <stdio.h>
#define CHECK(is) do { if (!(is)) { printf("line %d\n", __LINE__); return 1; } } while (0)
static bool add(void *data, int64_t value) { *(int64_t *)data += value; return value != 3; }
int main(void) {
    Store *store = store_new();
    int64_t values[] = {1, 2, 3, MOST}, sum = 0;
    CHECK(store_add(store, values, 4) == 4 && store_add(store, values, 0) == 4);
    CHECK(store_each(store, add, &sum) == 2 && sum == 6 && store_each(store, NULL, NULL) == -1);
    CHECK(store_free(store) && !store_free(NULL));
    Mixed one = {250, 1.5, {1, 2, 3, 4, 5}, Kind_Some, {1, 2}}, two = one;
    two.b = 4;
    Mixed next = mixed_next(one, &two);
    CHECK(sizeof(next.c) / sizeof(next.c[0]) == SIZE && sizeof(Mixed) == mixed_size());
    CHECK(next.a == 251 && next.b == 6 && next.c[4] == 10 && next.kind == Kind_Last && next.d.y == 2);
    CHECK(swapped(next.d).x == 2 && length("four") == 4);
    puts("ok");
    return 0;
}
"#;

#[test]
fn a_bracket_beside_a_literal_is_code_again() {
    let text = header(
        r##"
        fn a(c: char) -> char { if c == 'a'{'b'}else{'c'} }
        #[unsafe(no_mangle)] extern "C" fn first() {}
        const B: &[u8] = br"\"; #[unsafe(no_mangle)] extern "C" fn second() {}
        "##,
    );
    has(&text, "void first(void);");
    has(&text, "void second(void);");
}

#[test]
fn a_constant_is_found_through_modules_and_many_uses() {
    let mut source = String::from("mod a { pub mod b { pub const N: usize = 3; } } pub const X: usize = a::b::N;\n");
    for module in 0..30 {
        source.push_str(&format!("mod m{module} {{ pub use super::m{}::Last; }}\n", module + 1));
    }
    source.push_str("mod m30 { pub struct Last; } #[unsafe(no_mangle)] extern \"C\" fn f(a: &m0::Last) {}");
    let text = header(&source);
    has(&text, "#define X 3ull");
    has(&text, "void f(const Last *a);");
}

#[test]
fn a_constant_that_may_not_be_that_number_has_no_macro() {
    // Another crate's u8 is not this one's, and 300 has no room in the type of 100u8.
    assert_eq!(constant("other::u8", "1"), None);
    assert_eq!(constant("u16", "(200 + 100u8) as u16"), None);
    let text =
        header("#[cfg(unix)] pub const X: u8 = 1; pub const Y: u8 = 2; #[unsafe(no_mangle)] extern \"C\" fn f() {}");
    assert!(text.contains("#define Y 2") && !text.contains("#define X"), "{text}");
}

#[test]
fn a_use_of_another_crate_is_not_a_module_of_that_name() {
    for path in ["::other::It", "{::other::It}"] {
        let source = format!(
            "mod other {{ #[repr(C)] pub struct It {{ x: u8 }} }} use {path}; #[unsafe(no_mangle)] extern \"C\" fn f(a: It) {{}}"
        );
        let written = header_of(&[("src/lib.rs", &source)]);
        assert!(written.left_out[0].1.contains("`other::It`, which is another crate's"), "{:?}", written.left_out);
    }
}

#[test]
fn a_reason_names_the_type_and_the_condition_as_they_are_written() {
    left_out("(a: <Pair as Clone>::It)", "<Pair as Clone>::It");
    let source = "#[cfg_attr(unix, repr(C))] struct It { x: u8 } #[unsafe(no_mangle)] extern \"C\" fn f(a: It) {}";
    let written = header_of(&[("src/lib.rs", source)]);
    assert!(written.left_out[0].1.contains("only there under `cfg(unix)`"), "{:?}", written.left_out);
}

#[test]
fn a_comment_inside_the_crate_is_not_the_first_items() {
    let text = header("#![doc = \"Of the crate.\"]\npub const X: u8 = 1; #[unsafe(no_mangle)] extern \"C\" fn f() {}");
    assert!(text.contains("#define X 1") && !text.contains("Of the crate"), "{text}");
}

#[test]
fn a_type_that_only_a_result_names_is_declared() {
    let text = header(
        "
        pub struct Behind; #[repr(C)] pub struct Whole { x: u8 }
        #[unsafe(no_mangle)] extern \"C\" fn f(a: extern \"C\" fn() -> *const Behind) -> Whole {}
        ",
    );
    has(&text, "typedef struct Behind Behind;");
    has(&text, "struct Whole {");
    has(&text, "Whole f(const Behind *(*a)(void));");
}

#[test]
fn the_first_word_c_keeps_and_a_type_of_stdint_get_an_underscore() {
    assert_eq!(declared("(alignas: u8, uint_fast8_t: u8)"), "void f(uint8_t alignas_, uint8_t uint_fast8_t_);");
}
