mod common;

#[path = "markdown_it/commonmark_extras.rs"]
mod commonmark_extras;
#[path = "markdown_it/fatal.rs"]
mod fatal;
#[cfg(feature = "linkify")]
#[path = "markdown_it/linkify.rs"]
mod linkify;
#[cfg(feature = "linkify")]
#[path = "markdown_it/normalize.rs"]
mod normalize;
#[path = "markdown_it/proto.rs"]
mod proto;
#[path = "markdown_it/smartquotes.rs"]
mod smartquotes;
#[path = "markdown_it/strikethrough.rs"]
mod strikethrough;
#[path = "markdown_it/tables.rs"]
mod tables;
#[path = "markdown_it/typographer.rs"]
mod typographer;
#[path = "markdown_it/xss.rs"]
mod xss;
