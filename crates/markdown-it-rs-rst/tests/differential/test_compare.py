import unittest

from compare import project
from run import generated_cases, mismatch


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
