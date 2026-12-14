//! Standalone GPUI native Markdown preview & split-editor prototype.
//!
//! Uses `gpui-component` for standard UI widgets (`Editor`, `h_resizable`,
//! `Checkbox`, `Clipboard`, `ScrollableElement`) and renders `markdown_it::Document`
//! directly to native GPUI elements without HTML or WebView.

mod ir;

use std::io::{IsTerminal, Read};
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    AnyElement,
    App,
    Bounds,
    Context,
    Entity,
    FontStyle,
    FontWeight,
    HighlightStyle,
    InteractiveElement,
    InteractiveText,
    IntoElement,
    ParentElement,
    Render,
    ScrollHandle,
    SharedString,
    StatefulInteractiveElement,
    StrikethroughStyle,
    Styled,
    StyledImage,
    StyledText,
    Subscription,
    UnderlineStyle,
    Window,
    WindowBounds,
    WindowOptions,
    div,
    img,
    px,
    rgb,
    rgba,
    size,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::clipboard::Clipboard;
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::scroll::Scrollbar;
use gpui_component::{
    ActiveTheme,
    Disableable,
    Root,
    Theme,
    ThemeMode,
    h_resizable,
    resizable_panel,
};
use markdown_it::MarkdownIt;
use markdown_it::plugins::extra::tables::ColumnAlignment;

use crate::ir::{
    Block,
    InlineChunk,
    LinkTarget,
    PreviewSnapshot,
    RichText,
    RunStyle,
    build_parser,
    parse_to_snapshot,
};

struct MarkdownPreviewApp {
    parser: MarkdownIt,
    editor_state: Entity<EditorState>,
    snapshot: PreviewSnapshot,
    base_dir: Option<PathBuf>,
    preview_scroll: ScrollHandle,
    highlighted_footnote: Option<usize>,
    _subscription: Subscription,
}

