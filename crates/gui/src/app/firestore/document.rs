//! The tab of a document (FS-027 to FS-029): its fields, its JSON and what is known of it, and
//! the collections below it, which are listed when the user asks.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::document::{Document, Found, Section, Size};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::rows::DataRow;
use firecraft_ui_core::dates::{number, size as in_units};
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::parts::{banner, caption, empty, facts, id_of, say};
use super::panes::{Surface, Way};
use super::show::{Showing, times_of};
use super::tab::{foot_strip, middle, read};
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

pub(super) const fn section_id(section: Section) -> &'static str {
    match section {
        Section::Fields => "fields",
        Section::Json => "json",
        Section::Metadata => "metadata",
    }
}

pub(super) const fn section_icon(section: Section) -> Icon {
    match section {
        Section::Fields => Icon::ListTree,
        Section::Json => Icon::Braces,
        Section::Metadata => Icon::Info,
    }
}

/// What is said of a document close to the size its edition allows or above it (FS-029).
pub(super) fn near_said(size: &Size) -> Option<String> {
    size.is_near().then(|| near_words(size.bytes, size.limit))
}

/// The same of a size of `bytes`, which is close to `limit` or above it.
pub(super) fn near_words(bytes: u64, limit: u64) -> String {
    let (size, most) = (number(bytes), number(limit));
    if bytes > limit {
        tr!(
            "The document has about {bytes} bytes, more than the {limit} that a document of this \
             database may have.",
            bytes = size,
            limit = most
        )
    } else {
        tr!(
            "The document has about {bytes} bytes, close to the {limit} that a document of this \
             database may have.",
            bytes = size,
            limit = most
        )
    }
}

/// What is known of the document of `row` at `spot` besides its fields (FS-028). Of one that was
/// read in `part`, neither the number of its fields nor its size is known.
pub(super) fn facts_of(
    spot: &Spot,
    row: &DataRow,
    size: Option<&Size>,
    part: bool,
    show: &Showing,
) -> Vec<(String, String, Type)> {
    let mut rows = vec![
        (tr!("Path"), spot.path().unwrap_or_default().to_owned()),
        (tr!("ID"), spot.id().to_owned()),
    ];
    rows.extend(times_of(row, show));
    let fields = number(row.fields.len());
    rows.push(if part {
        (tr!("Fields that were read"), fields)
    } else {
        (tr!("Fields"), fields)
    });
    if let Some(size) = size {
        rows.push((
            tr!("Size, estimated"),
            tr!(
                "{size} of {limit}",
                size = in_units(size.bytes),
                limit = in_units(size.limit)
            ),
        ));
    }
    let mono = |(name, value)| (name, value, Type::MonoSmall);
    rows.into_iter().map(mono).collect()
}

