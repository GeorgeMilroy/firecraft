//! What a closed document of a tree shows on its line (UX-209, UX-210), and the dialog that
//! chooses it: for a collection path, or in Settings for every one that has no choice of its own.

use std::rc::Rc;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::document_size;
use firecraft_model::firestore::{DocumentPath, FieldPath, Timestamp, Value};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{Collection, DataView};
use firecraft_ui_core::app::front::firestore::columns::Arrange;
use firecraft_ui_core::app::front::firestore::rows::path_of;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::previews::{
    PreviewMode, PreviewRecord, Previewing, RecordPreview, SystemField,
};
use firecraft_ui_core::data_views::rows::{DataRow, MetaValue};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, FocusHandle, Subscription, Window, div};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::super::parts::say;
use super::columns::Sheet;
use super::panes::Way;
use super::show::Showing;
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::field::{self, Breaks, TextField};
use crate::components::popup::Opener;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// Where the documents of a tree are from, as a template may write it (FS-203).
#[derive(Clone, Default)]
pub(super) struct Origin {
    /// The path of the collection; none where the IDs are paths already.
    collection: Option<String>,
    /// When all of them were read; none where it is not known of each.
    read: Option<Timestamp>,
}

impl Origin {
    pub(super) fn of(collection: &Collection) -> Self {
        let path = collection.spot().path().filter(|_| !collection.is_group());
        // Of documents that were read at two times it is not kept which is of which.
        let read = match collection.read_times() {
            Some((at, None)) => Timestamp::parse_rfc3339(at).ok(),
            _ => None,
        };
        Self {
            collection: path.map(str::to_owned),
            read,
        }
    }

    /// The same of the documents at `place`, a collection of `collection` or a document of it.
    pub(super) fn of_place(collection: &Collection, place: &Spot) -> Self {
        let own = Self::of(collection);
        if place == collection.spot() {
            return own;
        }
        // When what is below the documents was read is not kept.
        Self {
            collection: place.path().map(str::to_owned),
            read: None,
        }
    }

    fn path(&self, row: &DataRow) -> String {
        if let Some(path) = path_of(row) {
            return path.to_owned();
        }
        match &self.collection {
            Some(collection) => format!("{collection}/{}", row.id),
            None => row.id.clone(),
        }
    }

    /// Whether `row` is of a collection below a document of these, which was read by itself.
    fn is_below(&self, row: &DataRow) -> bool {
        let above = path_of(row).and_then(|path| path.rsplit_once('/'));
        match (&self.collection, above) {
            (Some(collection), Some((above, _))) => above != collection,
            // The IDs of a group are paths, and those below its documents are not.
            (None, Some(_)) => !row.id.contains('/'),
            (_, None) => false,
        }
    }

    /// The system fields of `row` that `writes` writes.
    fn system(&self, row: &DataRow, writes: &Previewing) -> Vec<(SystemField, MetaValue)> {
        let time = |at: usize| row.metadata.get(at).cloned().flatten();
        let text = |text: String| MetaValue::Value(Value::String(text));
        let value = |field: SystemField| match field {
            SystemField::Id => {
                let id = row.id.rsplit('/').next().unwrap_or(&row.id);
                Some(text(id.to_owned()))
            }
            SystemField::Path => Some(text(self.path(row))),
            // As the rows have them.
            SystemField::CreateTime => time(0),
            SystemField::UpdateTime => time(1),
            SystemField::ReadTime => Some(
                self.read
                    .filter(|_| !self.is_below(row))
                    .map_or(MetaValue::NotKnown, |at| {
                        MetaValue::Value(Value::Timestamp(at))
                    }),
            ),
            SystemField::Size => {
                let path = DocumentPath::from_text(&self.path(row))?;
                let size = i64::try_from(document_size(&path, &row.fields)).ok()?;
                Some(MetaValue::Value(Value::Integer(size)))
            }
        };
        let used = SystemField::ALL.into_iter();
        let used = used.filter(|field| writes.uses(*field));
        used.filter_map(|field| Some((field, value(field)?)))
            .collect()
    }

    /// The line that `writes` writes of `row`.
    pub(super) fn line(
        &self,
        row: &DataRow,
        writes: &Previewing,
        show: &Showing,
    ) -> Option<String> {
        let system = self.system(row, writes);
        let record = PreviewRecord {
            fields: &row.fields,
            system: &system,
        };
        writes.line(&record, &show.context())
    }
}

/// Which documents the choice is for.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::app) enum Of {
    /// Every one without a choice of its own.
    App,
    /// Those of the collection path that the tab shows, or the panel of it that is of this
    /// collection.
    Tab(TabId, Option<Spot>),
}

/// The choice while it is open.
pub(in crate::app) struct Open {
    of: Of,
    place: FocusHandle,
    opener: Opener,
    mode: PreviewMode,
    fields: Entity<TextField>,
    template: Entity<TextField>,
    _events: [Subscription; 2],
}

