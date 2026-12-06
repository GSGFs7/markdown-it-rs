markdown-it-rs-rst
==================

Experimental reStructuredText (``.rst``) plugin and preset for
`markdown-it-rs <https://github.com/GSGFs7/markdown-it-rs>`_.

Usage
-----

Install the crate:

.. code-block:: sh

   cargo add markdown-it-rs markdown-it-rs-rst

.. note::

   In Rust code, import the library as ``markdown_it_rst`` rather than
   ``markdown_it_rs_rst`` (matching ``markdown-it-rs`` -> ``markdown_it``).

Use it as a ``MarkdownIt`` preset:

.. code-block:: rust

   use markdown_it::MarkdownIt;
   use markdown_it_rst::RstPreset;

   let md = MarkdownIt::with_preset(RstPreset::default());
   let html = md.render("Hello\n=====\n\nWorld with *emphasis* and ``code``.");

Or use the shorthand helper:

.. code-block:: rust

   let md = markdown_it_rst::parser();
   let html = md.render("Hello\n=====\n\nWorld with *emphasis* and ``code``.");

Or assemble your own ``.rst`` subset plugin by plugin from
``MarkdownIt::empty()``:

.. code-block:: rust

   use markdown_it::MarkdownIt;
   use markdown_it_rst::{block, core, inline};

   let mut md = MarkdownIt::empty();

   // Block rules (register `paragraph` last as the fallback)
   block::section::add(&mut md);
   block::list::add(&mut md);
   block::explicit::add(&mut md);
   block::paragraph::add(&mut md);

   // Inline rules
   inline::escape::add(&mut md);
   inline::literal::add(&mut md);
   inline::role_or_ref::add(&mut md);
   inline::emphasis::add(&mut md);

   // Core post-processing rules
   core::sections::add(&mut md);
   core::directives::add(&mut md);
   core::references::add(&mut md);

   let html = md.render("Hello\n=====\n\n- *item* with ``code``\n");

Highlights
----------

- Pure-plugin dialect built on ``markdown-it-rs``'s public parser APIs.
- Supports sections, lists (bullet, enumerated, definition, field, option),
  literal blocks, blockquotes, line blocks, grid & simple tables, directives,
  roles, hyperlinks, footnotes, citations, and substitutions.
- Extensible via ``DirectiveRegistry`` and ``RoleRegistry`` with graceful
  fallback for unknown Sphinx/Docutils directives and roles.

Syntax compatibility
--------------------

Tested against Docutils ``0.22.4``. See the `Docutils syntax specification`_,
`directive reference`_, and `role reference`_ for full reference behavior.

.. list-table::
   :header-rows: 1
   :widths: 28 72

   * - Area
     - Coverage and remaining gaps
   * - Sections & metadata
     - Headings, nesting, implicit targets, and ``sectnum`` work. Document
       title promotion and bibliographic fields (``:Author:``, etc.) are not
       transformed.
   * - Lists
     - Bullet, Arabic, alphabetic, Roman numeral, definition, field, and
       option lists work.
   * - Literals & quotes
     - Indented and prefix-quoted literal blocks, doctest blocks, line blocks,
       and block quotes with attribution work.
   * - Tables
     - Grid tables (``colspan``, ``rowspan``, CJK alignment), simple tables
       (including column spans), ``table``, ``list-table``, and ``csv-table``
       work.
   * - Links, footnotes & substitutions
     - Named, anonymous, embedded URI/alias, and internal links, bare web URLs
       and emails, numbered/auto/symbolic footnotes (including footnote
       hyperlink targets), citations, and ``replace``/``image``/``unicode``
       (with ``:trim:``/``:ltrim:``/``:rtrim:``) substitutions work. Footnote
       backlinks and ``date`` substitutions are unsupported.
   * - Directives & roles
     - All 12 standard roles (plus opt-in derived ``raw`` via
       ``RstOptions::raw_enabled``) and 35 of 42 standard directives (including
       ``:name:``/``:class:``, ``contents :local:``, ``rubric``,
       ``epigraph``/``highlights``/``pull-quote``, ``compound``,
       ``line-block``, and ``sectnum``). Remaining unhandled directives include
       ``title``, ``meta``, ``header``, ``footer``, ``target-notes``, ``date``,
       and ``include``.

.. _Docutils syntax specification: https://docutils.sourceforge.io/docs/ref/rst/restructuredtext.html
.. _directive reference: https://docutils.sourceforge.io/docs/ref/rst/directives.html
.. _role reference: https://docutils.sourceforge.io/docs/ref/rst/roles.html
