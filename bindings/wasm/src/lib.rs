use markdown_it::MarkdownIt as RustMarkdownIt;
use wasm_bindgen::prelude::*;

#[derive(Default)]
#[wasm_bindgen]
pub struct MarkdownIt {
    inner: RustMarkdownIt,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Options {
    #[serde(default)]
    allow_html: bool,
}

#[wasm_bindgen]
impl MarkdownIt {
    #[wasm_bindgen(constructor)]
    pub fn new(options: Option<JsValue>) -> Result<Self, JsValue> {
        let options: Options = options
            .map(serde_wasm_bindgen::from_value)
            .transpose()
            .map_err(|err| JsValue::from_str(&err.to_string()))?
            .unwrap_or_default();

        let mut inner = RustMarkdownIt::empty();
        markdown_it::plugins::cmark::add(&mut inner);

        #[cfg(feature = "extras")]
        {
            markdown_it::plugins::extra::strikethrough::add(&mut inner);
            markdown_it::plugins::extra::mark::add(&mut inner);
            markdown_it::plugins::extra::beautify_links::add(&mut inner);
            #[cfg(feature = "linkify")]
            markdown_it::plugins::extra::linkify::add(&mut inner);
            markdown_it::plugins::extra::tables::add(&mut inner);
            markdown_it::plugins::extra::tasklist::add(&mut inner);
            #[cfg(feature = "syntect")]
            markdown_it::plugins::extra::syntect::add(&mut inner);
            markdown_it::plugins::extra::typographer::add(&mut inner);
            markdown_it::plugins::extra::smartquotes::add(&mut inner);
            #[cfg(feature = "katex")]
            markdown_it::plugins::extra::math::add(&mut inner);
            markdown_it::plugins::extra::footnote::add(&mut inner);
        }

        if options.allow_html {
            markdown_it::plugins::html::add(&mut inner);
        }

        Ok(Self { inner })
    }

    pub fn render(&self, source: &str) -> String {
        self.inner.render(source)
    }
}
