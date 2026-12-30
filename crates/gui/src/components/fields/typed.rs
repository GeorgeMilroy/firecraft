//! What helps with the fields while they are typed as Typed JSON (UX-216, FS-220): writing the
//! text again with its indents, wrapping long lines, putting in a value of any marker, opening a
//! web address, and what timestamps and references say behind their lines. Nothing here sends
//! anything.

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_ui_core::data_views::json::{Markers, Outline, format_text, placed_hints, string_at};
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::data_views::value::{ShowContext, is_long_link, link, long_link_words};
use firecraft_ui_core::dates::{SystemTime, size};
use gpui::prelude::*;
use gpui::{Context, Entity, Role, SharedString, Subscription, Window, div, px};

use super::{Event, FieldsEditor};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::field::{LONGEST_ROW, TextField};
use crate::components::select::{Choice, Chosen, Select};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert};
use crate::theme::Theme;

/// The longest line in which a web address is looked for at the caret.
const LONGEST_LINK: usize = 16_384;

/// How values are shown behind the lines.
#[derive(Clone)]
pub struct Showing {
    pub settings: DisplaySettings,
    pub system: Rc<SystemTime>,
}

/// See the module documentation.
pub(super) struct Tools {
    wrap: bool,
    markers: Markers,
    snippets: Entity<Select>,
    /// The web address that the caret is in, or why there is none to open.
    link: Result<String, String>,
    /// What the value at the caret says.
    hint: Option<SharedString>,
    /// Whether any value said something when they were looked at last.
    hinted: bool,
    /// Whether it can be opened from where the editor is.
    pub links: bool,
    show: Option<Showing>,
    _events: [Subscription; 2],
}

fn no_address() -> String {
    tr!("Put the caret in a text that is a web address.")
}

/// The web address of the string in the line that `at` is in.
///
/// # Errors
///
/// Why there is none that can be opened, in words.
fn address(text: &str, at: usize) -> Result<String, String> {
    let before = text.get(..at).unwrap_or_default();
    let start = before.rfind('\n').map_or(0, |at| at.saturating_add(1));
    let line = text.get(start..).unwrap_or_default().split('\n').next();
    let line = line.unwrap_or_default();
    if line.len() > LONGEST_LINK {
        return Err(tr!(
            "This line is too long to look for a web address in it."
        ));
    }
    let string = string_at(line, &Outline::of(line, false), at.saturating_sub(start));
    let string = string.ok_or_else(no_address)?;
    if is_long_link(&string) {
        return Err(long_link_words());
    }
    link(&string).map(str::to_owned).ok_or_else(no_address)
}

impl Tools {
    pub fn new(
        this: &DatabaseName,
        json: &Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<FieldsEditor>,
    ) -> Self {
        let markers = Markers::new(this);
        let choices = markers.snippets().iter();
        let choices = choices
            .map(|snippet| Choice::new(snippet.marker.clone()).detail(snippet.text.clone()))
            .collect();
        let snippets = cx.new(|cx| {
            Select::new(tr!("Insert a typed value"), choices, None, cx)
                .label_hidden()
                .compact()
                .placeholder(tr!("Insert…"))
        });
        let chosen = cx.subscribe_in(&snippets, window, |this, _, chosen: &Chosen, window, cx| {
            this.put_snippet(chosen.0, window, cx)
        });
        // The caret moves without a change of the text.
        let moved = cx.observe(json, |this, json, cx| {
            let (link, hint) = {
                let json = json.read(cx);
                (address(json.value(), json.caret()), json.hint_here())
            };
            if this.tools.link != link || this.tools.hint != hint {
                this.tools.link = link;
                this.tools.hint = hint;
                cx.notify();
            }
        });
        Self {
            wrap: false,
            markers,
            snippets,
            link: Err(no_address()),
            hint: None,
            hinted: false,
            links: true,
            show: None,
            _events: [chosen, moved],
        }
    }
}

impl FieldsEditor {
    /// The editor in a dialog, which a question about a web address would close.
    #[must_use]
    pub fn without_links(mut self) -> Self {
        self.tools.links = false;
        self
    }

    /// Shows what values say as `show` has it.
    pub(super) fn show_as(&mut self, show: &Showing, cx: &mut Context<Self>) {
        let now = self.tools.show.as_ref().map(|now| &now.settings);
        if now != Some(&show.settings) {
            self.tools.show = Some(show.clone());
            self.renew_hints(cx);
        }
    }

    /// Writes again what stands behind the lines.
    pub(super) fn renew_hints(&mut self, cx: &mut Context<Self>) {
        let Some(show) = &self.tools.show else {
            return;
        };
        let drafts = self.drafts.borrow();
        let show = ShowContext {
            settings: &show.settings,
            this: drafts.this(),
            system: Some(&show.system),
        };
        let markers = &self.tools.markers;
        let hinted = self.json.update(cx, |json, cx| {
            let text = json.value();
            let hints = placed_hints(text, &Outline::of(text, false), markers, &show);
            json.set_hints(hints, cx);
            json.has_hints()
        });
        drop(drafts);
        self.tools.hinted = hinted;
    }