impl Open {
    const fn field(&self) -> Option<&Entity<TextField>> {
        match self.mode {
            PreviewMode::Fields => Some(&self.fields),
            PreviewMode::Template => Some(&self.template),
            PreviewMode::None | PreviewMode::Whole => None,
        }
    }

    /// The preview as it is written now, or why it is none.
    fn written(&self, cx: &gpui::App) -> Result<RecordPreview, String> {
        let field = self.field().map(|field| field.read(cx).value());
        self.mode.written(field.unwrap_or_default())
    }
}

impl AppView {
    /// What a closed document in the tree of `tab`, or in that of its panel of the collection
    /// `place`, shows: as chosen for its collection path, or as the settings say.
    pub(super) fn preview_in(&self, tab: TabId, place: Option<&Spot>) -> Arc<RecordPreview> {
        let laid = self.front.firestore.laid_at(tab, place);
        let own = laid.and_then(|laid| laid.preview());
        own.unwrap_or(&self.front.preferences().record_preview)
            .clone()
    }

    /// Whose documents `tab` shows as a tree, in the panel in use where it shows panels.
    fn of_tree(&self, tab: TabId) -> Option<Of> {
        let place = match self.front.firestore.collection(tab)?.looks.view {
            DataView::Tree => None,
            DataView::Panels => {
                let way = self.current_way(tab)?;
                self.nodes_in(tab, way)?;
                match way {
                    Way::Panel(level) => Some(self.listed_in(tab, level)?),
                    _ => return None,
                }
            }
            DataView::Table | DataView::Json => return None,
        };
        Some(Of::Tab(tab, place))
    }

    pub(in crate::app) fn preview_offer(&self, tab: TabId) -> Option<Offer> {
        let of = self.of_tree(tab)?;
        let deed = Deed::does(
            tr!("Preview of the documents…"),
            Some(Icon::Eye),
            move |this, window, cx| this.open_preview(of.clone(), window, cx),
        );
        Some(deed.into())
    }

    pub(in crate::app) fn open_preview(
        &mut self,
        of: Of,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_covered() {
            return;
        }
        let current = match &of {
            Of::App => self.front.preferences().record_preview.clone(),
            Of::Tab(tab, place) => self.preview_in(*tab, place.as_ref()),
        };
        let fields = match &*current {
            RecordPreview::Fields(paths) => {
                let paths: Vec<String> = paths.iter().map(FieldPath::format).collect();
                paths.join(", ")
            }
            _ => String::new(),
        };
        let template = match &*current {
            RecordPreview::Template(text) => text.clone(),
            _ => String::new(),
        };
        let opener = Opener::remember(window, cx);
        let place = cx.focus_handle();
        let fields = cx.new(|cx| {
            TextField::new(tr!("Fields"), Breaks::of_path(), window, cx)
                .placeholder(tr!("Such as name, address.city"))
                .hint(tr!("The paths of the fields, with commas between them."))
                .text(fields)
                .mono()
                .compact()
        });
        let template = cx.new(|cx| {
            TextField::new(tr!("Template"), Breaks::of_path(), window, cx)
                .placeholder(tr!("Such as {{name}} ({{$id}})"))
                .hint(tr!(
                    "A field path in braces writes its value, {{total|.2}} with two decimals and \
                     {{at|yyyy-MM-dd}} as a date. {{$id}}, {{$path}}, {{$createTime}}, \
                     {{$updateTime}}, {{$readTime}} and {{$size}} are of the document itself. \
                     Write two braces for one."
                ))
                .text(template)
                .mono()
                .compact()
        });
        let mut events = |field: &Entity<TextField>| {
            cx.subscribe_in(
                field,
                window,
                |this, field, event, window, cx| match event {
                    field::Event::Changed => {
                        let open = this.previewing.as_ref();
                        // What was not begun is not wrong yet.
                        let begun = !field.read(cx).value().is_empty();
                        let written = open.filter(|_| begun).map(|open| open.written(cx));
                        let error = written.and_then(Result::err);
                        field.update(cx, |field, cx| field.set_error(error.map(Into::into), cx));
                        cx.notify();
                    }
                    field::Event::Submitted => this.apply_preview(window, cx),
                    _ => {}
                },
            )
        };
        let events = [events(&fields), events(&template)];
        window.focus(&place, cx);
        self.previewing = Some(Open {
            of,
            place,
            opener,
            mode: current.mode(),
            fields,
            template,
            _events: events,
        });
        cx.notify();
    }

