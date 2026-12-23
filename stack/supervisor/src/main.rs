//! `supervisor [--workers N] ADDRESS PROGRAM [ARG]...`: listens on ADDRESS, runs PROGRAM with that socket as its
//! standard input, and starts it again when it dies.

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let (address, settings) = match supervisor::parse_args(&args) {
        Ok(read) => read,
        Err(message) => {
            eprintln!("supervisor: {message}\nusage: supervisor [--workers N] ADDRESS PROGRAM [ARG]...");
            std::process::exit(2);
        }
    };
    if let Err(error) = supervise(&address, &settings) {
        eprintln!("supervisor: {error}");
        std::process::exit(1);
    }
}

#[cfg(all(unix, panic = "unwind"))]
fn supervise(address: &str, settings: &supervisor::Settings) -> std::io::Result<()> {
    let listener = std::net::TcpListener::bind(address)?;
    supervisor::run(&listener, settings, &std::sync::atomic::AtomicBool::new(false))
}

#[cfg(not(all(unix, panic = "unwind")))]
fn supervise(_: &str, _: &supervisor::Settings) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "only a build by rustc on Unix (with unwinding) can start programs"))
}
