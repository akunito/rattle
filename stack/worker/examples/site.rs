//! The app as a Worker: `worker/build.py worker/examples/site.rs OUT`.

mod routes;

#[unsafe(no_mangle)]
pub extern "C" fn worker_start() {
    worker::start(routes::router());
}
