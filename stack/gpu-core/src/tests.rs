use super::*;

#[test]
fn a_launch_over_items_rounds_up_to_whole_blocks() {
    let launch = Launch::over(1000, 256).unwrap();
    assert_eq!((launch.grid, launch.block, launch.shared_bytes), (Dim3::line(4), Dim3::line(256), 0));
    assert_eq!(Launch::over(256, 256).unwrap().grid, Dim3::line(1));
    assert_eq!(Launch::over(u32::MAX, 1024).unwrap().grid, Dim3::line(4_194_304));
    // 4_294_968 blocks of 1000 threads are 704 threads more than 32 bits can number.
    assert_eq!(Launch::over(u32::MAX, 1000), None);
    assert_eq!(Launch::over(0, 256), None);
    assert_eq!(Launch::over(10, 0), None);
    assert_eq!(Launch::over(10, 1025), None);
}

#[test]
fn a_launch_is_checked() {
    let mut launch = Launch { grid: Dim3::plane(2, 3), block: Dim3::plane(32, 32), shared_bytes: 16 };
    assert_eq!(launch.check(), Ok(()));
    launch.block = Dim3::plane(32, 33);
    assert_eq!(launch.check(), Err(LaunchError::BlockTooLarge));
    launch.block = Dim3 { x: 1, y: 1, z: 65 };
    assert_eq!(launch.check(), Err(LaunchError::BlockTooLarge));
    launch.block = Dim3 { x: u32::MAX, y: u32::MAX, z: u32::MAX };
    assert_eq!(launch.check(), Err(LaunchError::BlockTooLarge));
    launch.block = Dim3::line(0);
    assert_eq!(launch.check(), Err(LaunchError::Empty));
    launch.block = Dim3::line(1);
    launch.grid.z = 0;
    assert_eq!(launch.check(), Err(LaunchError::Empty));
}

const MODULE: &str = "
// .visible .entry add(.param .f64 not_this_one)
.version 8.0
.visible .entry add_more(.param .u32 p) { ret; }
/* .entry add( */
.visible .entry add(
    .param .u64 add_param_0,
    .param .s16 add_param_1, // .param .u32 nor_this
    .param .f32 add_param_2
)
{ ret; }
.entry nothing { ret; }
.entry empty() { ret; }
.entry array(.param .align 4 .b8 p[16]) { ret; }
";

#[test]
fn a_kernels_parameters_are_those_of_its_entry() {
    let add = [Param::Bits(64), Param::Bits(16), Param::F32];
    assert_eq!(kernel_parameters(MODULE, "add"), Some(add.to_vec()));
    assert_eq!(kernel_parameters(MODULE, "add_more"), Some(vec![Param::Bits(32)]));
    assert_eq!(kernel_parameters(MODULE, "nothing"), Some(Vec::new()));
    assert_eq!(kernel_parameters(MODULE, "empty"), Some(Vec::new()));
    assert_eq!(kernel_parameters(MODULE, "array"), None);
    assert_eq!(kernel_parameters(MODULE, "ad"), None);
}

#[test]
fn arguments_have_to_match_the_parameters() {
    let declared = [Param::Bits(64), Param::F32];
    assert_eq!(check(&declared, &[Arg::U64(1), Arg::F32(2.0)]), Ok(()));
    assert_eq!(check(&declared, &[Arg::I64(-1), Arg::F32(2.0)]), Ok(()));
    assert_eq!(check(&declared, &[Arg::U64(1)]), Err(ArgError::Count { declared: 2, given: 1 }));
    assert_eq!(check(&declared, &[Arg::U64(1), Arg::U32(2)]), Err(ArgError::Type { at: 1, declared: Param::F32 }));
    let wide = Err(ArgError::Type { at: 0, declared: Param::Bits(64) });
    assert_eq!(check(&declared, &[Arg::U32(1), Arg::F32(2.0)]), wide);
}

#[test]
fn an_arguments_bytes_start_with_its_value() {
    assert_eq!(Arg::U32(0x0403_0201).bytes(), [1, 2, 3, 4, 0, 0, 0, 0]);
    assert_eq!(Arg::I8(-1).bytes()[0], 0xFF);
    assert_eq!(Arg::Bool(true).bytes()[0], 1);
    assert_eq!(Arg::F32(1.0).bytes()[..4], 1.0f32.to_le_bytes());
    assert_eq!(Arg::F64(-2.5).bytes(), (-2.5f64).to_le_bytes());
}

#[test]
fn a_count_is_told_until_it_is_past_64_bits() {
    assert_eq!(Dim3 { x: 2, y: 3, z: 4 }.count(), Some(24));
    assert_eq!(Dim3::plane(u32::MAX, u32::MAX).count(), Some(18_446_744_065_119_617_025));
    assert_eq!(Dim3 { x: 1 << 31, y: 1 << 31, z: 4 }.count(), None);
    assert_eq!((Dim3::line(7), Dim3::plane(7, 8)), (Dim3 { x: 7, y: 1, z: 1 }, Dim3 { x: 7, y: 8, z: 1 }));
}

