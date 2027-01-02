// Gukhanmun: Markdown adapter for Gukhanmun.
// Copyright (C) 2026–2027  Hong Minhee
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! Markdown reader and writer for Gukhanmun.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::fmt;
use std::fmt::Write as _;
use std::iter::Peekable;

use gukhanmun_core::{
    ContextWindow, EngineOptions, HanjaDictionary, InputToken, RenderOptions, RenderedToken, Scope,
    ScopeData, mark_homophones, process_tokens_iter_with_options, render_tokens_iter,
};
use gukhanmun_html::{InlineHtml, classify_inline_html, is_korean_lang};
use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd};

/// Adapter-owned scope data for Markdown documents.
///
/// The value stores the Markdown event or inline-HTML element represented by
/// the scope plus the effective policy flags consumed by the core pipeline.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownScopeData {
    node: MarkdownNode,
    preserve: bool,
    allows_inline_markup: bool,
    block_boundary: bool,
}

impl MarkdownScopeData {
    /// Returns whether text in this scope should pass through unchanged.
    pub fn is_preserve(&self) -> bool {
        self.preserve
    }

    /// Returns whether this scope resets block-oriented middleware state.
    pub fn is_block_boundary(&self) -> bool {
        self.block_boundary
    }
}

impl ScopeData for MarkdownScopeData {
    fn punctuation_boundary(&self) -> gukhanmun_core::PunctuationBoundary {
        use gukhanmun_core::PunctuationBoundary as B;
        match &self.node {
            MarkdownNode::Leaf(LeafNode::SoftBreak | LeafNode::HardBreak) => B::LineBreak,
            MarkdownNode::InlineHtmlElement { end_tag_name, .. }
                if end_tag_name.eq_ignore_ascii_case("br") =>
            {
                B::LineBreak
            }
            _ if self.block_boundary => B::Block,
            MarkdownNode::Container(Tag::Image { .. }) => B::Preserve,
            _ if self.preserve => B::Opaque,
            MarkdownNode::Container(
                Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. },
            ) => B::Transparent,
            MarkdownNode::InlineHtmlElement { end_tag_name, .. }
                if matches!(
                    end_tag_name.to_ascii_lowercase().as_str(),
                    "a" | "em"
                        | "strong"
                        | "span"
                        | "b"
                        | "i"
                        | "q"
                        | "cite"
                        | "abbr"
                        | "sub"
                        | "sup"
                        | "s"
                        | "u"
                        | "small"
                        | "mark"
                        | "del"
                        | "ins"
                ) =>
            {
                B::Transparent
            }
            _ => B::Opaque,
        }
    }

    fn is_preserve(&self) -> bool {
        self.preserve
    }

    fn allows_inline_markup(&self) -> bool {
        self.allows_inline_markup
    }

    fn is_block_boundary(&self) -> bool {
        self.block_boundary
    }

    fn is_section_boundary(&self) -> bool {
        matches!(&self.node, MarkdownNode::Container(Tag::Heading { .. }))
    }
}

/// Error returned when Markdown reading or serialization fails.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MarkdownError {
    /// Markdown serialization failed.
    #[error("failed to serialize Markdown: {source}")]
    Serialize {
        /// Underlying serializer error.
        #[source]
        source: pulldown_cmark_to_cmark::Error,
    },
}

impl From<pulldown_cmark_to_cmark::Error> for MarkdownError {
    fn from(source: pulldown_cmark_to_cmark::Error) -> Self {
        Self::Serialize { source }
    }
}

/// Selects the Markdown dialect the parser recognises.
///
/// The variant controls which pulldown-cmark extensions are enabled.  Use
/// [`MarkdownVariant::CommonMark`] for strict CommonMark input and
/// [`MarkdownVariant::Gfm`] to also parse tables, footnotes, strikethrough,
/// and task lists as defined by GitHub Flavored Markdown.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MarkdownVariant {
    /// CommonMark only—no GFM extensions.
    #[default]
    CommonMark,
    /// GitHub Flavored Markdown: tables, footnotes, strikethrough, task lists.
    Gfm,
}

/// Reads Markdown into the core input-token stream.
///
/// Inline HTML tags are represented as scopes so their `lang` and
/// preserved-tag policy affects text until the corresponding inline HTML close
/// tag is read.  Pass [`MarkdownVariant::Gfm`] to enable GFM extensions.
///
/// # Recovery
///
/// The Markdown reader surfaces **no** recoverable reader errors, so it has no
/// fallible (`Result`-yielding) variant and ignores the
/// [`Recovery`](gukhanmun_core::Recovery) policy: `pulldown-cmark` is a total
/// parser that never rejects input, and malformed inline HTML is preserved
/// verbatim rather than reported.  A future extension could lift inline-HTML
/// malformations by routing `Event::Html` / `Event::InlineHtml` through the
/// HTML crate's fallible
/// [`try_read_html_fragment_iter`](https://docs.rs/gukhanmun-html) and
/// re-emitting the resulting [`RecoverableInputError`](gukhanmun_core::RecoverableInputError)s;
/// that is intentionally not done today.
pub fn read_markdown(input: &str, variant: MarkdownVariant) -> Vec<InputToken<MarkdownScopeData>> {
    read_markdown_iter(input, variant).collect()
}

/// Reads Markdown as an iterator over core input tokens.
///
/// `pulldown-cmark` still parses from a complete `&str`, but this API lets the
/// rest of the Gukhanmun pipeline compose token streams without a `Vec`
/// boundary at the adapter edge.
pub fn read_markdown_iter(
    input: &str,
    variant: MarkdownVariant,
) -> std::vec::IntoIter<InputToken<MarkdownScopeData>> {
    Reader::new(input, variant).read().into_iter()
}

