//! What launching a kernel on an NVIDIA GPU needs and no GPU: the shape of a launch, a kernel's parameters as its PTX
//! declares them, and arguments that match them. `gpu` does the calls of the driver.
//!
//! Each claim here has a test in `tests.rs`.

#![forbid(unsafe_code)]

mod launch;
mod signature;

#[cfg(test)]
mod tests;

pub use launch::{Dim3, Launch, LaunchError, MAX_BLOCK_THREADS};
pub use signature::{kernel_parameters, Arg, ArgError, Param, check};
