#[path = "document/access.rs"]
mod access;
#[path = "document/debug_tree.rs"]
mod debug_tree;
#[path = "document/plain_text.rs"]
mod plain_text;
#[cfg(feature = "sourcemap")]
#[path = "document/sourcemaps.rs"]
mod sourcemaps;
#[path = "document/structure.rs"]
mod structure;