/// Writes rendered Markdown tokens back to Markdown text.
///
/// The writer serializes through `pulldown-cmark-to-cmark`, so Markdown syntax
/// is preserved semantically rather than byte-for-byte.  [`RenderedToken::Text`]
/// is written as literal text: `pulldown-cmark` has already decoded backslash
/// escapes and character references by the time text reaches the writer, so
/// the writer re-escapes the characters that could otherwise form inline or
/// block markup.  [`RenderedToken::Verbatim`] (raw inline HTML), code spans,
/// code blocks, and HTML blocks pass through untouched.
pub fn write_markdown(
    tokens: impl IntoIterator<Item = RenderedToken<MarkdownScopeData>>,
) -> Result<String, MarkdownError> {
    let mut output = String::new();
    write_markdown_to_fmt(tokens, &mut output)?;
    Ok(output)
}

/// Markdown writer policy. Defaults preserve the existing serializer behavior.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MarkdownWriteOptions {
    /// Protect ordinary text from becoming Markdown syntax after normalization.
    /// ASCII punctuation is represented as numeric references. Inline emphasis
    /// uses local HTML tags where entity serialization cannot prove flanking.
    pub protect_text_syntax: bool,
}
/// Writes normalized Markdown without allowing text to become structural syntax.
/// Code, raw HTML, image descriptions and unchanged autolinks retain their own
/// serialization policy. Link destinations and titles are never transformed.
pub fn write_markdown_with_options(
    tokens: impl IntoIterator<Item = RenderedToken<MarkdownScopeData>>,
    options: MarkdownWriteOptions,
) -> Result<String, MarkdownError> {
    if !options.protect_text_syntax {
        return write_markdown(tokens);
    }
    let mut source = RenderedEvents {
        tokens: tokens.into_iter().peekable(),
        stack: Vec::new(),
        at_line_start: true,
        // The protection pass below encodes source text itself; encoding it
        // here too would double-escape every character reference.
        encode_source_text: false,
        last_was_annotation: false,
    };
    let mut events = Vec::new();
    let mut preserved = Vec::new();
    let mut annotated = Vec::new();
    while let Some(event) = source.next() {
        // Breaks are preserving leaf scopes, but their serialization policy
        // belongs to the parent. Text uses the reader's effective scope flag.
        let data = if matches!(event, Event::SoftBreak | Event::HardBreak) {
            source.stack.iter().rev().nth(1)
        } else {
            source.stack.last()
        };
        preserved.push(data.is_some_and(|d| d.is_preserve()));
        annotated.push(source.last_was_annotation);
        events.push(event);
    }
    let events = protect_events(events, &preserved, &annotated);
    let mut out = String::new();
    pulldown_cmark_to_cmark::cmark(events.into_iter(), &mut out)?;
    Ok(out)
}
fn protect_events(
    mut events: Vec<Event<'static>>,
    preserved: &[bool],
    annotated: &[bool],
) -> Vec<Event<'static>> {
    // An autolink serializer derives its destination from its label. Lower only
    // changed labels to inline links before escaping the displayed text.
    let mut untouched_autolinks = std::collections::BTreeSet::new();
    for i in 0..events.len() {
        if let Event::Start(Tag::Link {
            link_type: LinkType::Autolink | LinkType::Email,
            dest_url,
            ..
        }) = &events[i]
        {
            let mut label = String::new();
            let mut end = i + 1;
            while end < events.len() && !matches!(events[end], Event::End(TagEnd::Link)) {
                if let Event::Text(t) = &events[end] {
                    label.push_str(t)
                }
                end += 1;
            }
            if label == dest_url.as_ref()
                || dest_url.strip_prefix("mailto:") == Some(label.as_str())
            {
                untouched_autolinks.insert(i);
            } else if let Event::Start(Tag::Link { link_type, .. }) = &mut events[i] {
                *link_type = LinkType::Inline;
            }
        }
    }
    // Force only code/image/autolink container policies through descendants.
    // The second flag records whether this start was lowered to HTML, so an
    // effective language override cannot change how its closing event is emitted.
    let mut stack = Vec::<(bool, bool)>::new();
    let mut out = Vec::new();
    let mut raw_emphasis_depth = 0usize;
    for (i, event) in events.iter().enumerate() {
        match event {
            Event::Start(tag) => {
                let forced = stack.last().is_some_and(|f| f.0)
                    || matches!(tag, Tag::CodeBlock(_) | Tag::Image { .. })
                    || untouched_autolinks.contains(&i);
                let preserve = forced || preserved[i];
                let markup = match tag {
                    Tag::Emphasis => Some("<em>"),
                    Tag::Strong => Some("<strong>"),
                    Tag::Strikethrough => Some("<del>"),
                    _ => None,
                };
                stack.push((forced, !preserve && markup.is_some()));
                if !preserve && let Some(markup) = markup {
                    raw_emphasis_depth += 1;
                    out.push(Event::InlineHtml(markup.into()));
                } else {
                    out.push(event.clone());
                }
            }
            Event::End(tag) => {
                let lowered = stack.pop().is_some_and(|f| f.1);
                let markup = match tag {
                    TagEnd::Emphasis => Some("</em>"),
                    TagEnd::Strong => Some("</strong>"),
                    TagEnd::Strikethrough => Some("</del>"),
                    _ => None,
                };
                if lowered && let Some(markup) = markup {
                    raw_emphasis_depth -= 1;
                    out.push(Event::InlineHtml(markup.into()));
                } else {
                    out.push(event.clone());
                }
            }
            Event::HardBreak
                if raw_emphasis_depth > 0
                    && !stack.last().is_some_and(|f| f.0)
                    && !preserved[i] =>
            {
                // Keep an opening emphasis tag from being the only tag before
                // a line break, which would start a CommonMark HTML block.
                // A real SoftBreak event lets the serializer indent list lines.
                out.push(Event::InlineHtml("<br />".into()));
                out.push(Event::SoftBreak);
            }
            Event::Text(text)
                if !stack.last().is_some_and(|f| f.0) && !preserved[i] && !annotated[i] =>
            {
                let before_softbreak = events[i + 1..]
                    .iter()
                    .find(|e| !matches!(e, Event::End(_)))
                    .is_some_and(|e| matches!(e, Event::SoftBreak));
                let trailing = text.len() - text.trim_end_matches(' ').len();
                let mut plain = String::new();
                for (offset, c) in text.char_indices() {
                    if c.is_ascii_punctuation()
                        || matches!(c, '\r' | '\n')
                        || (c == ' ' && before_softbreak && offset >= text.len() - trailing)
                    {
                        if !plain.is_empty() {
                            out.push(Event::Text(std::mem::take(&mut plain).into()));
                        }
                        out.push(Event::InlineHtml(format!("&#{};", c as u32).into()));
                    } else {
                        plain.push(c)
                    }
                }
                if !plain.is_empty() {
                    out.push(Event::Text(plain.into()));
                }
            }
            _ => out.push(event.clone()),
        }
    }
    out
}