    fn close_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.previewing.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    /// Closes the choice when what it is for is not in front any more.
    pub(in crate::app) fn sync_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let there = match self.previewing.as_ref().map(|open| &open.of) {
            None => return,
            Some(Of::App) => self.settings.is_some(),
            Some(of @ Of::Tab(tab, _)) => {
                self.tab_in_front() == Some(*tab) && self.of_tree(*tab).as_ref() == Some(of)
            }
        };
        if !there {
            self.close_preview(window, cx);
        }
    }

    /// Has the documents shown as it is written, or says at the field why not.
    fn apply_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.previewing else {
            return;
        };
        match open.written(cx) {
            Ok(preview) => {
                let of = open.of.clone();
                self.close_preview(window, cx);
                self.choose_preview(of, Some(preview), window, cx);
            }
            Err(why) => {
                if let Some(field) = open.field().cloned() {
                    field.update(cx, |field, cx| {
                        field.set_error(Some(why.into()), cx);
                        field.focus(window, cx);
                    });
                }
            }
        }
    }

    fn choose_preview(
        &mut self,
        of: Of,
        preview: Option<RecordPreview>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preview = preview.map(Arc::new);
        match of {
            Of::App => {
                let preview = preview.unwrap_or_default();
                self.change_settings(|it| it.record_preview = preview, window, cx);
            }
            Of::Tab(tab, place) => {
                let how = Reading::Arrange(tab, place, Arrange::Preview(preview));
                self.perform(Action::Firestore(how), window, cx);
            }
        }
    }

    /// The line of a document that is loaded, as the choice would write it.
    fn example(&self, open: &Open, cx: &Context<Self>) -> Option<String> {
        let Of::Tab(tab, place) = &open.of else {
            return None;
        };
        let collection = self.front.firestore.collection(*tab)?;
        let place = place.as_ref().unwrap_or_else(|| collection.spot());
        let table = collection.table_of(place)?;
        let mut rows = table.rows().iter().enumerate();
        let (_, row) = rows.find(|(at, _)| !table.missing().contains(at))?;
        let writes = Previewing::new(Arc::new(open.written(cx).ok()?));
        let show = self.showing_in(*tab, collection.this());
        let line = Origin::of_place(collection, place).line(row, &writes, &show)?;
        Some(if line.is_empty() {
            tr!("The first loaded document would show nothing.")
        } else {
            tr!("The first loaded document: {line}", line = line)
        })
    }

    pub(in crate::app) fn preview_panel(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.previewing.as_ref()?;
        let title = match &open.of {
            Of::App => tr!("Preview of a document"),
            Of::Tab(..) => tr!("Preview of the documents"),
        };
        let quiet = |text: &str| say(text, Type::Caption, theme.colors.text_secondary, theme);
        let modes = PreviewMode::ALL.into_iter().enumerate();
        let modes = modes.map(|(at, mode)| Item::new(at.to_string(), mode.name()));
        let modes = Choice::radios(
            "preview-mode",
            title.clone(),
            modes.collect(),
            Some(open.mode.index()),
        )
        .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
            if let (Some(open), Some(mode)) = (&mut this.previewing, PreviewMode::ALL.get(at)) {
                open.mode = *mode;
                cx.notify();
            }
        }));
        let laid = match &open.of {
            Of::App => None,
            Of::Tab(tab, place) => self.front.firestore.laid_at(*tab, place.as_ref()),
        };
        let note = laid.map_or_else(
            || tr!("For every tree of documents without a choice for its collection path."),
            Self::layout_note,
        );
        let apply = Button::new("apply-preview", tr!("Apply"))
            .kind(Kind::Primary)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.apply_preview(window, cx)));
        let of = open.of.clone();
        let usual = laid.map(|laid| {
            let usual = Button::new("usual-preview", tr!("As the settings say"))
                .kind(Kind::Quiet)
                .height(Height::Compact);
            if laid.preview().is_none() {
                return usual.disabled(tr!("Nothing else was chosen."));
            }
            usual.on_click(cx.listener(move |this, _, window, cx| {
                this.close_preview(window, cx);
                this.choose_preview(of.clone(), None, window, cx);
            }))
        });
        let content = div()
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .px(theme.space.m)
            .child(quiet(&tr!(
                "What a closed document shows on its line in the tree."
            )))
            .child(modes)
            .children(open.field().cloned())
            .children(self.example(open, cx).map(|line| {
                div()
                    .id("preview-example")
                    .w_full()
                    .overflow_hidden()
                    .child(say(&line, Type::Small, theme.colors.text, theme).truncate())
            }))
            .child(quiet(&note))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .child(apply)
                    .children(usual),
            );
        let close = Button::icon_only("close-preview", Icon::X, tr!("Close"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.close_preview(window, cx)));
        let sheet = Sheet {
            ids: ["preview-panel", "outside-preview"],
            title: &title,
            place: &open.place,
            shut: Self::close_preview,
        };
        Some(self.sheet(&sheet, close, content, theme, window, cx))
    }
}

/// What writes the lines of the closed documents of a tree.
#[derive(Clone, Default)]
pub(super) struct Writes {
    pub previewing: Rc<Previewing>,
    pub origin: Origin,
}