    fn put_snippet(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.tools.snippets.update(cx, |snippets, cx| {
            // The same one can be put in again.
            snippets.choose_none(cx);
        });
        let Some(snippet) = self.tools.markers.snippets().get(at) else {
            return;
        };
        self.json
            .update(cx, |json, cx| json.put(&snippet.text, window, cx));
        self.begin(window, cx);
    }

    fn format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = format_text(self.json.read(cx).value());
        self.json.update(cx, |json, cx| match written {
            Ok(text) => json.put_whole(&text, window, cx),
            // What is wrong is said at the text already: the caret goes there.
            Err(problem) => {
                if let Some(at) = problem.at {
                    json.go_to(at.offset, window, cx);
                }
            }
        });
        self.begin(window, cx);
    }

    /// The bar over the text.
    pub(super) fn draw_tools(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let usable = self.closed.clone().map_or(Use::Ready, Use::Disabled);
        self.tools.snippets.update(cx, |snippets, cx| {
            snippets.set_usable(usable.clone(), window, cx);
        });
        let quiet = |id: &'static str, label: String| {
            Button::new(id, label)
                .kind(Look::Quiet)
                .height(Height::Compact)
        };
        let format = quiet("format-json", tr!("Format"))
            .usable(usable)
            .on_click(cx.listener(|this, _, window, cx| this.format(window, cx)));
        let must_wrap = self.json.read(cx).must_wrap();
        let wrap = quiet("wrap-json", tr!("Wrap lines"))
            .pressed(self.tools.wrap || must_wrap)
            .on_click(cx.listener(|this, _, _, cx| {
                this.tools.wrap = !this.tools.wrap;
                let wrap = this.tools.wrap;
                this.json.update(cx, |json, cx| json.set_wrap(wrap, cx));
                cx.notify();
            }));
        let wrap = if must_wrap {
            wrap.disabled(tr!(
                "A line of this text is longer than {limit}, and so long lines always go on in \
                 the next row.",
                limit = size(LONGEST_ROW as u64)
            ))
        } else {
            wrap
        };
        let open = quiet("open-json-link", tr!("Open link…")).icon(Icon::ExternalLink);
        let open = match self.tools.link.clone() {
            Ok(link) => open
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::OpenLink(link.clone())))),
            Err(why) => open.disabled(why),
        };
        div()
            .id("json-tools")
            .semantics(Role::Toolbar, tr!("Typed JSON"), States::default())
            .flex_none()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.xs)
            // In line with the text below.
            .px(theme.space.s)
            .py(theme.space.xs)
            .child(format)
            .child(wrap)
            .child(
                div()
                    .min_w_0()
                    .w(px(theme.widths.query.operator))
                    .child(self.tools.snippets.clone()),
            )
            .children(self.tools.links.then_some(open))
            .children(self.hint_line(theme))
    }

    /// What is said of the value at the caret, which is out of sight behind a long line (FS-220):
    /// one line, whatever it says. Its place is kept while there is nothing to say.
    fn hint_line(&self, theme: &Theme) -> Option<impl IntoElement + use<>> {
        self.tools.hinted.then(|| {
            let hint = self.tools.hint.clone().unwrap_or_default();
            let text = div()
                .id("hint-here")
                .when(!hint.is_empty(), |el| {
                    let name = tr!("In the line of the caret: {hint}", hint = hint.as_ref());
                    el.semantics(Role::Label, name, States::default())
                })
                .min_w_0()
                .truncate()
                .child(inert(&hint));
            div()
                .flex_1()
                .min_w(px(theme.widths.query.path[0]))
                .h(theme.control_compact)
                .flex()
                .items_center()
                .typeset(Type::Caption, theme)
                .text_color(theme.colors.text_secondary)
                .child(text)
        })
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{address, long_link_words};

    #[test]
    fn the_address_around_the_caret_is_found_in_its_own_line_alone() {
        covers!(UI: "UX-216");
        let text = "{\n  \"a\": \"https://example.com/a\",\n  \"b\": \"javascript:x\"\n}";
        let at = |part: &str| text.find(part).expect("it is there");
        let found = address(text, at("example.com"));
        assert_eq!(found.as_deref(), Ok("https://example.com/a"));
        assert!(address(text, at("a\": \"h")).is_err());
        assert!(address(text, at("javascript")).is_err());
        assert!(address(text, text.len()).is_err());
        // One that nobody reads to its end is not opened, and that is what is said.
        let longer = long_link_words();
        for (length, why) in [(5_000, longer.as_str()), (20_000, "line is too long")] {
            let text = format!("\"https://example.com/{}\"", "a".repeat(length));
            assert!(address(&text, 5).is_err_and(|said| said.contains(why)));
        }
    }
}