/// Writes rendered Markdown tokens to a [`fmt::Write`] sink.
///
/// `pulldown-cmark` parses from a complete `&str`, so the Markdown reader is
/// not fully incremental.  This writer still consumes the rendered token stream
/// lazily and avoids collecting an intermediate event vector before
/// serialization.
pub fn write_markdown_to_fmt(
    tokens: impl IntoIterator<Item = RenderedToken<MarkdownScopeData>>,
    output: impl fmt::Write,
) -> Result<(), MarkdownError> {
    pulldown_cmark_to_cmark::cmark(rendered_tokens_to_events(tokens), output)?;
    Ok(())
}

/// Converts Markdown with default engine options.
///
/// `render` accepts either a [`gukhanmun_core::RenderMode`] or a fully
/// constructed [`RenderOptions`] value.
pub fn convert_markdown<D, R>(
    input: &str,
    dictionary: &D,
    render: R,
    variant: MarkdownVariant,
) -> Result<String, MarkdownError>
where
    D: HanjaDictionary + ?Sized,
    R: Into<RenderOptions>,
{
    convert_markdown_with_options(input, dictionary, render, EngineOptions::default(), variant)
}

/// Converts Markdown with explicit engine options.
pub fn convert_markdown_with_options<D, R>(
    input: &str,
    dictionary: &D,
    render: R,
    options: EngineOptions,
    variant: MarkdownVariant,
) -> Result<String, MarkdownError>
where
    D: HanjaDictionary + ?Sized,
    R: Into<RenderOptions>,
{
    let input_tokens = read_markdown(input, variant);
    let output_tokens = process_tokens_iter_with_options(input_tokens, dictionary, options);
    let output_tokens = mark_homophones(output_tokens, dictionary, ContextWindow::PerBlock);
    let rendered_tokens = render_tokens_iter(output_tokens, render);
    write_markdown(rendered_tokens)
}