impl AppView {
    pub(super) fn document_body(
        &self,
        tab: TabId,
        spot: &Spot,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(document) = self.front.firestore.document(tab) else {
            return Vec::new();
        };
        let edit = self.edit_in(tab);
        let controls = if document.row().is_none() || edit.is_some() {
            Vec::new()
        } else if self.is_tight(tab) {
            // What it shows is chosen in the menu.
            let edit = self.edit_button(tab, spot, cx).without_words();
            vec![edit.into_any_element()]
        } else {
            vec![
                Self::sections(tab, document, cx),
                self.edit_button(tab, spot, cx).into_any_element(),
            ]
        };
        let mut parts = vec![self.tab_bar(tab, spot, controls, theme, cx)];
        if let Some(halted) = document.halted() {
            let refused = self.halted(halted, spot, Reading::Again(tab), theme, cx);
            if document.found().is_none()
                && let Some(edit) = edit
            {
                parts.extend(self.left_behind(Some(refused), edit, false, theme, cx));
                return parts;
            }
            if document.found().is_none() {
                parts.push(middle("refused", refused, theme));
                return parts;
            }
            parts.push(
                div()
                    .flex_none()
                    .p(theme.space.s)
                    .child(refused)
                    .into_any_element(),
            );
        }
        // What is typed stays in view whatever became of the document.
        if let Some(edit) = edit {
            parts.push(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.edit_panel(edit, false, theme, cx))
                    .into_any_element(),
            );
            return parts;
        }
        match document.found() {
            None => parts.push(self.reading(tab, &tr!("Reading the document"), theme, cx)),
            Some(Found::Missing { gone, .. }) => {
                parts.push(self.missing(tab, spot, *gone, theme, cx));
                parts.push(self.below(tab, spot, theme, cx));
            }
            Some(Found::Document(_)) => {
                parts.extend(self.edited_elsewhere(tab, theme, cx));
                parts.extend(self.near_limit(spot, document, theme));
                parts.extend(self.find_bar(tab, theme, cx));
                parts.push(match document.section {
                    Section::Metadata => self.document_facts(spot, document, theme),
                    Section::Fields | Section::Json => self.document_data(tab, document, theme, cx),
                });
                parts.extend(self.cell_line(tab, theme, cx));
                parts.push(self.below(tab, spot, theme, cx));
            }
        }
        parts
    }

    fn sections(tab: TabId, document: &Document, cx: &mut Context<Self>) -> AnyElement {
        let items = Section::ALL
            .iter()
            .map(|section| {
                Item::new(section_id(*section), section.name()).icon(section_icon(*section))
            })
            .collect();
        let chosen = Section::ALL
            .iter()
            .position(|section| *section == document.section)
            .unwrap_or(0);
        Choice::segments("section", tr!("Show"), items, chosen)
            .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(section) = Section::ALL.get(at) {
                    this.show_document_as(tab, *section, window, cx);
                }
            }))
            .into_any_element()
    }

    fn show_document_as(
        &mut self,
        tab: TabId,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(document) = self.front.firestore.document_mut(tab) {
            document.section = section;
        }
        self.settle(window, cx);
    }

    /// The same in the menu of the tab, where the bar leaves its room to the document.
    pub(super) fn section_offer(&self, tab: TabId) -> Option<Offer> {
        let document = self.front.firestore.document(tab)?;
        if !self.is_tight(tab) || document.row().is_none() || self.edit_in(tab).is_some() {
            return None;
        }
        let sections = Section::ALL.iter().map(|section| {
            let section = *section;
            let icon = Some(section_icon(section));
            let deed = Deed::does(section.name(), icon, move |this, window, cx| {
                this.show_document_as(tab, section, window, cx);
            });
            deed.one_of(section == document.section).into()
        });
        let icon = Some(section_icon(document.section));
        let deed = Deed::new(tr!("Show"), icon, Vec::new());
        Some(deed.inner(sections.collect()).into())
    }

    fn missing(
        &self,
        tab: TabId,
        spot: &Spot,
        gone: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let create = self
            .create_button(tab, spot, tr!("Create a document"), cx)
            .into_any_element();
        let (title, text) = if gone {
            (
                tr!("The document is gone"),
                tr!("It was here when the tab read it before, and has been deleted since."),
            )
        } else {
            (
                tr!("No document at this path"),
                tr!("Nothing is stored here. What lies below it is listed under Subcollections."),
            )
        };
        middle(
            "missing",
            empty(Icon::File, &title, &text, Some(create), theme),
            theme,
        )
    }

    /// The warning of a document close to the size its edition allows (FS-029).
    fn near_limit(&self, spot: &Spot, document: &Document, theme: &Theme) -> Option<AnyElement> {
        let size = document.size(self.front.firestore.edition(spot))?;
        near_said(&size).map(|said| {
            div()
                .flex_none()
                .p(theme.space.s)
                .child(banner(
                    "near-limit",
                    Status::Warning,
                    &said,
                    Vec::new(),
                    theme,
                ))
                .into_any_element()
        })
    }

    fn document_data(
        &self,
        tab: TabId,
        document: &Document,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let json = document.section == Section::Json;
        if !json && document.row().is_some_and(|row| row.fields.is_empty()) {
            return middle(
                "no-fields",
                empty(
                    Icon::FileText,
                    &tr!("No fields"),
                    &tr!("The document exists and holds no field."),
                    None,
                    theme,
                ),
                theme,
            );
        }
        let way = if json { Way::Json } else { Way::Tree };
        let surface =
            self.pane(tab)
                .and_then(|pane| pane.surface(way))
                .map(|surface| match surface {
                    Surface::Grid(table) => table.clone().into_any_element(),
                    Surface::Cards(cards) => cards.clone().into_any_element(),
                });
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .children(json.then(|| self.json_strip(tab, &document.json, None, theme, cx)))
            .children(self.cell_layer(tab, cx).filter(|_| !json))
            .child(div().flex_1().min_h_0().w_full().children(surface))
            .into_any_element()
    }

    /// What is known of the document besides its fields (FS-028).
    fn document_facts(&self, spot: &Spot, document: &Document, theme: &Theme) -> AnyElement {
        let Some(row) = document.row() else {
            return div().into_any_element();
        };
        let show = self.showing(document.this());
        let size = document.size(self.front.firestore.edition(spot));
        let rows = facts_of(spot, row, size.as_ref(), false, &show);
        let stacked = self.drawn_class() == LayoutClass::Compact;
        middle(
            "document-facts",
            div()
                .w_full()
                .max_w(gpui::px(theme.widths.list))
                .child(facts(&rows, stacked, theme)),
            theme,
        )
    }

    /// The collections below a document, read when the user asks (FS-028), or with a path that has
    /// no document (FS-007).
    fn below(&self, tab: TabId, spot: &Spot, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = theme.colors;
        let listed = self.front.firestore.listed(spot);
        let line = foot_strip("subcollections", theme)
            .min_h(theme.control)
            .child(caption(&tr!("Subcollections"), theme));
        let Some(listed) = listed else {
            return line
                .child(
                    Button::new("list-below", tr!("List subcollections"))
                        .height(Height::Compact)
                        .on_click(self.on(read(Reading::List(spot.clone(), Some(tab))), cx)),
                )
                .into_any_element();
        };
        let held_up = listed.halted().or(listed.not_refreshed()).is_some();
        let quiet = |text: &str| say(text, Type::Caption, c.text_secondary, theme);
        let entries: Vec<_> = listed
            .entries()
            .iter()
            .map(|entry| {
                let button = Button::new(
                    id_of("below", entry.spot.id()),
                    tr!("Collection {id}", id = entry.spot.id()),
                )
                .shown(entry.spot.id().to_owned())
                .icon(Icon::Folder)
                .height(Height::Compact)
                .fits()
                .on_click(self.opens(&entry.spot, cx));
                self.with_menu(button, &entry.spot, cx)
            })
            .collect();
        line.children(entries)
            .when(listed.is_loading(), |el| {
                el.child(quiet(&tr!("Listing"))).child(
                    Button::new("stop-below", tr!("Stop"))
                        .stops()
                        .kind(Kind::Quiet)
                        .height(Height::Compact)
                        .on_click(self.on(read(Reading::StopListing(spot.clone())), cx)),
                )
            })
            .children(
                [listed.not_refreshed(), listed.halted()]
                    .into_iter()
                    .flatten()
                    .map(|halted| &halted.report)
                    .map(|report| quiet(&format!("{} {}", report.message, report.next_step))),
            )
            .when(
                listed.is_read() && listed.entries().is_empty() && !listed.is_loading(),
                |el| el.child(quiet(&tr!("None"))),
            )
            .when(listed.offers_more() && !listed.is_loading(), |el| {
                el.child(
                    Button::new("more-below", tr!("Load more"))
                        .kind(Kind::Quiet)
                        .height(Height::Compact)
                        .on_click(self.on(read(Reading::More(spot.clone(), Some(tab))), cx)),
                )
            })
            .when(held_up, |el| {
                let again = if listed.halted().is_some() {
                    Reading::ListAgain(spot.clone(), Some(tab))
                } else {
                    Reading::List(spot.clone(), Some(tab))
                };
                el.child(
                    Button::new("again-below", tr!("Try again"))
                        .icon(Icon::RefreshCw)
                        .height(Height::Compact)
                        .on_click(self.on(read(again), cx)),
                )
            })
            .when(!listed.is_loading() && !held_up, |el| {
                el.child(
                    Button::icon_only(
                        "list-below-again",
                        Icon::RefreshCw,
                        tr!("List the subcollections again"),
                    )
                    .kind(Kind::Quiet)
                    .height(Height::Compact)
                    .on_click(self.on(read(Reading::List(spot.clone(), Some(tab))), cx)),
                )
            })
            .into_any_element()
    }
}