impl MarkdownPreviewApp {
    fn new(
        initial_source: String,
        base_dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let parser = build_parser();
        let snapshot = parse_to_snapshot(&parser, &initial_source, 1);

        let editor_state = cx.new(|cx| {
            EditorState::new(window, cx)
                .default_value(initial_source)
                .soft_wrap(true)
        });

        let subscription = cx.subscribe_in(
            &editor_state,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let source = state.read(cx).value();
                    let next_rev = this.snapshot.revision + 1;
                    this.snapshot = parse_to_snapshot(&this.parser, source.as_ref(), next_rev);
                    cx.notify();
                }
            },
        );

        Self {
            parser,
            editor_state,
            snapshot,
            base_dir,
            preview_scroll: ScrollHandle::new(),
            highlighted_footnote: None,
            _subscription: subscription,
        }
    }

    fn activate_link(&mut self, target: &LinkTarget, cx: &mut Context<Self>) {
        match target {
            LinkTarget::Url(url) => cx.open_url(url),
            LinkTarget::FootnoteItem(number) => {
                self.highlighted_footnote = Some(*number);
                if let Some(block_idx) = self.snapshot.footnote_section_block {
                    self.preview_scroll.scroll_to_top_of_item(block_idx);
                } else {
                    self.preview_scroll.scroll_to_bottom();
                }
                cx.notify();
            }
            LinkTarget::FootnoteRef { number, sub_id } => {
                self.highlighted_footnote = None;
                if let Some(&block_idx) = self.snapshot.footnote_ref_blocks.get(&(*number, *sub_id))
                {
                    self.preview_scroll.scroll_to_top_of_item(block_idx);
                }
                cx.notify();
            }
        }
    }

    fn highlight_for(style: &RunStyle, cx: &App) -> HighlightStyle {
        let theme = cx.theme();
        let mut h = HighlightStyle::default();
        if style.bold {
            h.font_weight = Some(FontWeight::BOLD);
        }
        if style.italic {
            h.font_style = Some(FontStyle::Italic);
        }
        if style.strike {
            h.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.0),
                color: Some(theme.muted_foreground),
            });
        }
        if style.mark {
            h.background_color = Some(rgb(0x5c4d24).into());
            h.color = Some(rgb(0xfef3c7).into());
        }
        if style.code {
            h.background_color = Some(rgb(0x313640).into());
            h.color = Some(rgb(0xe5c07b).into());
        }
        if style.raw_html || style.unknown {
            h.background_color = Some(rgb(0x3b2f1e).into());
            h.color = Some(rgb(0xd19a66).into());
        }
        if style.math {
            h.background_color = Some(rgb(0x313640).into());
            h.color = Some(rgb(0x98c379).into());
            h.font_style = Some(FontStyle::Italic);
        }
        if style.footnote_ref {
            h.color = Some(theme.link);
            h.font_weight = Some(FontWeight::SEMIBOLD);
        }
        if style.link {
            h.color = Some(theme.link);
            h.underline = Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(theme.link),
                wavy: false,
            });
        }
        h
    }

    fn render_rich_text(
        &self,
        id_prefix: String,
        rt: &RichText,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let highlights: Vec<_> = rt
            .spans
            .iter()
            .map(|span| (span.range.clone(), Self::highlight_for(&span.style, cx)))
            .collect();

        let styled =
            StyledText::new(SharedString::from(rt.text.clone())).with_highlights(highlights);

        if rt.links.is_empty() {
            return styled.into_any_element();
        }

        let ranges: Vec<_> = rt.links.iter().map(|l| l.range.clone()).collect();
        let targets: Vec<LinkTarget> = rt.links.iter().map(|l| l.target.clone()).collect();
        let entity = cx.entity();

        InteractiveText::new(SharedString::from(id_prefix), styled)
            .on_click(ranges, move |idx, _window, cx| {
                if let Some(target) = targets.get(idx).cloned() {
                    entity.update(cx, |this, cx| this.activate_link(&target, cx));
                }
            })
            .into_any_element()
    }

    fn render_inlines(
        &self,
        id_prefix: &str,
        chunks: &[InlineChunk],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if chunks.len() == 1
            && let InlineChunk::RichText(rt) = &chunks[0]
        {
            return self.render_rich_text(format!("{id_prefix}-rt-0"), rt, cx);
        }

        let mut row = div().flex().flex_wrap().items_center().gap_1();
        for (idx, chunk) in chunks.iter().enumerate() {
            match chunk {
                InlineChunk::RichText(rt) => {
                    row = row.child(self.render_rich_text(format!("{id_prefix}-rt-{idx}"), rt, cx));
                }
                InlineChunk::Checkbox { checked } => {
                    let cb = Checkbox::new(SharedString::from(format!("{id_prefix}-cb-{idx}")))
                        .checked(*checked)
                        .disabled(true);
                    row = row.child(cb);
                }
                InlineChunk::Image { url, alt, title } => {
                    let fallback_label = match title {
                        Some(t) if !t.is_empty() => {
                            format!("Image fallback: {alt} ({url} — \"{t}\")")
                        }
                        _ => format!("Image fallback: {alt} ({url})"),
                    };
                    let fb_text = rgb(0xd19a66);

                    let image_el = if url.starts_with("http://") || url.starts_with("https://") {
                        img(SharedString::from(url.clone()))
                    } else {
                        let path = PathBuf::from(url);
                        let resolved = if path.is_relative() {
                            if let Some(base) = &self.base_dir {
                                base.join(&path)
                            } else {
                                path
                            }
                        } else {
                            path
                        };
                        img(resolved)
                    }
                    .max_w(px(480.0))
                    .rounded(px(6.0))
                    .with_fallback(move || {
                        div()
                            .px_3()
                            .py_2()
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(rgb(0x6b4e2e))
                            .bg(rgb(0x33281b))
                            .text_sm()
                            .text_color(fb_text)
                            .child(fallback_label.clone())
                            .into_any_element()
                    });

                    row = row.child(image_el);
                }
            }
        }
        row.into_any_element()
    }

    fn render_block(&self, id_prefix: String, block: &Block, cx: &mut Context<Self>) -> AnyElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let link_color = cx.theme().link;
        match block {
            Block::Heading { level, inlines } => {
                let font_size = match level {
                    1 => px(28.0),
                    2 => px(22.0),
                    3 => px(18.0),
                    4 => px(16.0),
                    _ => px(14.0),
                };
                let mut el = div()
                    .text_size(font_size)
                    .font_weight(FontWeight::BOLD)
                    .text_color(fg)
                    .mt_3()
                    .mb_1()
                    .child(self.render_inlines(&id_prefix, inlines, cx));
                if *level <= 2 {
                    el = el.pb_1().border_b_1().border_color(border);
                }
                el.into_any_element()
            }
            Block::Paragraph(inlines) => div()
                .text_size(px(15.0))
                .text_color(fg)
                .line_height(px(22.0))
                .child(self.render_inlines(&id_prefix, inlines, cx))
                .into_any_element(),
            Block::List {
                ordered,
                start,
                items,
            } => {
                let mut list_div = div().flex().flex_col().gap_1().pl_4();
                for (idx, item) in items.iter().enumerate() {
                    let is_task_item = matches!(
                        item.tight_inlines.first(),
                        Some(InlineChunk::Checkbox { .. })
                    );
                    let bullet = if *ordered {
                        format!("{}.", start + idx as u32)
                    } else {
                        "•".to_owned()
                    };
                    let mut content = div().flex_1().min_w_0().flex().flex_col().gap_1();
                    if !item.tight_inlines.is_empty() {
                        content = content.child(self.render_inlines(
                            &format!("{id_prefix}-li-{idx}-t"),
                            &item.tight_inlines,
                            cx,
                        ));
                    }
                    for (b_idx, child_block) in item.blocks.iter().enumerate() {
                        content = content.child(self.render_block(
                            format!("{id_prefix}-li-{idx}-b-{b_idx}"),
                            child_block,
                            cx,
                        ));
                    }
                    let mut row = div().flex().items_start().gap_2();
                    if !is_task_item {
                        row = row.child(div().w(px(22.0)).text_color(muted_fg).child(bullet));
                    }
                    list_div = list_div.child(row.child(content));
                }
                list_div.into_any_element()
            }
            Block::Blockquote(children) => {
                let mut quote = div()
                    .pl_3()
                    .py_2()
                    .pr_3()
                    .border_l_4()
                    .border_color(border)
                    .bg(muted)
                    .rounded_r(px(6.0))
                    .flex()
                    .flex_col()
                    .gap_2();
                for (idx, child) in children.iter().enumerate() {
                    quote =
                        quote.child(self.render_block(format!("{id_prefix}-q-{idx}"), child, cx));
                }
                quote.into_any_element()
            }
            Block::ThematicBreak => div()
                .my_2()
                .h(px(1.0))
                .w_full()
                .bg(border)
                .into_any_element(),
            Block::CodeBlock { lang, code } => {
                let lang_label = lang.as_deref().unwrap_or("plain").to_owned();
                let copy_id = SharedString::from(format!("{id_prefix}-copy"));

                div()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(border)
                    .bg(muted)
                    .overflow_hidden()
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().text_color(muted_fg).child(lang_label))
                            .child(
                                Clipboard::new(copy_id)
                                    .value(SharedString::from(code.clone()))
                                    .label("Copy"),
                            ),
                    )
                    .child(
                        div()
                            .p_3()
                            .text_sm()
                            .text_color(fg)
                            .child(code.strip_suffix('\n').unwrap_or(code).to_owned()),
                    )
                    .into_any_element()
            }
            Block::MathBlock(tex) => div()
                .p_3()
                .rounded(px(6.0))
                .border_1()
                .border_color(border)
                .bg(muted)
                .text_sm()
                .text_color(fg)
                .child(format!("$$\n{tex}\n$$"))
                .into_any_element(),
            Block::RawHtml(html) => div()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(0x6b4e2e))
                .bg(rgb(0x33281b))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xd19a66))
                        .child("Raw HTML (fallback)"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(fg)
                        .child(html.strip_suffix('\n').unwrap_or(html).to_owned()),
                )
                .into_any_element(),
            Block::Table {
                alignments,
                head,
                body,
            } => {
                let mut table_div = div()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(border)
                    .overflow_hidden()
                    .flex()
                    .flex_col();

                for (r_idx, row) in head.iter().enumerate() {
                    let mut row_div = div()
                        .flex()
                        .w_full()
                        .bg(muted)
                        .border_b_1()
                        .border_color(border);
                    for (c_idx, cell) in row.iter().enumerate() {
                        let align = alignments.get(c_idx).copied().unwrap_or_default();
                        let mut cell_div = div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_sm()
                            .text_color(fg);
                        cell_div = match align {
                            ColumnAlignment::Center => cell_div.flex().justify_center(),
                            ColumnAlignment::Right => cell_div.flex().justify_end(),
                            ColumnAlignment::Left | ColumnAlignment::None => cell_div,
                        };
                        row_div = row_div.child(cell_div.child(self.render_inlines(
                            &format!("{id_prefix}-th-{r_idx}-{c_idx}"),
                            cell,
                            cx,
                        )));
                    }
                    table_div = table_div.child(row_div);
                }

                for (r_idx, row) in body.iter().enumerate() {
                    let mut row_div = div().flex().w_full().border_b_1().border_color(border);
                    for (c_idx, cell) in row.iter().enumerate() {
                        let align = alignments.get(c_idx).copied().unwrap_or_default();
                        let mut cell_div = div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .text_sm()
                            .text_color(fg);
                        cell_div = match align {
                            ColumnAlignment::Center => cell_div.flex().justify_center(),
                            ColumnAlignment::Right => cell_div.flex().justify_end(),
                            ColumnAlignment::Left | ColumnAlignment::None => cell_div,
                        };
                        row_div = row_div.child(cell_div.child(self.render_inlines(
                            &format!("{id_prefix}-td-{r_idx}-{c_idx}"),
                            cell,
                            cx,
                        )));
                    }
                    table_div = table_div.child(row_div);
                }

                table_div.into_any_element()
            }
            Block::FootnoteSection(entries) => {
                let mut sec = div()
                    .mt_4()
                    .pt_3()
                    .border_t_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child("Footnotes"),
                    );
                for entry in entries {
                    let mut body = div().flex_1().min_w_0().flex().flex_col().gap_1();
                    for (idx, b) in entry.blocks.iter().enumerate() {
                        body = body.child(self.render_block(
                            format!("{id_prefix}-fn-{}-{idx}", entry.number),
                            b,
                            cx,
                        ));
                    }
                    let number = entry.number;
                    let is_highlighted = self.highlighted_footnote == Some(number);
                    let mut entry_row = div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded(px(4.0));
                    if is_highlighted {
                        entry_row = entry_row.bg(rgba(0x74ade826));
                    }
                    sec = sec.child(
                        entry_row
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id_prefix}-fn-num-{number}")))
                                    .text_sm()
                                    .text_color(link_color)
                                    .cursor_pointer()
                                    .child(format!("[{number}]"))
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        this.activate_link(
                                            &LinkTarget::FootnoteRef { number, sub_id: 1 },
                                            cx,
                                        );
                                    })),
                            )
                            .child(body),
                    );
                }
                sec.into_any_element()
            }
            Block::Unknown {
                type_name,
                fallback_text,
            } => div()
                .p_2()
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(0x6b4e2e))
                .bg(rgb(0x33281b))
                .text_sm()
                .text_color(rgb(0xd19a66))
                .child(format!("Unknown block ({type_name}): {fallback_text}"))
                .into_any_element(),
        }
    }
}