#[derive(Clone, Debug, PartialEq)]
enum MarkdownNode {
    Container(Tag<'static>),
    Leaf(LeafNode),
    InlineHtmlElement {
        raw_start: String,
        end_tag_name: String,
        omit_end_tag: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum LeafNode {
    Code(String),
    Html(String),
    InlineHtml(String),
    InlineMath(String),
    DisplayMath(String),
    FootnoteReference(String),
    SoftBreak,
    HardBreak,
    Rule,
    TaskListMarker(bool),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct HtmlContext {
    tag_name: String,
    tag_preserve: bool,
    text_only_ancestor: bool,
    lang: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum OpenScope {
    Container(Tag<'static>),
    InlineHtml(HtmlContext),
}

#[derive(Clone, Debug)]
struct Reader<'a> {
    input: &'a str,
    variant: MarkdownVariant,
    html_stack: Vec<HtmlContext>,
    open_scopes: Vec<OpenScope>,
    pending_reopen: Vec<Tag<'static>>,
    output: Vec<InputToken<MarkdownScopeData>>,
}

impl<'a> Reader<'a> {
    fn new(input: &'a str, variant: MarkdownVariant) -> Self {
        Self {
            input,
            variant,
            html_stack: Vec::new(),
            open_scopes: Vec::new(),
            pending_reopen: Vec::new(),
            output: Vec::new(),
        }
    }

    fn read(mut self) -> Vec<InputToken<MarkdownScopeData>> {
        for event in Parser::new_ext(self.input, markdown_options(self.variant)) {
            match event {
                Event::Start(tag) => self.push_container(tag.into_static()),
                Event::End(tag) => self.push_container_end(tag),
                Event::Text(text) => self.push_text(&text),
                Event::Code(text) => self.push_leaf(LeafNode::Code(text.to_string())),
                Event::Html(text) => self.push_leaf(LeafNode::Html(text.to_string())),
                Event::InlineHtml(html) => self.push_inline_html(&html),
                Event::InlineMath(text) => self.push_leaf(LeafNode::InlineMath(text.to_string())),
                Event::DisplayMath(text) => {
                    self.push_leaf(LeafNode::DisplayMath(text.to_string()));
                }
                Event::FootnoteReference(text) => {
                    self.push_leaf(LeafNode::FootnoteReference(text.to_string()));
                }
                Event::SoftBreak => self.push_leaf(LeafNode::SoftBreak),
                Event::HardBreak => self.push_leaf(LeafNode::HardBreak),
                Event::Rule => self.push_leaf(LeafNode::Rule),
                Event::TaskListMarker(checked) => self.push_leaf(LeafNode::TaskListMarker(checked)),
            }
        }
        self.output
    }

    fn push_container(&mut self, tag: Tag<'static>) {
        self.flush_pending_reopen();
        self.open_container(tag);
    }

    fn open_container(&mut self, tag: Tag<'static>) {
        let intrinsic_preserve = matches!(tag, Tag::CodeBlock(_) | Tag::HtmlBlock);
        let preserve = intrinsic_preserve || self.active_html_preserve();
        // Markup permission is independent of `preserve`: preserve-only
        // ancestors (code blocks, non-Korean lang scopes) skip text
        // conversion, so no annotation arises that would emit markup, but
        // they do not structurally forbid markup at deeper allow-markup
        // positions. The actual restriction is HTML5's text-only content
        // model, inherited from ancestor inline HTML such as `<title>` or
        // `<option>`.
        let allows_inline_markup = !self.active_html_text_only_ancestor();
        let scope = MarkdownScopeData {
            preserve,
            allows_inline_markup,
            block_boundary: is_markdown_block_boundary(&tag),
            node: MarkdownNode::Container(tag.clone()),
        };
        self.output.push(InputToken::Open(Scope::new(scope)));
        self.open_scopes.push(OpenScope::Container(tag));
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.pending_reopen.is_empty() {
            let leading_whitespace_end = text
                .char_indices()
                .find_map(|(index, character)| (!character.is_whitespace()).then_some(index))
                .unwrap_or(text.len());
            if leading_whitespace_end > 0 {
                self.push_text_immediate(&text[..leading_whitespace_end]);
            }
            if leading_whitespace_end == text.len() {
                return;
            }
            self.flush_pending_reopen();
            self.push_text_immediate(&text[leading_whitespace_end..]);
            return;
        }
        self.push_text_immediate(text);
    }

    fn push_text_immediate(&mut self, text: &str) {
        match self.output.last_mut() {
            Some(InputToken::Text(existing)) => existing.push_str(text),
            _ => self.output.push(InputToken::Text(text.to_owned())),
        }
    }

    fn push_container_end(&mut self, tag: TagEnd) {
        if self.close_pending_container(tag) {
            return;
        }
        if is_markdown_block_end(tag) {
            self.pending_reopen.clear();
            self.close_active_html_scopes();
        }
        self.close_markdown_container(tag);
    }

    fn close_active_html_scopes(&mut self) {
        while let Some(position) = self
            .open_scopes
            .iter()
            .rposition(|scope| matches!(scope, OpenScope::InlineHtml(_)))
        {
            self.close_html_scope_at(position, false);
        }
    }

    fn active_html_preserve(&self) -> bool {
        self.html_stack.last().is_some_and(HtmlContext::preserve)
    }

    /// Returns `true` when any enclosing inline HTML element has a text-only
    /// content model. The lookup walks the whole stack rather than only the
    /// top because Markdown containers (emphasis, list items, …) may sit
    /// between the text-only element and the current cursor.
    fn active_html_text_only_ancestor(&self) -> bool {
        self.html_stack
            .iter()
            .any(|context| context.text_only_ancestor)
    }

    fn push_leaf(&mut self, node: LeafNode) {
        self.flush_pending_reopen();
        let scope = MarkdownScopeData {
            preserve: true,
            allows_inline_markup: false,
            block_boundary: false,
            node: MarkdownNode::Leaf(node),
        };
        self.output.push(InputToken::Open(Scope::new(scope)));
        self.output.push(InputToken::Close);
    }

    fn push_inline_html(&mut self, html: &str) {
        match classify_inline_html(html) {
            InlineHtml::NonElement => {
                self.push_leaf(LeafNode::InlineHtml(html.to_owned()));
            }
            InlineHtml::EndTag { .. } => self.push_inline_html_end(html),
            InlineHtml::StartTag(_) => self.push_inline_html_start(html),
            InlineHtml::Malformed => {
                tracing::debug!(html, "malformed inline HTML fragment");
                self.push_leaf(LeafNode::InlineHtml(html.to_owned()));
            }
        }
    }

    fn push_inline_html_start(&mut self, html: &str) {
        self.flush_pending_reopen();
        let tag = match classify_inline_html(html) {
            InlineHtml::StartTag(tag) => tag,
            _ => {
                tracing::debug!(html, "malformed inline HTML start tag");
                self.push_leaf(LeafNode::InlineHtml(html.to_owned()));
                return;
            }
        };
        let context = self.context_for(
            &tag.tag_name,
            tag.lang.as_deref(),
            tag.is_preserved_tag,
            tag.is_text_only_content,
        );
        let scope = MarkdownScopeData {
            preserve: context.preserve(),
            // Decoupled from `preserve` for the same reason as in the HTML
            // adapter: preserve disables text conversion, but does not
            // restrict markup at deeper positions where conversion resumes.
            allows_inline_markup: !tag.is_text_only_content && !context.text_only_ancestor,
            block_boundary: false,
            node: MarkdownNode::InlineHtmlElement {
                raw_start: tag.raw_start_tag,
                end_tag_name: tag.end_tag_name,
                omit_end_tag: tag.omit_end_tag,
            },
        };

        self.output.push(InputToken::Open(Scope::new(scope)));
        if tag.omit_end_tag {
            self.output.push(InputToken::Close);
        } else {
            self.html_stack.push(context.clone());
            self.open_scopes.push(OpenScope::InlineHtml(context));
        }
    }

    fn push_inline_html_end(&mut self, html: &str) {
        self.flush_pending_reopen();
        let tag_name = match classify_inline_html(html) {
            InlineHtml::EndTag { tag_name } => tag_name,
            _ => {
                tracing::debug!(html, "malformed inline HTML end tag: unparseable tag name");
                self.push_leaf(LeafNode::InlineHtml(html.to_owned()));
                return;
            }
        };
        let Some(stack_position) = self.open_scopes.iter().rposition(
            |scope| matches!(scope, OpenScope::InlineHtml(context) if context.tag_name == tag_name),
        ) else {
            tracing::debug!(
                html,
                "unmatched inline HTML close tag: no matching open scope"
            );
            self.push_leaf(LeafNode::InlineHtml(html.to_owned()));
            return;
        };

        self.close_html_scope_at(stack_position, true);
    }

    fn context_for(
        &self,
        tag_name: &str,
        tag_lang: Option<&str>,
        tag_is_preserved: bool,
        tag_is_text_only: bool,
    ) -> HtmlContext {
        let parent_tag_preserve = self
            .html_stack
            .last()
            .is_some_and(|context| context.tag_preserve);
        let parent_text_only_ancestor = self
            .html_stack
            .last()
            .is_some_and(|context| context.text_only_ancestor);
        let tag_preserve = parent_tag_preserve || tag_is_preserved;
        let lang = tag_lang.map(|s| s.to_owned()).or_else(|| {
            self.html_stack
                .last()
                .and_then(|context| context.lang.as_ref().cloned())
        });
        HtmlContext {
            tag_name: tag_name.to_owned(),
            tag_preserve,
            text_only_ancestor: parent_text_only_ancestor || tag_is_text_only,
            lang,
        }
    }

    fn close_markdown_container(&mut self, tag: TagEnd) {
        let Some(stack_position) = self.open_scopes.iter().rposition(|scope| match scope {
            OpenScope::Container(open_tag) => open_tag.to_end() == tag,
            OpenScope::InlineHtml(_) => false,
        }) else {
            return;
        };

        while self.open_scopes.len() > stack_position {
            match self
                .open_scopes
                .pop()
                .expect("open scope stack is non-empty")
            {
                OpenScope::Container(_) => self.output.push(InputToken::Close),
                OpenScope::InlineHtml(_) => {
                    self.html_stack.pop();
                    self.output.push(InputToken::Close);
                }
            }
        }
    }

    fn close_html_scope_at(&mut self, stack_position: usize, reopen_markdown: bool) {
        let mut reopen = Vec::new();
        while self.open_scopes.len() > stack_position {
            match self
                .open_scopes
                .pop()
                .expect("open scope stack is non-empty")
            {
                OpenScope::Container(tag) => {
                    self.output.push(InputToken::Close);
                    if reopen_markdown {
                        reopen.push(tag);
                    }
                }
                OpenScope::InlineHtml(_) => {
                    self.html_stack.pop();
                    self.output.push(InputToken::Close);
                }
            }
        }

        for tag in reopen.into_iter().rev() {
            self.pending_reopen.push(tag);
        }
    }

    fn flush_pending_reopen(&mut self) {
        if self.pending_reopen.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_reopen);
        for tag in pending {
            self.open_container(tag);
        }
    }

    fn close_pending_container(&mut self, tag: TagEnd) -> bool {
        let Some(position) = self
            .pending_reopen
            .iter()
            .rposition(|open_tag| open_tag.to_end() == tag)
        else {
            return false;
        };
        self.pending_reopen.truncate(position);
        true
    }
}

impl HtmlContext {
    fn preserve(&self) -> bool {
        self.tag_preserve || self.lang.as_ref().is_some_and(|lang| !is_korean_lang(lang))
    }
}

fn rendered_tokens_to_events(
    tokens: impl IntoIterator<Item = RenderedToken<MarkdownScopeData>>,
) -> impl Iterator<Item = Event<'static>> {
    RenderedEvents {
        tokens: tokens.into_iter().peekable(),
        stack: Vec::new(),
        at_line_start: true,
        encode_source_text: true,
        last_was_annotation: false,
    }
}

struct RenderedEvents<I: Iterator> {
    tokens: Peekable<I>,
    stack: Vec<MarkdownScopeData>,
    at_line_start: bool,
    /// Whether source text is encoded here, or left for the protection pass.
    encode_source_text: bool,
    /// Whether the event most recently yielded came from an annotation token.
    last_was_annotation: bool,
}

impl<I> Iterator for RenderedEvents<I>
where
    I: Iterator<Item = RenderedToken<MarkdownScopeData>>,
{
    type Item = Event<'static>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            self.last_was_annotation = false;
            let token = self.tokens.next()?;
            match token {
                RenderedToken::Open(scope) => {
                    let data = scope.into_data();
                    self.at_line_start = opens_at_line_start(&data);
                    let event = open_event(&data);
                    self.stack.push(data);
                    return Some(event);
                }
                RenderedToken::Close => {
                    if let Some(data) = self.stack.pop() {
                        self.at_line_start = closes_at_line_start(&data, self.at_line_start);
                        if let Some(event) = close_event(&data) {
                            return Some(event);
                        }
                    }
                }
                RenderedToken::Text(mut text) => {
                    // The engine emits one text token per annotation, so a
                    // logical run can arrive as several adjacent tokens.
                    // Coalesce them before escaping: a marker or a trailing
                    // `!` must not be split across a token boundary, and an
                    // empty token must not hide the following link from the
                    // lookahead.
                    while matches!(self.tokens.peek(), Some(RenderedToken::Text(_))) {
                        if let Some(RenderedToken::Text(more)) = self.tokens.next() {
                            text.push_str(&more);
                        }
                    }
                    if text.is_empty() {
                        continue;
                    }
                    // The protection pass leaves preserved and image-descendant
                    // text untouched, so those scopes must be encoded here even
                    // in protected mode to match the plain writer.
                    let encode_for_skipped_scope =
                        self.stack.last().is_some_and(|data| data.is_preserve())
                            || self.stack.iter().any(|data| {
                                matches!(&data.node, MarkdownNode::Container(Tag::Image { .. }))
                            });
                    let encode_here = self.encode_source_text || encode_for_skipped_scope;
                    let mut encoded = if !encode_here || stack_is_raw(&self.stack) {
                        text.clone()
                    } else {
                        let in_table = self.stack.iter().any(|data| {
                            matches!(&data.node, MarkdownNode::Container(Tag::Table(_)))
                        });
                        let at_heading_end =
                            matches!(
                                self.stack.last().map(|data| &data.node),
                                Some(MarkdownNode::Container(Tag::Heading { .. }))
                            ) && matches!(self.tokens.peek(), None | Some(RenderedToken::Close));
                        let at_line_end = matches!(
                            self.tokens.peek(),
                            Some(RenderedToken::Open(scope))
                                if matches!(
                                    &scope.data().node,
                                    MarkdownNode::Leaf(LeafNode::SoftBreak | LeafNode::HardBreak)
                                )
                        );
                        encode_markdown_text(
                            &text,
                            self.at_line_start,
                            in_table,
                            at_heading_end,
                            at_line_end,
                        )
                    };
                    self.at_line_start = text.ends_with('\n');
                    if encode_here
                        && encoded.ends_with('!')
                        && next_is_link_like(self.tokens.peek())
                    {
                        // The serializer escapes a trailing `!` before a
                        // link-like event as `\!`; some downstream formatters
                        // (hongdown) drop a backslash at the start of a text
                        // node, which would recreate an image.  A character
                        // reference survives that round trip.
                        encoded.pop();
                        encoded.push_str("&#33;");
                    }
                    return Some(Event::Text(CowStr::from(encoded)));
                }
                RenderedToken::Annotated(text) => {
                    self.last_was_annotation = true;
                    // Annotation text is generated data, so it needs the
                    // source-text encoding plus two annotation-only guards:
                    // U+200B separators that stop GFM from completing a URL or
                    // e-mail across a reading, and U+200B for an empty
                    // reading, which would otherwise delete the boundary
                    // before a tag.
                    let at_line_start = self.at_line_start;
                    self.at_line_start = false;
                    if text.is_empty() {
                        return Some(Event::Text(CowStr::from("&#8203;")));
                    }
                    let in_table = self
                        .stack
                        .iter()
                        .any(|data| matches!(&data.node, MarkdownNode::Container(Tag::Table(_))));
                    let mut encoded = encode_markdown_annotation(&text, at_line_start, in_table);
                    if encoded.ends_with('!') && next_is_link_like(self.tokens.peek()) {
                        encoded.pop();
                        encoded.push_str("&#33;");
                    }
                    return Some(Event::Text(CowStr::from(encoded)));
                }
                RenderedToken::Verbatim(text) => {
                    self.at_line_start = false;
                    return Some(Event::InlineHtml(CowStr::from(text)));
                }
                RenderedToken::Ruby { base, rt } => {
                    self.at_line_start = false;
                    // Ruby text is parsed as Markdown between the inline HTML
                    // tags, so it needs the annotation encoding rather than
                    // plain HTML escaping.
                    let in_table = self
                        .stack
                        .iter()
                        .any(|data| matches!(&data.node, MarkdownNode::Container(Tag::Table(_))));
                    let base = encode_markdown_annotation(&base, false, in_table);
                    let rt = encode_markdown_annotation(&rt, false, in_table);
                    let mut markup = String::with_capacity(base.len() + rt.len() + 45);
                    markup.push_str("<ruby>");
                    markup.push_str(&base);
                    markup.push_str("<rp>(</rp><rt>");
                    markup.push_str(&rt);
                    markup.push_str("</rt><rp>)</rp></ruby>");
                    return Some(Event::InlineHtml(CowStr::from(markup)));
                }
            }
        }
    }
}

/// Returns whether an opening scope places the next token at the start of an
/// output line.
///
/// Headings start a line because Hongdown rewrites level-1 and level-2
/// headings as setext headings, which move the heading text to column zero.
/// Table cells do not: their text follows the cell pipe.  Inline containers
/// and inline HTML never start a line.
fn opens_at_line_start(data: &MarkdownScopeData) -> bool {
    match &data.node {
        MarkdownNode::Container(tag) => container_starts_line(tag),
        MarkdownNode::Leaf(LeafNode::SoftBreak | LeafNode::HardBreak | LeafNode::Rule) => true,
        MarkdownNode::Leaf(_) | MarkdownNode::InlineHtmlElement { .. } => false,
    }
}

/// Returns whether closing `data` places the next token at the start of a line.
///
/// A leaf's close is synthetic (leaves are emitted as an open/close pair), so
/// it leaves the line-start state unchanged instead of undoing the state set
/// by a soft break, hard break, or rule.  Closing a table cell returns to the
/// same table row, not to a line start.
fn closes_at_line_start(data: &MarkdownScopeData, current: bool) -> bool {
    match &data.node {
        MarkdownNode::Leaf(_) => current,
        MarkdownNode::Container(Tag::TableCell) => false,
        MarkdownNode::Container(tag) => container_starts_line(tag),
        MarkdownNode::InlineHtmlElement { .. } => false,
    }
}

/// Returns whether `tag` is a block container whose content starts after the
/// serializer's block prefix (`# `, `> `, `* `, `| `, and so on) or at column
/// zero.
fn container_starts_line(tag: &Tag<'_>) -> bool {
    !matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
            | Tag::TableCell
    )
}

