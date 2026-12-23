//! Pages in the language that the request asks for.

use crate::{respond, with_field};
use http::negotiate::{self, Weight};
use http::request::Request;
use http::response::Response;
use server::{Call, Handler};
use std::cmp::Reverse;
use std::sync::Arc;
use ui::element::Element;
use ui::head::render_document;
use ui::i18n::Catalog;
use ui_state::i18n::Translations;
use ui_state::router::{Location, Route};

/// The languages that a request's `Accept-Language` asks for, the best
/// first: by their `q`, and in the order of the field where that is equal.
/// Those with `q=0`, which are refused, and `*`, which names none, are left
/// out. Empty when the request has no such field, or none that can be read.
/// `Catalog::choose` takes the list, as it does a browser's.
pub fn languages(request: &Request) -> Vec<String> {
    let fields = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("accept-language"));
    let lines: Vec<&str> = fields.map(|(_, value)| value.as_str()).collect();
    let mut asked = negotiate::parse(&lines.join(","));
    asked.retain(|language| language.weight > Weight::ZERO && language.range != "*");
    asked.sort_by_key(|language| Reverse(language.weight));
    asked.into_iter().map(|language| language.range).collect()
}

/// A handler that answers as [`crate::pages`] does, each page in the first of
/// the request's languages that `catalog` has, or else in the catalog's
/// fallback locale. `draw` gives the status and the page for a location,
/// with its texts from the `Translations`, whose locale is the one chosen.
///
/// The document's `lang` is that locale, and `Vary: Accept-Language` keeps a
/// cache from giving the page to a reader of another language.
pub fn translated_pages<R, D>(catalog: Catalog, draw: D) -> Handler
where
    R: Route + 'static,
    D: Fn(&Location<R>, &Translations) -> (u16, Element) + Send + Sync + 'static,
{
    let catalog = Arc::new(catalog);
    Box::new(move |call: &Call| translated_answer(call, &catalog, &draw))
}

fn translated_answer<R: Route>(
    call: &Call,
    catalog: &Arc<Catalog>,
    draw: impl Fn(&Location<R>, &Translations) -> (u16, Element),
) -> Response {
    respond(call, |location| {
        let locale = catalog.choose(languages(call.request).iter().map(String::as_str));
        let (status, page) = draw(location, &Translations::new(Arc::clone(catalog), locale));
        with_field(crate::document(status, render_document(locale, &page)), "vary", "Accept-Language")
    })
}
