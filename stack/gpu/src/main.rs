//! `gpu FILE.ptx [COUNT]`: runs the kernel `vector_add(a: *const f32, b: *const f32, out: *mut f32, n: u32)` of a
//! module on the first GPU, such as one that `emit_ptx` wrote from Rattle, and compares each sum with the host's.

use gpu_core::{Arg, Launch};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut words = std::env::args().skip(1);
    let (Some(path), count) = (words.next(), words.next()) else {
        eprintln!("usage: gpu FILE.ptx [COUNT]");
        return ExitCode::from(2);
    };
    let count = count.map_or(Ok(1 << 20), |word| word.parse::<u32>());
    let Ok(count) = count else {
        eprintln!("gpu: COUNT is a number");
        return ExitCode::from(2);
    };
    match run(&path, count) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("gpu: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &str, count: u32) -> Result<String, Box<dyn std::error::Error>> {
    let ptx = std::fs::read_to_string(path)?;
    let gpu = gpu::Gpu::new(0)?;
    let module = gpu.load(&ptx)?;

    let a: Vec<f32> = (0..count).map(|i| i as f32).collect();
    let b: Vec<f32> = (0..count).map(|i| i as f32 * 0.25).collect();
    let (left, right) = (gpu.buffer_from(&a)?, gpu.buffer_from(&b)?);
    let sums = gpu.buffer::<f32>(a.len())?;
    let (before, after) = (gpu.event()?, gpu.event()?);
    let stream = gpu.stream()?;
    stream.record(&before)?;
    if let Some(launch) = Launch::over(count, 256) {
        let arguments = [left.arg(), right.arg(), sums.arg(), Arg::U32(count)];
        stream.scope(|scope| {
            // SAFETY: the kernel of this signature that the usage names touches the first `count` of each array.
            unsafe { scope.launch(&module, "vector_add", &launch, &arguments) }
        })?;
    }
    stream.record(&after)?;
    after.synchronize()?;

    let mut got = vec![0.0; a.len()];
    sums.read(&mut got)?;
    let wrong = got.iter().zip(a.iter().zip(&b)).filter(|(sum, (x, y))| sum.to_bits() != (**x + **y).to_bits());
    let wrong = wrong.count();
    if wrong > 0 {
        return Err(format!("{wrong} of {count} sums differ from the host's").into());
    }
    Ok(format!("{}: {count} sums as the host's, in {:.3} ms", gpu.name()?, after.since(&before)?))
}