/// Returns whether the open scopes make the current text raw output.
///
/// Code blocks and HTML blocks are raw in CommonMark, and the serializer
/// writes an autolink or e-mail link as `<` + text + `>`, where escaping would
/// break the destination.
fn stack_is_raw(stack: &[MarkdownScopeData]) -> bool {
    stack.iter().any(|data| {
        matches!(
            &data.node,
            MarkdownNode::Container(Tag::CodeBlock(_) | Tag::HtmlBlock)
                | MarkdownNode::Container(Tag::Link {
                    link_type: LinkType::Autolink | LinkType::Email,
                    ..
                })
        )
    })
}

/// Returns whether `token` begins a link-like event, matching the serializer's
/// own `next_is_link_like` check.
fn next_is_link_like(token: Option<&RenderedToken<MarkdownScopeData>>) -> bool {
    let Some(RenderedToken::Open(scope)) = token else {
        return false;
    };
    matches!(
        &scope.data().node,
        MarkdownNode::Container(Tag::Link { .. } | Tag::Image { .. } | Tag::FootnoteDefinition(_))
            | MarkdownNode::Leaf(LeafNode::FootnoteReference(_))
    )
}

/// Encodes a text run so that re-parsing the serialized Markdown recovers the
/// same literal characters instead of forming markup.
///
/// `pulldown-cmark-to-cmark` treats `Event::Text` as already-parsed text and
/// escapes only the first character of a run.  Source text must therefore
/// carry its own escapes: `<` and `&` become character references, Markdown
/// punctuation is backslash-escaped, and characters that can start a block
/// construct at a line start become numeric character references.  Code
/// blocks, autolinks, and HTML blocks bypass this function entirely.
///
/// `at_line_start` is the line-start state tracked by [`RenderedEvents`];
/// `in_table` selects the table-pipe encoding, `at_heading_end` enables the
/// trailing-`#` and trailing-space rules at the end of a heading, and
/// `at_line_end` marks a run followed by a soft or hard break.
fn encode_markdown_text(
    text: &str,
    at_line_start: bool,
    in_table: bool,
    at_heading_end: bool,
    at_line_end: bool,
) -> String {
    let special = pulldown_cmark_to_cmark::Options::default().special_characters();
    // A heading's optional closing ATX sequence is a trailing run of `#`,
    // spaces, and tabs.  Find its start once instead of rescanning the suffix
    // for every `#`, which would be quadratic on hostile input.
    let heading_tail_start = if at_heading_end {
        text.char_indices()
            .rev()
            .find(|(_, character)| !matches!(character, '#' | ' ' | '\t'))
            .map_or(0, |(index, character)| index + character.len_utf8())
    } else {
        text.len()
    };
    let mut output = String::with_capacity(text.len());
    let mut line_start = at_line_start;
    let mut ordered_delimiter = None;
    for (index, ch) in text.char_indices() {
        if line_start {
            ordered_delimiter = ordered_list_delimiter(&text[index..]).map(|offset| index + offset);
        }
        let rest = &text[index + ch.len_utf8()..];
        let next = rest.chars().next();
        let mut handled = false;
        if ch == '&' {
            output.push_str("&amp;");
            handled = true;
        } else if ch == '<' {
            output.push_str("&lt;");
            handled = true;
        } else if ch == '\r' {
            // A literal carriage return is a line ending to a Markdown block
            // parser, so it must not reach the output as a raw character.
            output.push_str("&#13;");
            handled = true;
        } else if ch == '\n' {
            // Structural line breaks arrive as `SoftBreak`/`HardBreak`; a
            // newline inside a text run came from a character reference and
            // must stay a literal character rather than become a line ending.
            output.push_str("&#10;");
            handled = true;
        } else if at_heading_end && ch == '#' && index >= heading_tail_start {
            // A trailing `#` run is the optional closing ATX sequence.  A
            // numeric reference keeps it as text and avoids the serializer's
            // own trailing-`#` escape, which it would double.
            output.push_str("&#35;");
            handled = true;
        } else if line_start {
            match ch {
                ' ' => {
                    output.push_str("&#32;");
                    handled = true;
                }
                '\t' => {
                    output.push_str("&#9;");
                    handled = true;
                }
                '#' | '>' | '|' | '-' | '+' | '=' | ':' => {
                    write!(output, "&#{};", ch as u32).expect("writing to a String cannot fail");
                    handled = true;
                }
                _ => {}
            }
        }
        if !handled && Some(index) == ordered_delimiter {
            // Escape the delimiter rather than the digit: `\.` is never the
            // first byte of the run, so it cannot be doubled by the serializer.
            output.push('\\');
            output.push(ch);
            handled = true;
        }
        if !handled && in_table && ch == '|' {
            output.push_str("&#124;");
            handled = true;
        }
        if !handled && matches!(ch, '\\' | '`' | '*' | '_' | '~' | '[' | ']') {
            if ch == '~'
                || (in_table && ch == '\\')
                || (index == 0 && matches!(ch, '\\' | '[' | ']'))
            {
                // A numeric reference survives downstream formatters that
                // drop a leading backslash at the start of a text node.  A
                // backslash next to a table delimiter can also merge cells.
                write!(output, "&#{};", ch as u32).expect("writing to a String cannot fail");
            } else if index == 0 && special.contains(ch) {
                output.push(ch);
            } else {
                output.push('\\');
                output.push(ch);
            }
            handled = true;
        }
        if !handled && matches!(ch, ' ' | '\t') && next.is_none() {
            if at_heading_end {
                if ch == '\t' {
                    output.push_str("&#9;");
                } else {
                    output.push_str("&#32;");
                }
                handled = true;
            } else if at_line_end {
                // A trailing space or tab before a soft break is stripped
                // when the output is parsed again.  Encode it so the literal
                // character survives without changing the break's structure.
                if ch == '\t' {
                    output.push_str("&#9;");
                } else {
                    output.push_str("&#32;");
                }
                handled = true;
            }
        }
        if !handled {
            output.push(ch);
        }
        line_start = ch == '\n';
    }
    output
}

