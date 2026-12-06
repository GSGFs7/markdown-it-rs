//! A pure-plugin reStructuredText (`.rst`) dialect for [`markdown_it`].
//!
//! Built strictly on `markdown-it-rs`'s public L2/L1 APIs starting from
//! [`MarkdownIt::empty`], without modifying or depending on parser internals.
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//! use markdown_it_rst::RstPreset;
//!
//! let md = MarkdownIt::with_preset(RstPreset::default());
//! let html = md.render("Hello\n=====\n\nWorld with *emphasis* and ``code``.");
//! assert!(html.contains("<section id=\"hello\">\n<h1>Hello</h1>"));
//! assert!(html.contains("<em>emphasis</em>"));
//! assert!(html.contains("<code>code</code>"));
//! ```
//!
//! Individual rules can also be registered plugin by plugin on
//! [`MarkdownIt::empty`]:
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//! use markdown_it_rst::{block, core, inline};
//!
//! let mut md = MarkdownIt::empty();
//! block::section::add(&mut md);
//! block::list::add(&mut md);
//! block::explicit::add(&mut md);
//! block::paragraph::add(&mut md);
//! inline::escape::add(&mut md);
//! inline::literal::add(&mut md);
//! inline::role_or_ref::add(&mut md);
//! inline::emphasis::add(&mut md);
//! core::sections::add(&mut md);
//! core::directives::add(&mut md);
//! core::references::add(&mut md);
//!
//! let html = md.render("Hello\n=====\n\n- *item* with ``code``\n");
//! assert!(html.contains("<section id=\"hello\">\n<h1>Hello</h1>"));
//! assert!(html.contains("<li>\n<p><em>item</em> with <code>code</code></p>\n</li>"));
//! ```

pub mod block;
pub mod core;
pub mod inline;
pub mod options;
mod render_util;

use markdown_it::MarkdownIt;
use markdown_it::presets::PresetConfig;

pub use crate::options::{
    DirectiveData,
    DirectiveRegistry,
    DirectiveRenderFn,
    RoleRegistry,
    RoleRenderFn,
    RstDiagnostic,
    RstDiagnostics,
    RstOptions,
    add_directive_renderer,
    add_role_renderer,
};

/// Preset that installs the `.rst` parser rules and renderers on an empty [`MarkdownIt`].
#[derive(Debug, Clone, Default)]
pub struct RstPreset {
    pub options: RstOptions,
}

impl RstPreset {
    pub fn with_options(options: RstOptions) -> Self {
        Self { options }
    }
}

impl PresetConfig for RstPreset {
    fn configure(self, md: &mut MarkdownIt) {
        add_with_options(md, self.options);
    }
}

/// Install `.rst` syntax rules and renderers using [`RstOptions::default`].
pub fn add(md: &mut MarkdownIt) {
    add_with_options(md, RstOptions::default());
}

/// Install `.rst` syntax rules and renderers with custom [`RstOptions`].
pub fn add_with_options(md: &mut MarkdownIt, options: RstOptions) {
    md.ext.insert(options);
    block::add(md);
    inline::add(md);
    core::add(md);
}

/// Create a ready-to-use `.rst` parser with default options.
pub fn parser() -> MarkdownIt {
    MarkdownIt::with_preset(RstPreset::default())
}

#[cfg(test)]
mod tests {
    use markdown_it::document::Root;

    use super::*;

    #[test]
    fn headings_allocate_levels_dynamically_and_fold_sections() {
        let md = parser();
        let src = "\
=====
Title
=====

Intro paragraph.

Section One
===========

Body one.

Subsection
----------

Body sub.

Section Two
===========

Body two.
";
        let html = md.render(src);
        assert_eq!(
            html,
            concat!(
                "<section id=\"title\">\n",
                "<h1>Title</h1>\n",
                "<p>Intro paragraph.</p>\n",
                "<section id=\"section-one\">\n",
                "<h2>Section One</h2>\n",
                "<p>Body one.</p>\n",
                "<section id=\"subsection\">\n",
                "<h3>Subsection</h3>\n",
                "<p>Body sub.</p>\n",
                "</section>\n",
                "</section>\n",
                "<section id=\"section-two\">\n",
                "<h2>Section Two</h2>\n",
                "<p>Body two.</p>\n",
                "</section>\n",
                "</section>\n",
            )
        );
    }

    #[test]
    fn literal_blocks_and_indented_blockquotes() {
        let md = parser();

        assert_eq!(
            md.render("Example::\n\n    let x = 1;\n      let y = 2;\n"),
            "<p>Example:</p>\n<pre><code>let x = 1;\n  let y = 2;\n</code></pre>\n"
        );

        assert_eq!(
            md.render("Example ::\n\n    code\n"),
            "<p>Example</p>\n<pre><code>code\n</code></pre>\n"
        );

        assert_eq!(
            md.render("::\n\n    standalone\n"),
            "<pre><code>standalone\n</code></pre>\n"
        );

        assert_eq!(
            md.render("Normal paragraph.\n\n    Quoted *text*.\n"),
            "<p>Normal paragraph.</p>\n<blockquote>\n<p>Quoted <em>text</em>.</p>\n</blockquote>\n"
        );
    }

