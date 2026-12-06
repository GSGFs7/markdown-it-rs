import unittest
from collections import Counter

from compare import project
from docutils.core import publish_parts
from run import (
    ORACLE_SETTINGS,
    generated_cases,
    mismatch,
    register_sphinx_stubs,
    tag_differences,
    unknown_constructs,
)


class ComparisonTests(unittest.TestCase):
    def test_presentation_wrappers_share_a_projection(self):
        docutils = (
            '<p><span class="docutils literal">a&amp;b</span></p>'
            '<pre class="literal-block">one  two\n  three</pre>'
            '<ol class="lowerroman" start="4"><li><p>four</p></li></ol>'
        )
        rust = (
            "<p><code>a&amp;b</code></p>"
            "<pre><code>one  two\n  three\n</code></pre>"
            '<ol type="i" start="4"><li>four</li></ol>'
        )
        tags = ["code", "pre", "ol", "li"]
        expected = [
            {"tag": "code", "text": "a&b"},
            {"tag": "pre", "text": "one  two\n  three"},
            {"tag": "ol", "text": "four", "start": "4", "type": "i"},
            {"tag": "li", "text": "four"},
        ]
        self.assertEqual(project(docutils, tags), expected)
        self.assertEqual(project(rust, tags), expected)

    def test_structure_link_targets_and_spans_survive_projection(self):
        html = (
            '<td colspan="2" rowspan="3"><a href="./example">text</a>'
            '<img src="pic.svg" alt="pic" style="width: 120px;"></td>'
        )
        self.assertEqual(
            project(html, ["td", "a", "img"]),
            [
                {"tag": "td", "text": "text", "colspan": "2", "rowspan": "3"},
                {"tag": "a", "text": "text", "href": "./example"},
                {
                    "tag": "img",
                    "text": "",
                    "src": "pic.svg",
                    "alt": "pic",
                    "width": "120",
                },
            ],
        )

    def test_known_differences_pin_both_sides(self):
        oracle = [{"tag": "p", "text": "expected"}]
        rust = [{"tag": "p", "text": "current"}]
        case = {"known_difference": {"docutils": oracle, "rust": rust}}
        self.assertIsNone(mismatch(case, oracle, rust))
        self.assertIsNotNone(mismatch(case, oracle, []))
        self.assertIsNotNone(mismatch(case, oracle, oracle))
        self.assertIsNotNone(mismatch({}, oracle, rust))
        self.assertIsNotNone(mismatch({}, [], []))

    def test_seeded_inputs_are_repeatable(self):
        self.assertEqual(list(generated_cases(4, 5)), list(generated_cases(4, 5)))
        self.assertNotEqual(list(generated_cases(4, 5)), list(generated_cases(5, 5)))

    def test_tag_differences_counts_multiset_deltas(self):
        a = {"tag": "p", "text": "one"}
        b = {"tag": "p", "text": "two"}
        c = {"tag": "a", "text": "link", "href": "https://example.org"}
        # Equal (including ordering differences within same tag) -> empty
        self.assertEqual(tag_differences([a, b, c], [b, c, a]), {})
        # Missing & extra counted per tag
        diffs = tag_differences([a, a, c], [a, b])
        self.assertEqual(diffs, {"a": 1, "p": 2})

    def test_unknown_constructs_parses_docutils_warnings(self):
        warnings = (
            '<string>:3: (ERROR/3) Unknown directive type "versionadded".\n'
            '<string>:1: (ERROR/3) Unknown interpreted text role "py:func".\n'
            '<string>:9: (ERROR/3) Unknown interpreted text role "py:func".\n'
        )
        self.assertEqual(
            unknown_constructs(warnings),
            Counter({"directive:versionadded": 1, "role:py:func": 2}),
        )

    def test_field_list_colon_span_is_ignored(self):
        html = '<dl class="field-list"><dt>Author<span class="colon">:</span></dt>\n<dd><p>X</p></dd></dl>'
        self.assertEqual(
            project(html, ["dl", "dt", "dd"]),
            [
                {"tag": "dl", "text": "Author X"},
                {"tag": "dt", "text": "Author"},
                {"tag": "dd", "text": "X"},
            ],
        )

    def test_sphinx_stubs_mirror_fallback_degradation(self):
        register_sphinx_stubs({"role:py:func": 1, "directive:versionadded": 1})
        src = ":py:func:`foo`\n\n.. versionadded:: 3.1\n\n   Body.\n"
        html = publish_parts(
            src,
            writer_name="html5",
            settings_overrides={**ORACLE_SETTINGS, "halt_level": 5, "report_level": 3},
        )["fragment"]
        self.assertEqual(
            project(html, ["p", "code"]),
            [
                {"tag": "p", "text": "foo"},
                {"tag": "code", "text": "foo"},
                {"tag": "p", "text": "3.1"},
                {"tag": "p", "text": "Body."},
            ],
        )