/// Encodes annotation-derived text for Markdown output.
///
/// Annotation text is generated data, so it needs the same literal encoding as
/// source text plus two guards that source text does not need:
///
/// 1.  GFM extended autolinks are recognised on the decoded text, so a reading
///     that contains a URL, a `www.` host, or an e-mail address gets a U+200B
///     separator before every character that could form the trigger.
/// 2.  A reading boundary made of trigger characters is isolated the same way,
///     because adjacent source text can complete a trigger that starts or ends
///     inside the reading.
///
/// An empty reading becomes U+200B so it cannot delete the boundary before a
/// tag.  Ordinary readings such as `한자` or `한자(漢字)` take none of these
/// paths and keep their previous bytes.
fn encode_markdown_annotation(text: &str, at_line_start: bool, in_table: bool) -> String {
    if text.is_empty() {
        return String::from("&#8203;");
    }
    let guarded = insert_autolink_guards(text);
    encode_markdown_text(&guarded, at_line_start, in_table, false, false)
        .replace('\u{200b}', "&#8203;")
}

/// Inserts U+200B at the positions where GFM could otherwise form an
/// autolink.
fn insert_autolink_guards(text: &str) -> String {
    let lowercase = text.to_ascii_lowercase();
    let autolink_prone = text.contains("://") || lowercase.contains("www.") || text.contains('@');
    let mut output = String::with_capacity(text.len() + 8);
    if text.starts_with(is_autolink_boundary) {
        output.push('\u{200b}');
    }
    for ch in text.chars() {
        if autolink_prone && matches!(ch, '.' | ':' | '/' | '@') {
            output.push('\u{200b}');
        }
        output.push(ch);
    }
    if text.ends_with(is_autolink_boundary) {
        output.push('\u{200b}');
    }
    output
}

