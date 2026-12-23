// Built twice: on the server it prints the page, for the browser it is the
// code of the page's islands and of nothing else.
#[path = "islands/page.rs"]
pub mod page;

ui_web::islands!(page::Loaves);

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    println!("{}", ui::render::render_to_string(&page::page(3).unwrap()));
}