impl Render for MarkdownPreviewApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;

        let editor_pane = div().size_full().child(
            Editor::new(&self.editor_state)
                .h_full()
                .appearance(false)
                .bordered(false),
        );

        let mut preview_scroll_div = div()
            .id("preview-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            .p_6()
            .bg(bg)
            .flex()
            .flex_col()
            .gap_3();

        for (idx, block) in self.snapshot.blocks.iter().enumerate() {
            preview_scroll_div =
                preview_scroll_div.child(div().w_full().flex_shrink_0().child(self.render_block(
                    format!("blk-{idx}"),
                    block,
                    cx,
                )));
        }

        let preview_pane = div()
            .relative()
            .size_full()
            .bg(bg)
            .child(preview_scroll_div)
            .child(Scrollbar::vertical(&self.preview_scroll));

        div().size_full().bg(bg).child(
            h_resizable("markdown-split")
                .child(resizable_panel().child(editor_pane))
                .child(resizable_panel().child(preview_pane)),
        )
    }
}

struct InputSource {
    label: String,
    content: String,
    base_dir: Option<PathBuf>,
}

fn default_input_source() -> InputSource {
    let readme_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../README.md");
    let readme_path = readme_path.canonicalize().unwrap_or(readme_path);
    let content = std::fs::read_to_string(&readme_path)
        .unwrap_or_else(|err| panic!("failed to read `{}`: {err}", readme_path.display()));
    InputSource {
        label: readme_path.display().to_string(),
        content,
        base_dir: readme_path.parent().map(PathBuf::from),
    }
}