/// Characters that can appear at the edge of a GFM autolink trigger, so an
/// adjacent reading boundary can continue or complete it.
fn is_autolink_boundary(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | ':' | '/' | '@' | '-' | '_' | '+')
}

/// Returns the byte index of the delimiter of an ordered-list marker at the
/// start of `text`, if any.
///
/// CommonMark accepts one to nine ASCII digits followed by `.` or `)`, and
/// then a space, a tab, a line break, or the end of the input.
fn ordered_list_delimiter(text: &str) -> Option<usize> {
    let mut digits = 0;
    for (index, ch) in text.char_indices() {
        if ch.is_ascii_digit() {
            digits += 1;
            if digits > 9 {
                return None;
            }
            continue;
        }
        if digits == 0 || !matches!(ch, '.' | ')') {
            return None;
        }
        let rest = &text[index + ch.len_utf8()..];
        return match rest.chars().next() {
            None | Some(' ' | '\t' | '\n' | '\r') => Some(index),
            Some(_) => None,
        };
    }
    None
}

fn open_event(data: &MarkdownScopeData) -> Event<'static> {
    match &data.node {
        MarkdownNode::Container(tag) => Event::Start(container_start_event_tag(tag)),
        MarkdownNode::Leaf(node) => leaf_to_event(node),
        MarkdownNode::InlineHtmlElement { raw_start, .. } => {
            Event::InlineHtml(CowStr::from(raw_start.clone()))
        }
    }
}