    #[test]
    fn directives_admonitions_code_block_and_graceful_fallback() {
        let md = parser();
        let src = "\
.. note::

   A **nested** note.

   .. code-block:: rust

      fn main() {}

.. versionadded:: 2.0

   Unknown Sphinx directive still keeps its body.

.. This is a comment
   and should disappear.
";
        let html = md.render(src);
        assert_eq!(
            html,
            concat!(
                "<div class=\"admonition note\">\n",
                "<p class=\"admonition-title\">Note</p>\n",
                "<p>A <strong>nested</strong> note.</p>\n",
                "<pre><code class=\"language-rust\">fn main() {}\n</code></pre>\n",
                "</div>\n",
                "<div class=\"rst-directive rst-directive-versionadded\">\n",
                "<p class=\"rst-directive-title\">2.0</p>\n",
                "<p>Unknown Sphinx directive still keeps its body.</p>\n",
                "</div>\n",
            )
        );
    }

    #[test]
    fn custom_directive_and_role_registries() {
        let mut md = parser();
        add_directive_renderer(&mut md, "banner", |data, node, cx, out| {
            cx.cr(out);
            out.write_str("<aside data-arg=\"");
            out.write_str(&markdown_it::render::escape_html(&data.argument));
            out.write_str("\">");
            cx.render_children(node.id(), out);
            out.write_str("</aside>");
            cx.cr(out);
        });
        add_role_renderer(&mut md, "issue", |_role, text, out| {
            out.write_str("<a class=\"issue\" href=\"#");
            out.write_str(&markdown_it::render::escape_html(text));
            out.write_str("\">#");
            out.write_str(&markdown_it::render::escape_html(text));
            out.write_str("</a>");
        });

        let html = md.render(".. banner:: hello\n\n   See :issue:`42` and :py:func:`len`.\n");
        assert_eq!(
            html,
            "<aside data-arg=\"hello\">\n<p>See <a class=\"issue\" href=\"#42\">#42</a> and <code class=\"rst-role rst-role-py-func\">len</code>.</p>\n</aside>\n"
        );
    }