fn load_input_source(file_arg: Option<&str>) -> InputSource {
    match file_arg {
        Some("-") => {
            let mut content = String::new();
            std::io::stdin()
                .read_to_string(&mut content)
                .expect("failed to read markdown from stdin");
            InputSource {
                label: "stdin".to_owned(),
                content,
                base_dir: std::env::current_dir().ok(),
            }
        }
        Some(path_str) => {
            let path = PathBuf::from(path_str);
            let content = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("failed to read `{}`: {err}", path.display()));
            let base_dir = path.parent().map(PathBuf::from).or_else(|| std::env::current_dir().ok());
            InputSource {
                label: path.display().to_string(),
                content,
                base_dir,
            }
        }
        None if !std::io::stdin().is_terminal() => {
            let mut content = String::new();
            std::io::stdin()
                .read_to_string(&mut content)
                .expect("failed to read markdown from stdin");
            if content.is_empty() {
                default_input_source()
            } else {
                InputSource {
                    label: "stdin".to_owned(),
                    content,
                    base_dir: std::env::current_dir().ok(),
                }
            }
        }
        None => default_input_source(),
    }
}

fn run_headless_bench(input: &InputSource) {
    let md = build_parser();
    let src = input.content.as_str();

    println!("| Source | Bytes | Blocks | Parse (µs) | IR Convert (µs) | Total (µs) |");
    println!("| --- | ---: | ---: | ---: | ---: | ---: |");
    let _ = parse_to_snapshot(&md, src, 0);
    let mut best_parse = u128::MAX;
    let mut best_ir = u128::MAX;
    let mut blocks = 0;
    for rev in 1..=5 {
        let snap = parse_to_snapshot(&md, src, rev);
        best_parse = best_parse.min(snap.parse_us);
        best_ir = best_ir.min(snap.ir_us);
        blocks = snap.block_count;
    }
    println!(
        "| {} | {} | {blocks} | {best_parse} | {best_ir} | {} |",
        input.label,
        src.len(),
        best_parse + best_ir
    );
}