fn container_start_event_tag(tag: &Tag<'static>) -> Tag<'static> {
    match tag {
        // `pulldown-cmark-to-cmark` rebuilds shortcut/collapsed reference
        // definitions from text-like child events. Ruby renders as inline HTML,
        // so use full references and keep the parser-provided label in `id`.
        Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        } if matches!(link_type, LinkType::Shortcut | LinkType::Collapsed) && !id.is_empty() => {
            Tag::Link {
                link_type: LinkType::Reference,
                dest_url: dest_url.clone(),
                title: title.clone(),
                id: id.clone(),
            }
        }
        Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        } if matches!(link_type, LinkType::Shortcut | LinkType::Collapsed) && !id.is_empty() => {
            Tag::Image {
                link_type: LinkType::Reference,
                dest_url: dest_url.clone(),
                title: title.clone(),
                id: id.clone(),
            }
        }
        _ => tag.clone(),
    }
}

fn close_event(data: &MarkdownScopeData) -> Option<Event<'static>> {
    match &data.node {
        MarkdownNode::Container(tag) => Some(Event::End(tag.to_end())),
        MarkdownNode::Leaf(_) => None,
        MarkdownNode::InlineHtmlElement {
            end_tag_name,
            omit_end_tag,
            ..
        } => {
            if !omit_end_tag {
                Some(Event::InlineHtml(CowStr::from(format!(
                    "</{end_tag_name}>"
                ))))
            } else {
                None
            }
        }
    }
}

fn leaf_to_event(node: &LeafNode) -> Event<'static> {
    match node {
        LeafNode::Code(text) => Event::Code(CowStr::from(text.clone())),
        LeafNode::Html(text) => Event::Html(CowStr::from(text.clone())),
        LeafNode::InlineHtml(text) => Event::InlineHtml(CowStr::from(text.clone())),
        LeafNode::InlineMath(text) => Event::InlineMath(CowStr::from(text.clone())),
        LeafNode::DisplayMath(text) => Event::DisplayMath(CowStr::from(text.clone())),
        LeafNode::FootnoteReference(text) => Event::FootnoteReference(CowStr::from(text.clone())),
        LeafNode::SoftBreak => Event::SoftBreak,
        LeafNode::HardBreak => Event::HardBreak,
        LeafNode::Rule => Event::Rule,
        LeafNode::TaskListMarker(checked) => Event::TaskListMarker(*checked),
    }
}

fn markdown_options(variant: MarkdownVariant) -> Options {
    match variant {
        MarkdownVariant::CommonMark => Options::empty(),
        // In pulldown-cmark 0.13.x, ENABLE_GFM is a single flag (alerts/callouts)
        // rather than the full combination.  Each GFM extension must be listed
        // individually.
        MarkdownVariant::Gfm => {
            Options::ENABLE_TABLES
                | Options::ENABLE_FOOTNOTES
                | Options::ENABLE_STRIKETHROUGH
                | Options::ENABLE_TASKLISTS
                | Options::ENABLE_GFM
        }
    }
}

fn is_markdown_block_boundary(tag: &Tag<'_>) -> bool {
    matches!(
        tag,
        Tag::Paragraph
            | Tag::Heading { .. }
            | Tag::Item
            | Tag::CodeBlock(_)
            | Tag::HtmlBlock
            | Tag::Table(_)
            | Tag::TableCell
            | Tag::FootnoteDefinition(_)
    )
}

fn is_markdown_block_end(tag: TagEnd) -> bool {
    !matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link
            | TagEnd::Image
    )
}
