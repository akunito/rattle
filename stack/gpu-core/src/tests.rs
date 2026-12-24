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