fn apply_zed_one_dark_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let theme = Theme::global_mut(cx);
    // Zed default "One Dark" inspired palette
    theme.background = rgb(0x282c33).into();
    theme.foreground = rgb(0xdce0e5).into();
    theme.muted = rgb(0x21252b).into();
    theme.muted_foreground = rgb(0x878a98).into();
    theme.border = rgb(0x3a3f4b).into();
    theme.input = rgb(0x3a3f4b).into();
    theme.secondary = rgb(0x2f343e).into();
    theme.accent = rgb(0x313640).into();
    theme.primary = rgb(0x74ade8).into();
    theme.primary_foreground = rgb(0x1b1e23).into();
    theme.link = rgb(0x74ade8).into();
    theme.selection = rgba(0x3e628866).into();
}

fn main() {
    let mut bench = false;
    let mut file_arg: Option<String> = None;

    for arg in std::env::args().skip(1) {
        if arg == "--bench" {
            bench = true;
        } else if file_arg.is_none() {
            file_arg = Some(arg);
        }
    }

    let input = load_input_source(file_arg.as_deref());

    if bench {
        run_headless_bench(&input);
        return;
    }

    let initial_source = input.content;
    let base_dir = input.base_dir;

    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            apply_zed_one_dark_theme(cx);

            let window_bounds = Bounds::centered(None, size(px(1200.0), px(820.0)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(window_bounds)),
                    ..Default::default()
                },
                move |window, cx| {
                    let view = cx.new(|cx| {
                        MarkdownPreviewApp::new(initial_source, base_dir, window, cx)
                    });
                    cx.new(|cx| Root::new(view, window, cx))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(err) = opening.await {
                    eprintln!("failed to open GPUI preview window: {err:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}