    #[test]
    fn inline_roles_escapes_and_references() {
        let md = parser();
        let src = "\
Install
=======

See `Rust <https://www.rust-lang.org>`_ and `Project Home`_ and `Install`_.
Also `x`:sub: + :sup:`2` + ``a *b*`` + foo\\ *bar*\\ baz + \\*lit\\*.

.. _Project Home: https://example.com/project
";
        let html = md.render(src);
        assert!(html.contains(r#"<a href="https://www.rust-lang.org">Rust</a>"#));
        assert!(html.contains(r#"<a href="https://example.com/project">Project Home</a>"#));
        assert!(html.contains(r##"<a href="#install">Install</a>"##));
        assert!(html.contains("<sub>x</sub> + <sup>2</sup> + <code>a *b*</code>"));
        assert!(html.contains("foo<em>bar</em>baz + *lit*."));
    }

    #[test]
    fn unresolved_reference_falls_back_to_text_with_diagnostic() {
        let md = parser();
        let doc = md.parse("See `Missing Target`_ here.");
        let html = md.render_document(&doc, "html");
        assert_eq!(html, "<p>See Missing Target here.</p>\n");

        let root = doc.value::<Root>(doc.root()).unwrap();
        let diags = root.ext.get::<RstDiagnostics>().unwrap();
        assert_eq!(diags.0.len(), 1);
        assert!(diags.0[0].message.contains("Missing Target"));
    }

    #[test]
    fn transitions_and_plain_text_rendering() {
        let md = parser();
        let doc = md.parse("Before\n\n----\n\nAfter");
        assert_eq!(
            md.render_document(&doc, "html"),
            "<p>Before</p>\n<hr>\n<p>After</p>\n"
        );
        assert_eq!(md.render_document(&doc, "text"), "Before\nAfter\n");
    }

    #[test]
    fn inline_start_boundaries_use_lookbehind() {
        let md = parser();
        // Intra-word delimiters must stay literal without `\ `.
        assert_eq!(
            md.render("foo*bar*baz a**b**c x``code``y foo:sub:`2` ::sub:`2`"),
            "<p>foo*bar*baz a**b**c x``code``y foo:sub:`2` ::sub:`2`</p>\n"
        );
        // Punctuation boundaries and `\ ` zero-width escapes still match.
        assert_eq!(
            md.render("(*em*) [:py:func:`len`] foo\\ *bar*\\ baz"),
            "<p>(<em>em</em>) [<code class=\"rst-role rst-role-py-func\">len</code>] foo<em>bar</em>baz</p>\n"
        );
    }

    #[test]
    fn bullet_and_enumerated_lists_support_hanging_indent_and_nesting() {
        let md = parser();
        let src = "\
- First item
  continues here.

  Second paragraph in item 1.

  * Nested bullet A
  * Nested bullet B

- Second item

3. Third
#. Fourth
";
        let html = md.render(src);
        assert_eq!(
            html,
            concat!(
                "<ul>\n",
                "<li>\n",
                "<p>First item\ncontinues here.</p>\n",
                "<p>Second paragraph in item 1.</p>\n",
                "<ul>\n",
                "<li>\n<p>Nested bullet A</p>\n</li>\n",
                "<li>\n<p>Nested bullet B</p>\n</li>\n",
                "</ul>\n",
                "</li>\n",
                "<li>\n<p>Second item</p>\n</li>\n",
                "</ul>\n",
                "<ol start=\"3\">\n",
                "<li>\n<p>Third</p>\n</li>\n",
                "<li>\n<p>Fourth</p>\n</li>\n",
                "</ol>\n",
            )
        );
    }

    #[test]
    fn field_lists_support_multiline_and_nested_blocks() {
        let md = parser();
        let src = "\
:param name: First line of *description*
   continues on second line.

   - nested option 1
   - nested option 2
:returns: The ``result``.
";
        let html = md.render(src);
        assert_eq!(
            html,
            concat!(
                "<dl class=\"field-list\">\n",
                "<dt>param name</dt>\n",
                "<dd>\n<p>First line of <em>description</em>\ncontinues on second line.</p>\n",
                "<ul>\n",
                "<li>\n<p>nested option 1</p>\n</li>\n",
                "<li>\n<p>nested option 2</p>\n</li>\n",
                "</ul>\n",
                "</dd>\n",
                "<dt>returns</dt>\n",
                "<dd>\n<p>The <code>result</code>.</p>\n</dd>\n",
                "</dl>\n",
            )
        );
    }

    #[test]
    fn line_blocks_preserve_structure_and_indentation() {
        let md = parser();
        let src = "\
| First *line*
|   Indented line
    continues
|
| Back to base
";
        let html = md.render(src);
        assert_eq!(
            html,
            concat!(
                "<div class=\"line-block\">\n",
                "<div class=\"line\">First <em>line</em></div>\n",
                "<div class=\"line-block\">\n",
                "<div class=\"line\">Indented line\ncontinues</div>\n",
                "<div class=\"line\"><br></div>\n",
                "</div>\n",
                "<div class=\"line\">Back to base</div>\n",
                "</div>\n",
            )
        );
    }

    #[test]
    fn grid_tables_support_nested_blocks_and_inline_markup() {
        let md = parser();
        let src = "\
+---------------+--------------+
| Feature       | Details      |
+===============+==============+
| - item **1**  | First para.  |
| - item *2*    |              |
|               | Second para. |
+---------------+--------------+
| ``code``      | `Home`_      |
+---------------+--------------+

.. _Home: https://example.com
";
        let html = md.render(src);
        assert_eq!(
            html,
            concat!(
                "<table>\n",
                "<thead>\n",
                "<tr>\n",
                "<th>\n<p>Feature</p>\n</th>\n",
                "<th>\n<p>Details</p>\n</th>\n",
                "</tr>\n",
                "</thead>\n",
                "<tbody>\n",
                "<tr>\n",
                "<td>\n",
                "<ul>\n",
                "<li>\n<p>item <strong>1</strong></p>\n</li>\n",
                "<li>\n<p>item <em>2</em></p>\n</li>\n",
                "</ul>\n",
                "</td>\n",
                "<td>\n<p>First para.</p>\n<p>Second para.</p>\n</td>\n",
                "</tr>\n",
                "<tr>\n",
                "<td>\n<p><code>code</code></p>\n</td>\n",
                "<td>\n<p><a href=\"https://example.com\">Home</a></p>\n</td>\n",
                "</tr>\n",
                "</tbody>\n",
                "</table>\n",
            )
        );
    }

    #[test]
    fn substitutions_expand_multiple_times_and_resolve_nested_references() {
        let md = parser();
        let src = "\
Use |tool| once, and |tool| again, plus |missing|.

.. |tool| replace:: **markdown-it** (`site`_)
.. _site: https://example.com/md
";
        let doc = md.parse(src);
        let html = md.render_document(&doc, "html");
        assert_eq!(
            html,
            concat!(
                "<p>Use <strong>markdown-it</strong> (<a href=\"https://example.com/md\">site</a>) ",
                "once, and <strong>markdown-it</strong> (<a href=\"https://example.com/md\">site</a>) ",
                "again, plus |missing|.</p>\n",
            )
        );

        let root = doc.value::<Root>(doc.root()).unwrap();
        let diags = root.ext.get::<RstDiagnostics>().unwrap();
        assert_eq!(diags.0.len(), 1);
        assert!(diags.0[0].message.contains("missing"));
    }

    #[test]
    fn render_inline_works_for_rst_preset() {
        let md = parser();
        assert_eq!(
            md.render_inline("Hello **world** and ``code``!"),
            "Hello <strong>world</strong> and <code>code</code>!"
        );
    }

    #[test]
    fn definition_lists_support_classifiers_and_nested_blocks() {
        let md = parser();
        let src = "\
*Term 1*
    Definition 1.

Term 2 : type : extra
    First paragraph.

    - nested item
";
        let html = md.render(src);
        assert_eq!(
            html,
            concat!(
                "<dl>\n",
                "<dt><em>Term 1</em></dt>\n",
                "<dd>\n<p>Definition 1.</p>\n</dd>\n",
                "<dt>Term 2 <span class=\"classifier\">type</span> <span class=\"classifier\">extra</span></dt>\n",
                "<dd>\n<p>First paragraph.</p>\n",
                "<ul>\n<li>\n<p>nested item</p>\n</li>\n</ul>\n",
                "</dd>\n",
                "</dl>\n",
            )
        );
    }

    #[test]
    fn simple_tables_and_list_tables() {
        let md = parser();
        let simple = "\
=====  =====  =======
A      B      A and B
=====  =====  =======
False  False  False
True   True   *True*
=====  =====  =======
";
        assert_eq!(
            md.render(simple),
            concat!(
                "<table>\n",
                "<thead>\n<tr>\n",
                "<th>\n<p>A</p>\n</th>\n<th>\n<p>B</p>\n</th>\n<th>\n<p>A and B</p>\n</th>\n",
                "</tr>\n</thead>\n",
                "<tbody>\n",
                "<tr>\n<td>\n<p>False</p>\n</td>\n<td>\n<p>False</p>\n</td>\n<td>\n<p>False</p>\n</td>\n</tr>\n",
                "<tr>\n<td>\n<p>True</p>\n</td>\n<td>\n<p>True</p>\n</td>\n<td>\n<p><em>True</em></p>\n</td>\n</tr>\n",
                "</tbody>\n",
                "</table>\n",
            )
        );

        let list_table = "\
.. list-table:: Metrics
   :header-rows: 1

   * - Name
     - Value
   * - **Speed**
     - ``10x``
";
        assert_eq!(
            md.render(list_table),
            concat!(
                "<table>\n",
                "<caption>Metrics</caption>\n",
                "<thead>\n<tr>\n<th>\n<p>Name</p>\n</th>\n<th>\n<p>Value</p>\n</th>\n</tr>\n</thead>\n",
                "<tbody>\n<tr>\n<td>\n<p><strong>Speed</strong></p>\n</td>\n<td>\n<p><code>10x</code></p>\n</td>\n</tr>\n</tbody>\n",
                "</table>\n",
            )
        );
    }

    #[test]
    fn bare_word_and_anonymous_references_preserve_source_order_and_ignore_identifiers() {
        let md = parser();
        let src = "\
Visit Python_, first__, `second link`__, snake_case, __init__, and Python\\_.

.. _Python: https://www.python.org
.. __: https://example.com/1
__ https://example.com/2
";
        assert_eq!(
            md.render(src),
            concat!(
                "<p>Visit <a href=\"https://www.python.org\">Python</a>, ",
                "<a href=\"https://example.com/1\">first</a>, ",
                "<a href=\"https://example.com/2\">second link</a>, ",
                "snake_case, __init__, and Python_.</p>\n",
            )
        );
    }

    #[test]
    fn contents_toc_and_figure_directives() {
        let md = parser();
        let src = "\
.. contents:: Table of Contents
   :depth: 2

Intro
=====

Details
-------

Deep
~~~~

.. figure:: /arch.png
   :alt: Architecture

   System *overview*.
";
        let html = md.render(src);
        assert!(
            html.contains(
                "<nav class=\"contents\">\n<p class=\"topic-title\">Table of Contents</p>"
            )
        );
        assert!(html.contains(r##"<a href="#intro">Intro</a>"##));
        assert!(html.contains(r##"<a href="#details">Details</a>"##));
        // `:depth: 2` excludes level-3 `Deep` from the TOC while keeping the section itself.
        assert!(!html.contains(r##"<a href="#deep">Deep</a>"##));
        assert!(html.contains("<section id=\"deep\">\n<h3>Deep</h3>"));
        assert!(html.contains(
            "<figure>\n<img src=\"/arch.png\" alt=\"Architecture\">\n<figcaption>\n<p>System <em>overview</em>.</p>\n</figcaption>\n</figure>\n"
        ));
    }

    #[test]
    fn realistic_python_readme_smoke_test() {
        let md = parser();
        let readme = "\
=========
MyPackage
=========

.. contents::

|pkg| is a fast library built with Rust_ and Python_.

.. note::

   Requires Python 3.10+.

Quickstart
==========

Install via ``pip install mypackage``::

    import mypackage
    mypackage.run()

API
---

:param path: Input file path.
:returns: Parsed :py:class:`Document`.

Concepts
--------

Arena
    Contiguous node storage.

.. |pkg| replace:: **MyPackage**
.. _Rust: https://www.rust-lang.org
.. _Python: https://www.python.org
";
        let doc = md.parse(readme);
        let html = md.render_document(&doc, "html");
        assert!(html.contains("<section id=\"mypackage\">\n<h1>MyPackage</h1>"));
        assert!(html.contains("<nav class=\"contents\">"));
        assert!(html.contains("<strong>MyPackage</strong> is a fast library built with <a href=\"https://www.rust-lang.org\">Rust</a> and <a href=\"https://www.python.org\">Python</a>."));
        assert!(html.contains("<div class=\"admonition note\">"));
        assert!(html.contains("<pre><code>import mypackage\nmypackage.run()\n</code></pre>"));
        assert!(html.contains("<dl class=\"field-list\">"));
        assert!(html.contains("<code class=\"rst-role rst-role-py-class\">Document</code>"));
        assert!(
            html.contains(
                "<dl>\n<dt>Arena</dt>\n<dd>\n<p>Contiguous node storage.</p>\n</dd>\n</dl>"
            )
        );
        assert!(
            doc.value::<Root>(doc.root())
                .unwrap()
                .ext
                .get::<RstDiagnostics>()
                .is_none()
        );
    }

    #[test]
    fn footnotes_and_citations_support_explicit_auto_and_symbol_labels() {
        let md = parser();
        let src = "\
See [1]_, [#]_, [#named]_, [*]_, and [CIT2002]_.

.. [1] First explicit note.
.. [#] Auto-numbered note
   with continuation.
.. [#named] Named auto note.
.. [*] Symbol note.
.. [CIT2002] Citation *entry*.
";
        let html = md.render(src);
        assert!(
            html.contains(r##"<a class="footnote-reference" href="#fn-1"><sup>[1]</sup></a>"##)
        );
        assert!(
            html.contains(r##"<a class="footnote-reference" href="#fn-2"><sup>[2]</sup></a>"##)
        );
        assert!(
            html.contains(r##"<a class="footnote-reference" href="#named"><sup>[3]</sup></a>"##)
        );
        assert!(
            html.contains(r##"<a class="footnote-reference" href="#fn-sym-1"><sup>[*]</sup></a>"##)
        );
        assert!(
            html.contains(r##"<a class="citation-reference" href="#cit-cit2002">[CIT2002]</a>"##)
        );
        assert!(html.contains("<div class=\"footnote\" id=\"fn-2\">\n<span class=\"label\">[2]</span>\n<p>Auto-numbered note\nwith continuation.</p>\n</div>"));
        assert!(html.contains("<div class=\"citation\" id=\"cit-cit2002\">\n<span class=\"label\">[CIT2002]</span>\n<p>Citation <em>entry</em>.</p>\n</div>"));
    }

    #[test]
    fn chained_indirect_and_inline_internal_targets() {
        let md = parser();
        let src = "\
Jump to `alias a`_, `alias b`_, `indirect ref`_, `sec-alias`_, and `here`_.

Inline _`here` target.

.. _sec-alias:

Target Section
==============

Body.

.. _alias a:
.. _alias b: https://example.com/chained
.. _indirect ref: `alias b`_
";
        let html = md.render(src);
        assert!(html.contains(r#"<a href="https://example.com/chained">alias a</a>"#));
        assert!(html.contains(r#"<a href="https://example.com/chained">alias b</a>"#));
        assert!(html.contains(r#"<a href="https://example.com/chained">indirect ref</a>"#));
        assert!(html.contains(r##"<a href="#target-section">sec-alias</a>"##));
        assert!(html.contains(r##"<a href="#here">here</a>"##));
        assert!(html.contains("<span class=\"target\" id=\"here\">here</span>"));
    }

    #[test]
    fn class_default_role_dynamic_role_and_container_directives() {
        let md = parser();
        let src = "\
.. role:: shout(strong)
   :class: loud

Default `one`, custom :shout:`hi`.

.. default-role:: code

Now `two` is code.

.. class:: featured

.. note::

   Inside note.

.. container:: custom-box

   Box body.

.. topic:: Side Topic

   Topic body.

.. sidebar:: Aside
   :subtitle: Sub

   Sidebar body.

.. parsed-literal::

   keep   *em*
     indent
";
        let html = md.render(src);
        assert!(html.contains("<cite>one</cite>, custom <strong class=\"loud\">hi</strong>."));
        assert!(html.contains("Now <code>two</code> is code."));
        assert!(html.contains("<div class=\"admonition note featured\">"));
        assert!(
            html.contains(
                "<div class=\"docutils container custom-box\">\n<p>Box body.</p>\n</div>"
            )
        );
        assert!(html.contains("<aside class=\"topic\">\n<p class=\"topic-title\">Side Topic</p>\n<p>Topic body.</p>\n</aside>"));
        assert!(html.contains("<aside class=\"sidebar\">\n<p class=\"sidebar-title\">Aside</p>\n<p class=\"sidebar-subtitle\">Sub</p>\n<p>Sidebar body.</p>\n</aside>"));
        assert!(html.contains("<pre class=\"literal-block\">keep   <em>em</em>\n  indent</pre>"));
    }

    #[test]
    fn csv_table_and_option_lists() {
        let md = parser();
        let src = "\
.. csv-table:: Pricing
   :header: \"Item\", \"Price\"

   \"Apple, Red\", \"$1.50\"
   \"Quote \"\"X\"\"\", *free*

-a            Show all
-b file       Use input file
              across lines
-f FILE, --file=FILE
              Output path
";
        let html = md.render(src);
        assert!(html.contains("<caption>Pricing</caption>"));
        assert!(html.contains("<th>\n<p>Item</p>\n</th>"));
        assert!(html.contains("<td>\n<p>Apple, Red</p>\n</td>"));
        assert!(html.contains("<td>\n<p>Quote &quot;X&quot;</p>\n</td>"));
        assert!(html.contains("<td>\n<p><em>free</em></p>\n</td>"));
        assert!(html.contains("<table class=\"option-list\">"));
        assert!(html.contains(
            "<td class=\"option-group\"><kbd>-a</kbd></td>\n<td>\n<p>Show all</p>\n</td>"
        ));
        assert!(html.contains("<td class=\"option-group\"><kbd>-b file</kbd></td>\n<td>\n<p>Use input file\nacross lines</p>\n</td>"));
        assert!(html.contains("<td class=\"option-group\"><kbd>-f FILE</kbd>, <kbd>--file=FILE</kbd></td>\n<td>\n<p>Output path</p>\n</td>"));
    }

    #[test]
    fn bare_urls_autolink_while_respecting_punctuation_and_literals() {
        let md = parser();
        let html = md.render(
            "Visit https://example.com. See (https://example.com/a_(b)) and mailto:hi@example.com, not ``https://literal.test``.",
        );
        assert_eq!(
            html,
            concat!(
                "<p>Visit <a href=\"https://example.com\">https://example.com</a>. ",
                "See (<a href=\"https://example.com/a_(b)\">https://example.com/a_(b)</a>) ",
                "and <a href=\"mailto:hi@example.com\">hi@example.com</a>, ",
                "not <code>https://literal.test</code>.</p>\n",
            )
        );
    }

    #[test]
    fn manual_footnote_numbers_take_precedence_over_earlier_auto_footnotes() {
        let md = parser();
        let src = "\
Auto [#]_ and manual [1]_.

.. [#] Auto note defined first.
.. [1] Manual note 1 defined second.
";
        let html = md.render(src);
        assert!(html.contains(r##"Auto <a class="footnote-reference" href="#fn-2"><sup>[2]</sup></a> and manual <a class="footnote-reference" href="#fn-1"><sup>[1]</sup></a>."##));
        assert!(html.contains("<div class=\"footnote\" id=\"fn-2\">\n<span class=\"label\">[2]</span>\n<p>Auto note defined first.</p>\n</div>"));
        assert!(html.contains("<div class=\"footnote\" id=\"fn-1\">\n<span class=\"label\">[1]</span>\n<p>Manual note 1 defined second.</p>\n</div>"));
        assert_eq!(html.matches("id=\"fn-1\"").count(), 1);
        assert_eq!(html.matches("id=\"fn-2\"").count(), 1);
    }

    #[test]
    fn nested_and_cyclic_substitutions_respect_default_role_and_dynamic_roles() {
        let md = parser();
        let src = "\
.. role:: shout(strong)
   :class: loud

.. default-role:: strong

Expanded: |outer|, cycle: |loop_a|.

.. |outer| replace:: |inner| and `defaulted` and :shout:`yell`
.. |inner| replace:: *deep*
.. |loop_a| replace:: |loop_b|
.. |loop_b| replace:: |loop_a|
";
        let doc = md.parse(src);
        let html = md.render_document(&doc, "html");
        assert!(html.contains("Expanded: <em>deep</em> and <strong>defaulted</strong> and <strong class=\"loud\">yell</strong>, cycle: |loop_a|."));

        let root = doc.value::<Root>(doc.root()).unwrap();
        let diags = root.ext.get::<RstDiagnostics>().unwrap();
        assert!(
            diags
                .0
                .iter()
                .any(|d| d.message.contains("Circular substitution"))
        );
    }

    #[test]
    fn cjk_grid_table_simple_table_and_heading_align_by_display_width() {
        let md = parser();
        let src = "\
中文标题
========

+------+---------+
| 中文 | English |
+======+=========+
| 内容 | *强调*  |
+------+---------+

======  ======
表头一  表头二
======  ======
项目甲  说明乙
======  ======
";
        let html = md.render(src);
        assert!(html.contains("<section id=\"中文标题\">\n<h1>中文标题</h1>"));
        assert!(html.contains("<th>\n<p>中文</p>\n</th>\n<th>\n<p>English</p>\n</th>"));
        assert!(html.contains("<td>\n<p>内容</p>\n</td>\n<td>\n<p><em>强调</em></p>\n</td>"));
        assert!(html.contains("<th>\n<p>表头一</p>\n</th>\n<th>\n<p>表头二</p>\n</th>"));
        assert!(html.contains("<td>\n<p>项目甲</p>\n</td>\n<td>\n<p>说明乙</p>\n</td>"));
        assert!(!html.contains("line-block"));
    }

    #[test]
    fn dogfood_readme_rst() {
        let md = parser();
        let src = include_str!("../README.rst");
        let doc = md.parse(src);
        let html = md.render_document(&doc, "html");

        let root = doc.value::<Root>(doc.root()).unwrap();
        let diags = root.ext.get::<RstDiagnostics>();
        assert!(
            diags.is_none_or(|d| d.0.is_empty()),
            "expected no diagnostics for README.rst, got: {:?}",
            diags.map(|d| &d.0)
        );
        assert!(html.contains("<section id=\"markdown-it-rs-rst\">\n<h1>markdown-it-rs-rst</h1>"));
        assert!(
            html.contains(
                "<a href=\"https://github.com/GSGFs7/markdown-it-rs\">markdown-it-rs</a>"
            )
        );
        assert!(html.contains("<div class=\"admonition note\">"));
        assert!(html.contains("<pre><code class=\"language-rust\">"));
        assert!(html.contains("<code>markdown_it_rst</code>"));
        assert!(html.contains("<ul>"));
    }

    #[test]
    fn plugin_by_plugin_subset_assembly() {
        let mut md = MarkdownIt::empty();

        block::section::add(&mut md);
        block::list::add(&mut md);
        block::explicit::add(&mut md);
        block::paragraph::add(&mut md);

        inline::escape::add(&mut md);
        inline::literal::add(&mut md);
        inline::role_or_ref::add(&mut md);
        inline::emphasis::add(&mut md);

        core::sections::add(&mut md);
        core::directives::add(&mut md);
        core::references::add(&mut md);

        let html = md.render("Hello\n=====\n\n- *item* with ``code``\n");
        assert!(html.contains("<section id=\"hello\">\n<h1>Hello</h1>"));
        assert!(
            html.contains("<ul>\n<li>\n<p><em>item</em> with <code>code</code></p>\n</li>\n</ul>")
        );
    }

    #[test]
    fn roman_numeral_and_alpha_list_disambiguation() {
        let md = parser();
        let roman = md.render("iv. four\nv. five\n");
        assert!(roman.contains("<ol start=\"4\" type=\"i\">"));
        assert!(roman.contains("<li>\n<p>four</p>\n</li>\n<li>\n<p>five</p>\n</li>"));

        let alpha = md.render("h. eight\ni. nine\nj. ten\n");
        assert!(alpha.contains("<ol start=\"8\" type=\"a\">"));
        assert!(alpha.contains("<li>\n<p>nine</p>\n</li>"));
    }

    #[test]
    fn quoted_literal_doctest_and_blockquote_attribution() {
        let md = parser();
        let src = "\
::

> literal text
> second line

Example.

>>> 2 + 2
4

Intro.

   Quoted text.

   -- *A. Writer*
";
        let html = md.render(src);
        assert!(html.contains("<pre><code>&gt; literal text\n&gt; second line\n</code></pre>"));
        assert!(html.contains("<pre class=\"doctest-block\">&gt;&gt;&gt; 2 + 2\n4\n</pre>"));
        assert!(html.contains("<blockquote>\n<p>Quoted text.</p>\n<p class=\"attribution\">\u{2014}<em>A. Writer</em></p>\n</blockquote>"));
    }

    #[test]
    fn footnote_target_image_options_and_unicode_image_substitutions() {
        let md = parser();
        let src = "\
See [#memo]_ and memo_, plus |logo| and |copy|.

.. [#memo] Body.

.. |logo| image:: logo.svg
   :width: 64px

.. |copy| unicode:: U+00A9 .. copyright

.. image:: banner.svg
   :alt: Banner
   :width: 120px
   :height: 40px
   :target: https://example.org/
";
        let html = md.render(src);
        assert!(html.contains("<a class=\"footnote-reference\" href=\"#memo\"><sup>[1]</sup></a>"));
        assert!(html.contains("and <a href=\"#memo\">memo</a>"));
        assert!(html.contains("<img src=\"logo.svg\" alt=\"logo\" width=\"64\">"));
        assert!(html.contains("and \u{00a9}."));
        assert!(html.contains("<a href=\"https://example.org/\"><img src=\"banner.svg\" alt=\"Banner\" width=\"120\" height=\"40\"></a>"));
    }

    #[test]
    fn grid_table_supports_colspan_and_rowspan() {
        let md = parser();
        let src = "\
+------+------+
| 合并标题    |
+======+======+
| Left | Top  |
|      +------+
|      | Bot  |
+------+------+
";
        let html = md.render(src);
        assert!(html.contains("<th colspan=\"2\">\n<p>合并标题</p>\n</th>"));
        assert!(html.contains("<td rowspan=\"2\">\n<p>Left</p>\n</td>"));
        assert!(html.contains("<td>\n<p>Top</p>\n</td>"));
        assert!(html.contains("<td>\n<p>Bot</p>\n</td>"));
    }

    #[test]
    fn standard_roles_and_raw_role_gating() {
        let src = "\
:ab:`Dr.` :ac:`HTML` :pep:`8` :rfc:`2822#sec-3`

.. role:: raw-html(raw)
   :format: html

Raw: :raw-html:`<span>ok</span>`.
";
        let safe_html = parser().render(src);
        assert!(safe_html.contains("<abbr>Dr.</abbr>"));
        assert!(safe_html.contains("<abbr>HTML</abbr>"));
        assert!(safe_html.contains("<a href=\"https://peps.python.org/pep-0008\">PEP 8</a>"));
        assert!(
            safe_html.contains(
                "<a href=\"https://tools.ietf.org/html/rfc2822.html#sec-3\">RFC 2822</a>"
            )
        );
        assert!(!safe_html.contains("<span>ok</span>"));

        let opts = RstOptions {
            raw_enabled: true,
            ..Default::default()
        };
        let raw_md = MarkdownIt::with_preset(RstPreset::with_options(opts));
        let raw_html = raw_md.render(src);
        assert!(raw_html.contains("Raw: <span>ok</span>."));
    }

    #[test]
    fn directive_common_options_and_new_standard_directives() {
        let md = parser();
        let src = "\
See `the note <my-note_>`_ and `the table <my-table_>`_.

.. note::
   :name: my-note
   :class: highlight

   Important body.

.. table:: Summary
   :name: my-table
   :align: center

   +---+---+
   | A | B |
   +===+===+
   | 1 | 2 |
   +---+---+

.. rubric:: *Informal* Heading

.. epigraph::

   Stay hungry.

   -- Steve

.. compound::

   First paragraph.

.. line-block::

   Line one
     Indented two
";
        let html = md.render(src);
        assert!(html.contains("<a href=\"#my-note\">the note</a>"));
        assert!(html.contains("<a href=\"#my-table\">the table</a>"));
        assert!(html.contains("id=\"my-note\""));
        assert!(html.contains("class=\"admonition note highlight\""));
        assert!(html.contains(
            "<table class=\"align-center\" id=\"my-table\">\n<caption>Summary</caption>"
        ));
        assert!(html.contains("<p class=\"rubric\"><em>Informal</em> Heading</p>"));
        assert!(html.contains("<blockquote class=\"epigraph\">\n<p>Stay hungry.</p>\n<p class=\"attribution\">\u{2014}Steve</p>\n</blockquote>"));
        assert!(html.contains("<div class=\"compound\">\n<p>First paragraph.</p>\n</div>"));
        assert!(html.contains("<div class=\"line-block\">\n<div class=\"line\">Line one</div>\n<div class=\"line-block\">\n<div class=\"line\">Indented two</div>\n</div>\n</div>"));
    }

    #[test]
    fn local_contents_and_sectnum() {
        let md = parser();
        let src = "\
.. sectnum::

Top
===

.. contents::
   :local:

Sub A
-----

Link back to Top_.

Sub B
-----

Done.

Second
======

End.
";
        let html = md.render(src);
        assert!(html.contains("<h1><span class=\"sectnum\">1 </span>Top</h1>"));
        assert!(html.contains("<h2><span class=\"sectnum\">1.1 </span>Sub A</h2>"));
        assert!(html.contains("<h2><span class=\"sectnum\">1.2 </span>Sub B</h2>"));
        assert!(html.contains("<h1><span class=\"sectnum\">2 </span>Second</h1>"));
        assert!(html.contains("<a href=\"#top\">Top</a>"));
        assert!(html.contains("<nav class=\"contents local\">"));
        assert!(!html.contains("<p class=\"topic-title\">Contents</p>"));
        assert!(html.contains("<a href=\"#sub-a\">1.1 Sub A</a>"));
        assert!(html.contains("<a href=\"#sub-b\">1.2 Sub B</a>"));
        assert!(!html.contains("<a href=\"#second\">"));
    }

    #[test]
    fn embedded_aliases_bare_emails_and_unicode_boundaries() {
        let md = parser();
        let src = "\
Contact user@example.org or visit `our site <Home_>`_.

请看「*重点*」、（**注意**）与《``代码``》。

.. _Home: https://example.org/
";
        let html = md.render(src);
        assert!(html.contains("<a href=\"mailto:user@example.org\">user@example.org</a>"));
        assert!(html.contains("<a href=\"https://example.org/\">our site</a>"));
        assert!(
            html.contains(
                "请看「<em>重点</em>」、（<strong>注意</strong>）与《<code>代码</code>》。"
            )
        );
    }

    #[test]
    fn simple_table_colspan_unicode_trim_and_csv_options() {
        let md = parser();
        let src = "\
=====  =====  ======
   Inputs     Output
------------  ------
  A      B    A or B
=====  =====  ======
False  False  False
=====  =====  ======

a |mdash| b

.. |mdash| unicode:: U+2014
   :trim:

.. csv-table::
   :delim: ;
   :header-rows: 1

   Col1;Col2
   \"v1;a\";v2
";
        let html = md.render(src);
        assert!(html.contains("<th colspan=\"2\">\n<p>Inputs</p>\n</th>"));
        assert!(html.contains("<th>\n<p>Output</p>\n</th>"));
        assert!(html.contains("<p>a\u{2014}b</p>"));
        assert!(html.contains(
            "<thead>\n<tr>\n<th>\n<p>Col1</p>\n</th>\n<th>\n<p>Col2</p>\n</th>\n</tr>\n</thead>"
        ));
        assert!(html.contains("<td>\n<p>v1;a</p>\n</td>"));
    }

    #[test]
    fn image_defaults_alt_to_uri_and_line_block_uses_relative_base_indent() {
        let md = parser();
        let img_html = md.render(".. image:: https://x/y.svg\n\n.. figure:: https://x/z.png\n");
        assert!(img_html.contains("<img src=\"https://x/y.svg\" alt=\"https://x/y.svg\">"));
        assert!(img_html.contains("<img src=\"https://x/z.png\" alt=\"https://x/z.png\">"));

        let lb_html = md.render("|  one\n|\n|  two\n|    nested\n|  three\n");
        assert_eq!(
            lb_html,
            "<div class=\"line-block\">\n<div class=\"line\">one</div>\n<div class=\"line\"><br></div>\n<div class=\"line\">two</div>\n<div class=\"line-block\">\n<div class=\"line\">nested</div>\n</div>\n<div class=\"line\">three</div>\n</div>\n"
        );
    }
}
