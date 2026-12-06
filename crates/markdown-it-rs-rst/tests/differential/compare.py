"""Project HTML to the ordered elements and properties exercised by each fixture."""

from dataclasses import dataclass, field
from html.parser import HTMLParser

VOID_TAGS = frozenset(
    [
        "area",
        "base",
        "br",
        "col",
        "embed",
        "hr",
        "img",
        "input",
        "link",
        "meta",
        "param",
        "source",
        "track",
        "wbr",
    ]
)
PROPERTIES = {
    "a": ("href",),
    "img": ("src", "alt", "width", "height"),
    "ol": ("start", "type"),
    "th": ("colspan", "rowspan"),
    "td": ("colspan", "rowspan"),
}


@dataclass
class Element:
    tag: str
    attrs: dict
    text: list = field(default_factory=list)
    contains_options: bool = False
    in_pre: bool = False
    is_colon: bool = False


class HtmlElements(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.elements = []
        self.stack = []

    def handle_starttag(self, tag, attrs):
        element = Element(tag, dict(attrs))
        if tag == "code":
            element.in_pre = any(parent.tag == "pre" for parent in self.stack)
        classes = (element.attrs.get("class") or "").split()
        if tag == "span" and "colon" in classes:
            element.is_colon = True
        if "classifier" in classes:
            self.handle_data(" ")
        if "option" in classes and self.stack and self.stack[-1].tag == "kbd":
            self.stack[-1].contains_options = True
        self.elements.append(element)
        if tag not in VOID_TAGS:
            self.stack.append(element)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID_TAGS:
            self.handle_endtag(tag)

    def handle_endtag(self, tag):
        for index in range(len(self.stack) - 1, -1, -1):
            if self.stack[index].tag == tag:
                del self.stack[index:]
                break

    def handle_data(self, data):
        if any(element.is_colon for element in self.stack):
            return
        for element in self.stack:
            element.text.append(data)


def semantic_tag(element):
    tag, attrs = element.tag, element.attrs
    classes = (attrs.get("class") or "").split()
    if tag == "a":
        role = attrs.get("role")
        if role == "doc-backlink":
            return "backlink"
        if role == "doc-noteref" or "footnote-reference" in classes:
            return "footnote-reference"
        if role == "doc-biblioref" or "citation-reference" in classes:
            return "citation-reference"
    if "attribution" in classes:
        return "attribution"
    if "line-block" in classes:
        return "line-block"
    if "admonition" in classes:
        return "admonition"
    if tag == "span" and "literal" in classes:
        return "code"
    if tag == "code" and element.in_pre:
        return "block-code"
    if "option" in classes or tag == "kbd" and not element.contains_options:
        return "option"
    return tag


def element_properties(tag, attrs):
    attrs = dict(attrs)
    if tag == "ol":
        classes = (attrs.get("class") or "").split()
        for style, html_type in (
            ("loweralpha", "a"),
            ("upperalpha", "A"),
            ("lowerroman", "i"),
            ("upperroman", "I"),
        ):
            if style in classes:
                attrs.setdefault("type", html_type)
        attrs.setdefault("type", "1")
        attrs.setdefault("start", "1")
    if tag == "img":
        # Docutils writes dimensions as CSS. Compare them with HTML attributes.
        for declaration in (attrs.get("style") or "").split(";"):
            key, _, value = declaration.partition(":")
            if key.strip() in ("width", "height"):
                attrs.setdefault(key.strip(), value.strip())
        for key in ("width", "height"):
            if attrs.get(key, "").endswith("px"):
                attrs[key] = attrs[key][:-2]
    return {key: attrs[key] for key in PROPERTIES.get(tag, ()) if key in attrs}


def project(html, tags):
    parsed = HtmlElements()
    parsed.feed(html)
    parsed.close()
    records = []
    for element in parsed.elements:
        tag = semantic_tag(element)
        if tag not in tags:
            continue
        text = "".join(element.text)
        if tag == "pre":
            text = text.removesuffix("\n")
        else:
            text = " ".join(text.split())
        records.append(
            {"tag": tag, "text": text, **element_properties(tag, element.attrs)}
        )
    return records
