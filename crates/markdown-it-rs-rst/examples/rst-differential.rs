//! Render one UTF-8 reStructuredText input for the Docutils differential runner.

use std::io::{self, Read, Write};

fn main() -> io::Result<()> {
    let mut source = String::new();
    io::stdin().read_to_string(&mut source)?;
    let html = markdown_it_rst::parser().render(&source);
    io::stdout().lock().write_all(html.as_bytes())
}