#[test]
fn a_launch_goes_up_to_each_limit_and_an_axis_without_threads_is_empty() {
    let one = Launch { grid: Dim3::line(1), block: Dim3::line(1), shared_bytes: 0 };
    for block in [Dim3::line(1024), Dim3 { x: 16, y: 1, z: 64 }] {
        assert_eq!(Launch { block, ..one }.check(), Ok(()), "{block:?}");
    }
    assert_eq!(Launch { block: Dim3::line(1025), ..one }.check(), Err(LaunchError::BlockTooLarge));
    for none in [Dim3 { x: 0, y: 1, z: 1 }, Dim3 { x: 1, y: 0, z: 1 }, Dim3 { x: 1, y: 1, z: 0 }] {
        assert_eq!(Launch { grid: none, ..one }.check(), Err(LaunchError::Empty), "{none:?}");
        assert_eq!(Launch { block: none, ..one }.check(), Err(LaunchError::Empty), "{none:?}");
    }
    // The whole blocks may number exactly 2^32 threads.
    assert_eq!(Launch::over(u32::MAX, 1).unwrap().grid, Dim3::line(u32::MAX));
    assert_eq!(
        Launch::over(1, 1024).unwrap(),
        Launch { grid: Dim3::line(1), block: Dim3::line(1024), shared_bytes: 0 }
    );
}

#[test]
fn each_type_of_ptx_is_told_by_its_size() {
    let one = |kind: &str| kernel_parameters(&format!(".entry k(.param {kind} p) {{ ret; }}"), "k").map(|all| all[0]);
    for bits in [8, 16, 32, 64] {
        for letter in ["b", "u", "s"] {
            assert_eq!(one(&format!(".{letter}{bits}")), Some(Param::Bits(bits)), "{letter}{bits}");
        }
    }
    assert_eq!((one(".f32"), one(".f64")), (Some(Param::F32), Some(Param::F64)));
    for kind in [".f16", ".b128", ".pred", ""] {
        assert_eq!(one(kind), None, "{kind}");
    }
}

#[test]
fn an_entry_that_cannot_be_read_has_no_parameters_to_match() {
    for text in [
        "",
        ".entry",
        ".entry k",
        ".entry k(.param .u32 p",
        ".entry k(.reg .u32 p) {",
        ".entry k(.param .b8 p[4]) {",
        ".func k(.param .u32 p) {",
        "// .entry k() {",
    ] {
        assert_eq!(kernel_parameters(text, "k"), None, "{text}");
    }
    assert_eq!(kernel_parameters(".entry $k_1 (.param/* a */.u32 p) {", "$k_1"), Some(vec![Param::Bits(32)]));
    assert_eq!(kernel_parameters(".entry k(.param .u32 p) { a/b } // the end", "k"), Some(vec![Param::Bits(32)]));
    assert_eq!(kernel_parameters("/* .entry k() { } ", "k"), None);
}

#[test]
fn every_argument_has_its_type_and_its_own_bytes() {
    let cases = [
        (Arg::Bool(false), Param::Bits(8), 0),
        (Arg::U8(200), Param::Bits(8), 200),
        (Arg::I8(-2), Param::Bits(8), 0xFE),
        (Arg::U16(0x0201), Param::Bits(16), 0x0201),
        (Arg::I16(-2), Param::Bits(16), 0xFFFE),
        (Arg::U32(0x0403_0201), Param::Bits(32), 0x0403_0201),
        (Arg::I32(-2), Param::Bits(32), 0xFFFF_FFFE),
        (Arg::U64(1 << 40), Param::Bits(64), 1 << 40),
        (Arg::I64(-2), Param::Bits(64), u64::MAX - 1),
        (Arg::F32(1.5), Param::F32, 0x3FC0_0000),
        (Arg::F64(1.5), Param::F64, 0x3FF8_0000_0000_0000),
    ];
    for (argument, param, value) in cases {
        assert_eq!(argument.param(), param, "{argument:?}");
        let size = match param {
            Param::Bits(bits) => bits as usize / 8,
            Param::F32 => 4,
            Param::F64 => 8,
        };
        assert_eq!(argument.bytes()[..size], value.to_le_bytes()[..size], "{argument:?}");
    }
}

#[test]
fn each_refusal_says_what_was_wrong() {
    assert_eq!(LaunchError::Empty.to_string(), "a launch with no thread along some axis");
    assert_eq!(LaunchError::BlockTooLarge.to_string(), "a block with more threads than a GPU gives one");
    assert_eq!(ArgError::Count { declared: 2, given: 1 }.to_string(), "the kernel takes 2 arguments, and 1 were given");
    let wrong = ArgError::Type { at: 1, declared: Param::F32 };
    assert_eq!(wrong.to_string(), "argument 1 is declared as F32, and was given as something else");
}
