//! The gallery: every component in every state (UX-082). It is the source of the pictures the
//! tests keep. Its words are samples, not part of the app.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Entity, SharedString, Subscription, Window, div, px};

use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item};
use crate::components::details::{self, Details};
use crate::components::dialog::{self, Dialog, Dismissed};
use crate::components::editor::{Allowed, ValueEditor};
use crate::components::field::{Breaks, TextField};
use crate::components::menu::{self, Entry, MenuButton};
use crate::components::palette::{self, Palette};
use crate::components::scroll::{Axis, Extent, ScrollArea, ScrollBar};
use crate::components::select::{self, Select};
use crate::components::spinner::spinner;
use crate::components::suggest::{Source, SuggestField, Suggestion};
use crate::components::table::{Cell, Column, Event, Manner, Order, Rows, Table};
use crate::components::tag::{Tag, Tone};
use crate::components::toast::{Toast, Toasts};
use crate::components::toggle::{On, Toggle};
use crate::components::toolbar::Toolbar;
use crate::components::tooltip::{self, Tip};
use crate::components::tree::{Node, Section, Tree};
use crate::components::value::Value;
use crate::components::{Look, Use};
use crate::icons::{Draw as _, Icon};
use crate::keys;
use crate::text::{Type, Typeset as _};
use crate::theme::Theme;
use firecraft_model::firestore::query::MAX_QUERY_BYTES;
use firecraft_model::firestore::{DatabaseName, Edition};
use firecraft_ui_core::app::front::firestore::query::check::KINDS;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::data_views::editors::{self as draft, BytesForm, Draft};
use firecraft_ui_core::data_views::json::Markers;

/// The pages of the gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Actions,
    Fields,
    Choices,
    Messages,
    Data,
    Workbench,
    Foundations,
}

impl Page {
    pub const ALL: [Self; 7] = [
        Self::Actions,
        Self::Fields,
        Self::Choices,
        Self::Messages,
        Self::Data,
        Self::Workbench,
        Self::Foundations,
    ];

    /// The name in lower case, as the pictures are called.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Actions => "actions",
            Self::Fields => "fields",
            Self::Choices => "choices",
            Self::Messages => "messages",
            Self::Data => "data",
            Self::Workbench => "workbench",
            Self::Foundations => "foundations",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Actions => "Actions",
            Self::Fields => "Fields",
            Self::Choices => "Choices",
            Self::Messages => "Messages",
            Self::Data => "Data",
            Self::Workbench => "Workbench",
            Self::Foundations => "Foundations",
        }
    }

    const fn about(self) -> &'static str {
        match self {
            Self::Actions => "Buttons and menus. One primary action in a view, the rest quieter.",
            Self::Fields => "Text and options. An error is said in words, next to its field.",
            Self::Choices => "Switches, checkboxes, radio buttons, segments and tabs.",
            Self::Messages => "What the app says: tags, tooltips, toasts and dialogs.",
            Self::Data => "The table draws only the rows and columns in view.",
            Self::Workbench => "How a view of data is put together, with made-up data.",
            Self::Foundations => "Type, color, spacing and icons that everything is made of.",
        }
    }

    const fn icon(self) -> Icon {
        match self {
            Self::Actions => Icon::Flame,
            Self::Fields => Icon::Pencil,
            Self::Choices => Icon::ListTree,
            Self::Messages => Icon::Bell,
            Self::Data => Icon::Table,
            Self::Workbench => Icon::Folder,
            Self::Foundations => Icon::Hash,
        }
    }
}

struct People;

const PEOPLE: [(&str, &str, u32, &str); 8] = [
    ("ada", "Ada Lovelace", 1815, "London"),
    ("alan", "Alan Turing", 1912, "Manchester"),
    ("barbara", "Barbara Liskov", 1939, "Los Angeles"),
    ("dorothy", "Dorothy Vaughan", 1910, "Hampton"),
    ("edsger", "Edsger Dijkstra", 1930, "Rotterdam"),
    ("grace", "Grace Hopper", 1906, "New York"),
    (
        "katherine",
        "Katherine Johnson",
        1918,
        "White Sulphur Springs",
    ),
    ("tony", "Tony Hoare", 1934, "Colombo"),
];

impl Rows for People {
    fn count(&self) -> usize {
        100_000
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        let place = row.checked_rem(PEOPLE.len()).unwrap_or(0);
        let Some((id, name, born, city)) = PEOPLE.get(place).copied() else {
            return Cell::default();
        };
        match column {
            "id" => Cell::new(format!("{id}-{row:05}")).manner(Manner::Strong),
            "name" => Cell::new(name).manner(Manner::Data(Value::Text)),
            "born" => Cell::new(born.to_string()).manner(Manner::Data(Value::Number)),
            "city" => Cell::new(city).manner(Manner::Data(Value::Text)),
            "nickname" if place == 3 => Cell::new("null").manner(Manner::Data(Value::Null)),
            "nickname" => Cell::default().spoken("absent"),
            "active" => Cell::new(if place == 5 { "false" } else { "true" })
                .manner(Manner::Data(Value::Truth)),
            "seen" => Cell::new(format!("2026-01-{:02} 12:00", place.saturating_add(10)))
                .manner(Manner::Data(Value::Time)),
            _ => Cell::new(format!(
                "projects/demo-sample/databases/default/documents/people/{id}"
            ))
            .manner(Manner::Data(Value::Reference)),
        }
    }
}

/// See the module documentation.
pub struct Gallery {
    page: Page,
    fields: Vec<Entity<TextField>>,
    selects: Vec<Entity<Select>>,
    editors: Vec<(&'static str, Entity<ValueEditor>)>,
    path: Entity<SuggestField>,
    code: Entity<TextField>,
    menus: Vec<Entity<MenuButton>>,
    table: Entity<Table>,
    empty: Entity<Table>,
    sample: Entity<Table>,
    filter: Entity<TextField>,
    details: Entity<Details>,
    /// Whether the details are open beside the table.
    beside: bool,
    palette: Entity<Palette>,
    way: usize,
    folded: bool,
    specimen: Entity<Dialog>,
    still: Entity<Toasts>,
    toasts: Entity<Toasts>,
    open: Option<(Entity<Dialog>, Subscription)>,
    choices: [usize; 4],
    on: [bool; 2],
    _events: [Subscription; 4],
}

fn actions() -> Vec<Entry> {
    vec![
        menu::Item::new("open", "Open")
            .icon(Icon::Folder)
            .shortcut("Enter")
            .into(),
        menu::Item::new("copy", "Copy as")
            .icon(Icon::Copy)
            .entries(vec![
                menu::Item::new("json", "JSON").shortcut("Ctrl+J").into(),
                menu::Item::new("path", "Path").into(),
                menu::Item::new("code", "Code").into(),
            ])
            .into(),
        menu::Item::new("pinned", "Pinned").checked(true).into(),
        Entry::Separator,
        menu::Item::new("export", "Export")
            .disabled("Nothing is selected.")
            .into(),
        menu::Item::new("delete", "Delete")
            .icon(Icon::Trash)
            .shortcut("Del")
            .danger()
            .into(),
    ]
}

fn places() -> Vec<select::Choice> {
    vec![
        select::Choice::new("us-central1").detail("Iowa"),
        select::Choice::new("europe-west1").detail("Belgium"),
        select::Choice::new("asia-northeast1").disabled("Not offered for this project."),
        select::Choice::new("southamerica-east1").detail("São Paulo"),
    ]
}

fn row_name(row: usize) -> String {
    format!("Row {} of 100000", row.saturating_add(1))
}

/// The fields of a row, as the panel beside the table shows them.
fn row_fields(row: usize) -> Vec<details::Field> {
    use details::Field;

    let text = |column: &str| People.cell(row, column).shown();
    vec![
        Field::new("name", "string", text("name"), Value::Text),
        Field::new("born", "number", text("born"), Value::Number),
        Field::json(
            "address",
            "map",
            "{\n  \"city\": \"London\",\n  \"floor\": 3,\n  \"lift\": true,\n  \"door\": null\n}",
        ),
        Field::json("tags", "array", "[\"early\", \"reader\"]"),
        Field::new("nickname", "null", "null", Value::Null),
        Field::new("active", "boolean", text("active"), Value::Truth),
        Field::new("last seen", "timestamp", text("seen"), Value::Time),
        Field::new("path", "reference", text("path"), Value::Reference),
    ]
}

/// What the palette finds for `words`.
fn found(words: &str) -> Vec<palette::Group> {
    use palette::Entry;

    let groups = [
        (
            "Collections",
            vec![
                Entry::new("people", "people", Icon::Folder).detail("Shop, live"),
                Entry::new("orders", "orders", Icon::Folder).detail("Shop, live"),
                Entry::new("invoices", "orders/invoices", Icon::Folder).detail("Shop, staging"),
            ],
        ),
        (
            "Projects",
            vec![
                Entry::new("live", "Shop, live", Icon::Flame).detail("demo-project"),
                Entry::new("staging", "Shop, staging", Icon::Flame).detail("demo-project"),
            ],
        ),
        (
            "Actions",
            vec![
                Entry::new("test", "Test connection", Icon::RefreshCw),
                Entry::new("settings", "Connection settings", Icon::Settings).shortcut("Ctrl+,"),
            ],
        ),
    ];
    groups
        .into_iter()
        .map(|(label, mut entries)| {
            entries.retain(|entry| entry.label().to_lowercase().contains(words));
            palette::Group {
                label: label.into(),
                entries,
            }
        })
        .filter(|group| !group.entries.is_empty())
        .collect()
}

impl Gallery {
    pub fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = Self::sample_fields(window, cx);
        let selects = Self::sample_selects(window, cx);
        let menus = vec![
            cx.new(|_| MenuButton::new("Actions", None, actions())),
            cx.new(|_| MenuButton::new("More", Some(Icon::Ellipsis), actions())),
        ];
        let table = cx.new(|cx| {
            let columns = vec![
                Column::new("id", "Document", 160.0)
                    .pinned()
                    .order(Some(Order::Rising)),
                Column::new("name", "name", 184.0).kind("string"),
                Column::new("born", "born", 112.0).kind("number"),
                Column::new("city", "city", 200.0).kind("string"),
                Column::new("nickname", "nickname", 144.0).kind("string"),
                Column::new("active", "active", 128.0).kind("boolean"),
                Column::new("seen", "last seen", 176.0).kind("timestamp"),
                Column::new("path", "path", 360.0).kind("reference"),
            ];
            let names = ["Rows".into(), "Columns".into()];
            Table::new("People", names, columns, Rc::new(People), cx)
                .description("100,000 documents loaded.")
                .numbered()
                .selected_rows([2, 3])
        });
        let sample = cx.new(|cx| {
            let columns = vec![
                Column::new("id", "Document", 152.0).pinned(),
                Column::new("name", "name", 176.0).kind("string"),
                Column::new("born", "born", 112.0).kind("number"),
                Column::new("nickname", "nickname", 144.0).kind("string"),
                Column::new("active", "active", 128.0).kind("boolean"),
                Column::new("seen", "last seen", 176.0).kind("timestamp"),
            ];
            let names = ["Rows".into(), "Columns".into()];
            Table::new("Sample", names, columns, Rc::new(People), cx)
                .description("100,000 documents loaded.")
                .numbered()
                .selected_rows([3])
        });
        let details = cx.new(|cx| Details::new(row_name(3), row_fields(3), window, cx));
        let palette = cx.new(|cx| {
            let scopes = [('>', "Actions"), ('@', "Projects"), ('#', "Collections")];
            let scopes = scopes.map(|(mark, label)| palette::Scope {
                label: label.into(),
                mark,
            });
            Palette::new(
                "Search or type a command",
                scopes.to_vec(),
                found(""),
                window,
                cx,
            )
        });
        let filter = cx.new(|cx| {
            TextField::new("Filter documents", Breaks::AtEnd, window, cx)
                .search()
                .label_hidden()
                .placeholder("Filter documents")
        });
        let events = [
            cx.subscribe(&table, Self::sort),
            cx.subscribe(&sample, |this: &mut Self, table, event: &Event, cx| {
                if *event == Event::Selected
                    && let Some(row) = table.read(cx).selected().first().copied()
                {
                    this.details.update(cx, |details, cx| {
                        details.set(row_name(row), row_fields(row), cx);
                    });
                    this.beside = true;
                    cx.notify();
                }
            }),
            cx.subscribe(
                &details,
                |this: &mut Self, _, _: &details::Dismissed, cx| {
                    this.beside = false;
                    cx.notify();
                },
            ),
            cx.subscribe(
                &palette,
                |_: &mut Self, palette, event: &palette::Event, cx| {
                    if *event == palette::Event::Searched {
                        palette.update(cx, |palette, cx| {
                            let words = palette.words(cx).to_lowercase();
                            palette.set(found(&words), cx);
                        });
                    }
                },
            ),
        ];
        let empty = cx.new(|cx| {
            let columns = vec![Column::new("id", "Document", 160.0)];
            let names = ["Rows".into(), "Columns".into()];
            Table::new("Results", names, columns, Rc::new(Nothing), cx)
                .empty("No document matches this query.")
        });
        let still = cx.new(|cx| Toasts::new("Dismiss", cx).in_place());
        still.update(cx, |toasts, cx| {
            for toast in [
                Toast::new(Tone::Info, "Document deleted.").action("Undo"),
                Toast::new(
                    Tone::Danger,
                    "The change could not be saved: the document was changed by someone else.",
                ),
            ] {
                toasts.show(toast, window, cx);
            }
        });
        let specimen = cx.new(|cx| {
            Dialog::specimen(
                "Delete 3 documents?",
                "They are deleted from the emulator project sample. This can be undone until the \
                 view is closed.",
                cx,
            )
            .tone(Tone::Danger)
        });
        Self {
            page,
            fields,
            selects,
            editors: Self::sample_editors(window, cx),
            path: Self::sample_path(window, cx),
            code: Self::sample_code(window, cx),
            menus,
            table,
            empty,
            sample,
            filter,
            details,
            beside: true,
            palette,
            way: 0,
            folded: false,
            specimen,
            still,
            toasts: cx.new(|cx| Toasts::new("Dismiss", cx)),
            open: None,
            choices: [1, 0, 1, 0],
            on: [true, false],
            _events: events,
        }
    }

    fn sample_fields(window: &mut Window, cx: &mut Context<Self>) -> Vec<Entity<TextField>> {
        let mut make = |build: &dyn Fn(TextField) -> TextField, label: &'static str| {
            cx.new(|cx| build(TextField::new(label, Breaks::of_name(), window, cx)))
        };
        let fields = vec![
            make(
                &|field| {
                    field
                        .placeholder("Sample project")
                        .hint("Shown in the sidebar.")
                },
                "Name",
            ),
            make(
                &|field| field.text("users/ada").mono().look(Look::Hovered),
                "Path",
            ),
            make(
                &|field| field.text("Analytics").look(Look::Focused),
                "Focused",
            ),
            make(&|field| field.text("users//ada").mono(), "Invalid"),
            make(&|field| field.text("sample-project"), "Disabled"),
            make(&|field| field.text("us-central1"), "Busy"),
            make(
                &|field| {
                    field
                        .text("correct horse")
                        .masked(Some(("Show".into(), "Hide".into())))
                },
                "Passphrase",
            ),
            make(
                &|field| field.search().placeholder("Find a collection"),
                "Search",
            ),
            make(
                &|field| field.text("ad\u{202e}min\u{200b} \u{7}bell").mono(),
                "Hostile text",
            ),
        ];
        let set = |at: usize, usable: Use, error: Option<&'static str>, cx: &mut Context<Self>| {
            if let Some(field) = fields.get(at) {
                field.update(cx, |field, cx| {
                    field.set_usable(usable, cx);
                    field.set_error(error.map(SharedString::from), cx);
                });
            }
        };
        set(3, Use::Ready, Some("A path has no empty part."), cx);
        set(
            4,
            Use::Disabled("The connection is read-only.".into()),
            None,
            cx,
        );
        set(5, Use::Busy, None, cx);
        fields
    }

    fn sample_selects(window: &mut Window, cx: &mut Context<Self>) -> Vec<Entity<Select>> {
        let selects = vec![
            cx.new(|cx| {
                Select::new("Location", places(), Some(1), cx).hint("Where the data is kept.")
            }),
            cx.new(|cx| {
                Select::new("Nothing chosen", places(), None, cx).placeholder("Choose one")
            }),
            cx.new(|cx| Select::new("Focused", places(), Some(0), cx).look(Look::Focused)),
            cx.new(|cx| Select::new("Invalid", places(), Some(3), cx)),
            cx.new(|cx| Select::new("Disabled", places(), Some(0), cx)),
            cx.new(|cx| Select::new("Busy", places(), Some(0), cx)),
        ];
        let mut set =
            |at: usize, usable: Use, error: Option<&'static str>, cx: &mut Context<Self>| {
                if let Some(select) = selects.get(at) {
                    select.update(cx, |select, cx| {
                        select.set_usable(usable, window, cx);
                        select.set_error(error.map(SharedString::from), cx);
                    });
                }
            };
        set(3, Use::Ready, Some("This location has no database."), cx);
        set(
            4,
            Use::Disabled("It cannot be changed later.".into()),
            None,
            cx,
        );
        set(5, Use::Busy, None, cx);
        selects
    }

    /// An editor of every type, and what they say of a text that is no value.
    fn sample_editors(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(&'static str, Entity<ValueEditor>)> {
        let text = |text: &str| Draft::String(text.to_owned());
        let samples = [
            ("String", text("Ada Example")),
            ("Integer", Draft::Integer("36".into())),
            ("Double", Draft::Double("9.25".into())),
            ("Boolean", Draft::Boolean(true)),
            ("Timestamp", Draft::Timestamp("2026-12-22T10:15:30Z".into())),
            ("Null", Draft::Null),
            (
                "Bytes",
                Draft::Bytes {
                    text: "RmlyZUNyYWZ0".into(),
                    form: BytesForm::Base64,
                },
            ),
            (
                "Reference",
                Draft::Reference {
                    path: "teams/blue".into(),
                    other_database: true,
                    database: "reports".into(),
                    project: None,
                },
            ),
            (
                "Geopoint, one part wrong",
                Draft::GeoPoint {
                    latitude: "38.72".into(),
                    longitude: "west".into(),
                },
            ),
            ("Not of its type", Draft::Integer("thirty".into())),
            (
                "Array",
                Draft::Array(vec![text("early"), Draft::Integer("7".into())]),
            ),
            (
                "Map",
                Draft::Map(vec![
                    draft::Entry {
                        name: "city".into(),
                        draft: text("Lisbon"),
                    },
                    draft::Entry {
                        name: "open".into(),
                        draft: Draft::Boolean(false),
                    },
                ]),
            ),
        ];
        let Some(this) = DatabaseName::new("sample-project", "(default)") else {
            return Vec::new();
        };
        let allowed = Allowed {
            this,
            edition: Edition::Standard,
            kinds: KINDS.to_vec(),
            items: None,
            level: 0,
            breaks: Breaks::of_name(),
        };
        samples
            .into_iter()
            .map(|(name, draft)| {
                let allowed = allowed.clone();
                (
                    name,
                    cx.new(|cx| ValueEditor::new(draft, allowed, window, cx)),
                )
            })
            .collect()
    }

    fn sample_path(window: &mut Window, cx: &mut Context<Self>) -> Entity<SuggestField> {
        let field = cx.new(|cx| {
            TextField::new("Field path", Breaks::of_name(), window, cx)
                .hint("Down opens what completes it.")
                .mono()
                .compact()
        });
        let source: Source = Rc::new(|typed: &str| {
            let known = [
                ("address.city", "String"),
                ("age", "Integer"),
                ("tags", "Array"),
            ];
            let known = known.into_iter().filter(|(path, _)| path.contains(typed));
            known
                .map(|(path, kind)| Suggestion {
                    text: path.into(),
                    detail: kind.into(),
                })
                .collect()
        });
        cx.new(|cx| SuggestField::new(field, "Fields", source, cx))
    }

    fn sample_code(window: &mut Window, cx: &mut Context<Self>) -> Entity<TextField> {
        let text = "{\n  \"age\": 36,\n  \"active\": true,\n  \"name\": \"Ada\",,\n}";
        let field = cx.new(|cx| {
            let markers = DatabaseName::new("sample-project", "(default)");
            TextField::new("Several lines", Breaks::Kept, window, cx)
                .code(markers.as_ref().map(Markers::new), MAX_QUERY_BYTES)
                .text(text)
        });
        field.update(cx, |field, cx| {
            field.set_wrong(text.find(",,").map(|at| at.saturating_add(1)), cx);
            field.set_error(Some("Line 4, column 17: a name was expected.".into()), cx);
        });
        field
    }

    fn sort(&mut self, table: Entity<Table>, event: &Event, cx: &mut Context<Self>) {
        let _ = self;
        let Event::Sort(id) = event else { return };
        table.update(cx, |table, cx| {
            let columns = table
                .columns()
                .iter()
                .cloned()
                .map(|column| {
                    let next = column.is(id).then(|| match column.current_order() {
                        Some(Order::Rising) => Order::Falling,
                        _ => Order::Rising,
                    });
                    column.order(next)
                })
                .collect();
            table.set_columns(columns, cx);
        });
    }

    fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| {
            Dialog::open(
                "Rename the connection",
                "The name is kept on this device only.",
                window,
                cx,
            )
        });
        let events = cx.subscribe_in(&dialog, window, |this, _, _: &Dismissed, window, cx| {
            this.close_dialog(window, cx);
        });
        self.open = Some((dialog, events));
        cx.notify();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((dialog, _)) = self.open.take() {
            dialog.update(cx, |dialog, cx| dialog.close(window, cx));
            cx.notify();
        }
    }

    fn choose(
        place: usize,
        cx: &mut Context<Self>,
    ) -> impl Fn(usize, &mut Window, &mut App) + 'static {
        let choose = cx.listener(move |this, at: &usize, _, cx| {
            if let Some(choice) = this.choices.get_mut(place) {
                *choice = *at;
            }
            cx.notify();
        });
        move |at, window, cx| choose(&at, window, cx)
    }

    fn actions_page(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let kinds = [
            (Kind::Primary, "Primary", Icon::Plus),
            (Kind::Secondary, "Secondary", Icon::RefreshCw),
            (Kind::Quiet, "Quiet", Icon::Copy),
            (Kind::Danger, "Danger", Icon::Trash),
        ];
        let buttons = kinds.map(|(kind, name, icon)| {
            let states = STATES.map(|(state, look, usable)| {
                let button = Button::new(state, name)
                    .kind(kind)
                    .icon(icon)
                    .look(look)
                    .usable(usable());
                specimen(theme, state, button)
            });
            wrap(theme).id(name).children(states)
        });
        let icons = STATES.map(|(state, look, usable)| {
            let button = Button::icon_only(state, Icon::Settings, "Settings")
                .look(look)
                .usable(usable());
            specimen(theme, state, button)
        });
        let more = [
            specimen(
                theme,
                "Compact",
                Button::new("compact", "Filter")
                    .height(Height::Compact)
                    .icon(Icon::Search),
            ),
            specimen(
                theme,
                "Large",
                Button::new("large", "Get started")
                    .height(Height::Large)
                    .kind(Kind::Primary)
                    .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx))),
            ),
            specimen(
                theme,
                "Stays pressed",
                Button::new("pressed", "Wrap lines").pressed(true),
            ),
            specimen(
                theme,
                "With a shortcut",
                Button::new("shortcut", "Save")
                    .shortcut("Ctrl+S")
                    .tip("Saves the document"),
            ),
        ];
        let [plain, only_icon] = [self.menus.first(), self.menus.get(1)];
        vec![
            section(theme, "Buttons", buttons),
            section(
                theme,
                "Icon buttons",
                [wrap(theme).id("icons").children(icons)],
            ),
            section(
                theme,
                "Sizes and extras",
                [wrap(theme).id("more").children(more)],
            ),
            section(
                theme,
                "Menus",
                [wrap(theme)
                    .id("menus")
                    .children(plain.map(|menu| specimen(theme, "With its name", menu.clone())))
                    .children(only_icon.map(|menu| specimen(theme, "Icon alone", menu.clone())))],
            ),
        ]
    }

    fn fields_page(&self, theme: &Theme) -> Vec<AnyElement> {
        vec![
            section(
                theme,
                "Text fields",
                [columns(theme)
                    .id("fields")
                    .children(self.fields.iter().map(|field| column(theme, field.clone())))],
            ),
            section(
                theme,
                "Paths and texts of several lines",
                [columns(theme)
                    .id("writing")
                    .child(column(theme, self.path.clone()))
                    .child(column(theme, self.code.clone()))],
            ),
            section(
                theme,
                "Typed values",
                [columns(theme)
                    .id("editors")
                    .children(self.editors.iter().map(|(name, editor)| {
                        div()
                            .w(px(theme.widths.query.value))
                            .max_w_full()
                            .flex()
                            .flex_col()
                            .gap(theme.space.xs)
                            .child(
                                div()
                                    .typeset(Type::Caption, theme)
                                    .text_color(theme.colors.text_secondary)
                                    .child(*name),
                            )
                            .child(editor.clone())
                    }))],
            ),
            section(
                theme,
                "Selects",
                [columns(theme).id("selects").children(
                    self.selects
                        .iter()
                        .map(|select| column(theme, select.clone())),
                )],
            ),
        ]
    }

    fn choices_page(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let marks = |make: &dyn Fn(&'static str, On) -> Toggle, partly: bool| {
            let rows = [On::No, On::Yes, On::Partly]
                .into_iter()
                .filter(|on| partly || *on != On::Partly);
            rows.map(|on| {
                wrap(theme)
                    .id(SharedString::from(format!("{on:?}")))
                    .children(STATES.map(|(state, look, usable)| {
                        let toggle = make(state, on).look(look).usable(usable());
                        div().min_w(theme.space.xxxl).child(toggle)
                    }))
            })
            .collect::<Vec<_>>()
        };
        let set = cx.listener(|this, (at, on): &(usize, bool), _, cx| {
            if let Some(kept) = this.on.get_mut(*at) {
                *kept = *on;
            }
            cx.notify();
        });
        let set = Rc::new(set);
        let live = |at: usize| {
            let set = set.clone();
            move |on: bool, window: &mut Window, cx: &mut App| set(&(at, on), window, cx)
        };
        let [first, second] = self.on;
        let [radio, segment, tab, _] = self.choices;
        let radios = || {
            vec![
                Item::new("none", "Ask every time"),
                Item::new("some", "Ask before deleting"),
                Item::new("all", "Never ask").disabled("Production always asks."),
                Item::new("focus", "Focused").look(Look::Focused),
            ]
        };
        vec![
            section(
                theme,
                "Checkboxes",
                marks(&|state, on| Toggle::checkbox(state, state, on), true),
            ),
            section(
                theme,
                "Switches",
                marks(
                    &|state, on| Toggle::switch(state, state, on == On::Yes),
                    false,
                ),
            ),
            section(
                theme,
                "In use",
                [columns(theme)
                    .id("live")
                    .child(column(
                        theme,
                        div()
                            .flex()
                            .flex_col()
                            .gap(theme.space.s)
                            .child(
                                Toggle::checkbox("first", "Show hidden collections", first)
                                    .on_change(live(0)),
                            )
                            .child(
                                Toggle::switch("second", "Listen for changes", second)
                                    .on_change(live(1)),
                            )
                            .child(
                                Toggle::checkbox("agree", "I have a backup", false)
                                    .invalid("Confirm this to go on."),
                            ),
                    ))
                    .child(column(
                        theme,
                        Choice::radios("ask", "Confirmations", radios(), Some(radio))
                            .on_choose(Self::choose(0, cx)),
                    ))
                    .child(column(
                        theme,
                        Choice::radios(
                            "invalid",
                            "Rules",
                            vec![Item::new("test", "Test mode"), Item::new("lock", "Locked")],
                            None,
                        )
                        .invalid("Choose one."),
                    ))],
            ),
            section(
                theme,
                "Segments",
                [wrap(theme)
                    .id("segments")
                    .child(
                        Choice::segments(
                            "view",
                            "View",
                            vec![
                                Item::new("table", "Table").icon(Icon::Table),
                                Item::new("tree", "Tree").icon(Icon::ListTree),
                                Item::new("json", "JSON").icon(Icon::Braces),
                            ],
                            segment,
                        )
                        .on_choose(Self::choose(1, cx)),
                    )
                    .child(Choice::segments(
                        "states",
                        "States",
                        vec![
                            Item::new("rest", "Rest"),
                            Item::new("hover", "Hover").look(Look::Hovered),
                            Item::new("focus", "Focus").look(Look::Focused),
                            Item::new("off", "Off").disabled("Too large."),
                        ],
                        0,
                    ))],
            ),
            section(
                theme,
                "Tabs",
                [div().id("tabs-specimen").w_full().child(
                    Choice::tabs(
                        "tabs",
                        "Open views",
                        vec![
                            Item::new("users", "users").icon(Icon::Folder),
                            Item::new("orders", "orders").icon(Icon::Folder),
                            Item::new("hover", "Hovered").look(Look::Hovered),
                            Item::new("focus", "Focused").look(Look::Focused),
                            Item::new("off", "Disabled").disabled("The connection is closed."),
                            Item::new("long", "a-collection-with-a-very-long-name")
                                .icon(Icon::Folder),
                        ],
                        tab,
                    )
                    .on_choose(Self::choose(2, cx))
                    .on_close(|_, _, _| ()),
                )],
            ),
        ]
    }

    fn messages_page(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tones = [
            (Tone::Neutral, "Draft"),
            (Tone::Info, "Emulator"),
            (Tone::Success, "Connected"),
            (Tone::Warning, "Staging"),
            (Tone::Danger, "Production"),
        ];
        let connections = [
            "Cyan", "Violet", "Magenta", "Pink", "Lime", "Teal", "Sand", "Grey",
        ];
        vec![
            section(
                theme,
                "Tags",
                [
                    wrap(theme)
                        .id("tones")
                        .children(tones.map(|(tone, text)| Tag::new(text, text).tone(tone)))
                        .child(Tag::new("filter", "born > 1900").on_remove("Remove", |_, _, _| ())),
                    wrap(theme).id("connections").children(
                        connections
                            .into_iter()
                            .enumerate()
                            .map(|(at, name)| Tag::new(name, name).tone(Tone::Connection(at))),
                    ),
                ],
            ),
            section(
                theme,
                "Tooltips",
                [wrap(theme)
                    .id("tooltips")
                    .child(tooltip::panel(
                        &Tip::new("Run the query").shortcut(Some("Ctrl+Enter".into())),
                        theme,
                    ))
                    .child(tooltip::panel(
                        &Tip::new(
                            "The connection is read-only. Change this in its settings to edit \
                             documents.",
                        ),
                        theme,
                    ))],
            ),
            section(
                theme,
                "Toasts and dialogs",
                [
                    columns(theme)
                        .id("overlays")
                        .items_start()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(theme.widths.toast))
                                .child(self.still.clone()),
                        )
                        .child(
                            dialog::layer(
                                &self.specimen,
                                None,
                                vec![
                                    Button::new("keep", "Keep them").into_any_element(),
                                    Button::new("delete", "Delete")
                                        .kind(Kind::Danger)
                                        .into_any_element(),
                                ],
                            )
                            .in_place(),
                        ),
                    wrap(theme)
                        .id("try")
                        .child(Button::new("dialog", "Open a dialog").on_click(
                            cx.listener(|this, _, window, cx| this.open_dialog(window, cx)),
                        ))
                        .child(Button::new("toast", "Show a toast").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.toasts.update(cx, |toasts, cx| {
                                    toasts.show(Toast::new(Tone::Success, "Saved."), window, cx);
                                });
                            },
                        ))),
                ],
            ),
        ]
    }

    fn data_page(&self, theme: &Theme) -> Vec<AnyElement> {
        let framed = |height: f32, content: AnyElement| {
            div()
                .w_full()
                .h(px(theme.widths.list_height * height))
                .rounded(theme.radius_control)
                .border(theme.hairline)
                .border_color(theme.colors.border)
                .overflow_hidden()
                .child(content)
        };
        let extent = Extent {
            offset: 60.0,
            view: 100.0,
            content: 400.0,
        };
        let bars = [
            ("Rest", Look::Live),
            ("Hover", Look::Hovered),
            ("Pressed", Look::Pressed),
        ]
        .map(|(state, look)| {
            let bar = |id: &str, axis| {
                let id = SharedString::from(format!("{state}-{id}"));
                ScrollBar::new(id, state, axis, extent).look(look)
            };
            specimen(
                theme,
                state,
                div()
                    .flex()
                    .gap(theme.space.s)
                    .size(px(theme.widths.tab[0]))
                    .child(bar("down", Axis::Down))
                    .child(div().flex_1().child(bar("across", Axis::Across))),
            )
        });
        vec![
            section(
                theme,
                "Table",
                [framed(1.0, self.table.clone().into_any_element()).id("full")],
            ),
            section(
                theme,
                "Without rows",
                [framed(0.4, self.empty.clone().into_any_element()).id("empty")],
            ),
            section(
                theme,
                "Scroll bars",
                [wrap(theme).id("bars").children(bars)],
            ),
        ]
    }

    fn workbench_page(
        &self,
        narrow: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors;
        let framed = || {
            div()
                .w_full()
                .rounded(theme.radius_card)
                .border(theme.hairline)
                .border_color(c.border)
                .overflow_hidden()
        };
        let ways = Choice::segments(
            "ways",
            "View as",
            vec![
                Item::new("table", "Table").icon(Icon::Table),
                Item::new("tree", "Tree").icon(Icon::ListTree),
                Item::new("json", "JSON").icon(Icon::Braces),
            ],
            self.way,
        )
        .on_choose(cx.processor(|this: &mut Self, at: usize, _, cx| {
            this.way = at;
            cx.notify();
        }));
        let open = Button::new("beside", "Details")
            .pressed(self.beside)
            .on_click(cx.listener(|this, _, _, cx| {
                this.beside = !this.beside;
                cx.notify();
            }));
        let toolbar = Toolbar::new("Documents", self.filter.clone())
            .end(ways)
            .end(open)
            .end(
                Button::new("add", "Add document")
                    .kind(Kind::Primary)
                    .icon(Icon::Plus),
            );
        let height = px(theme.widths.list_height);
        let details = self.beside.then(|| {
            div()
                .flex_none()
                .map(|el| {
                    if narrow {
                        el.w_full().h(height).border_t(theme.hairline)
                    } else {
                        el.w(px(theme.widths.details))
                            .h_full()
                            .border_l(theme.hairline)
                    }
                })
                .border_color(c.border)
                .child(self.details.clone())
        });
        let table = div()
            .min_w_0()
            .map(|el| {
                if narrow {
                    el.w_full().h(height)
                } else {
                    el.flex_1().h_full()
                }
            })
            .child(self.sample.clone());
        let view = framed().id("view").flex().flex_col().child(toolbar).child(
            div()
                .w_full()
                .flex()
                .map(|el| if narrow { el.flex_col() } else { el.h(height) })
                .child(table)
                .children(details),
        );
        vec![
            section(theme, "Table with the details of a row", [view]),
            section(
                theme,
                "Command palette",
                [div()
                    .id("palette-place")
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(self.palette.clone())],
            ),
            section(
                theme,
                "Tree",
                [framed()
                    .id("tree-place")
                    .max_w(px(theme.widths.details))
                    .p(theme.space.s)
                    .child(self.tree(cx))],
            ),
        ]
    }

    fn tree(&self, cx: &mut Context<Self>) -> Tree {
        let mut people = vec![
            Node::new("people", "people", Icon::Folder)
                .detail("1,204")
                .data()
                .open(!self.folded),
        ];
        if !self.folded {
            people.extend([
                Node::new("letters", "letters", Icon::Folder)
                    .detail("88")
                    .data()
                    .level(1)
                    .here(true),
                Node::new("notes", "notes", Icon::Folder)
                    .detail("12")
                    .data()
                    .level(1),
            ]);
        }
        people.push(
            Node::new("orders", "orders", Icon::Folder)
                .detail("56,310")
                .data(),
        );
        let sections = vec![
            Section {
                label: "Collections".into(),
                nodes: people,
            },
            Section {
                label: "Indexes".into(),
                nodes: vec![Node::new("indexes", "Composite", Icon::ListTree).detail("4")],
            },
        ];
        Tree::new("sample-tree", "Shop, live", sections).on_fold(cx.listener(
            |this, _: &SharedString, _, cx| {
                this.folded = !this.folded;
                cx.notify();
            },
        ))
    }

    fn foundations_page(theme: &Theme) -> Vec<AnyElement> {
        let c = theme.colors;
        let steps = [
            (Type::Display, "Display"),
            (Type::Title, "Title"),
            (Type::Heading, "Heading, in bold"),
            (Type::Body, "Body text that is read at length"),
            (Type::Button, "Button, in semibold"),
            (Type::Small, "Small text for controls"),
            (Type::Caption, "Caption below a field"),
            (Type::Label, "LABEL OVER A SECTION"),
            (Type::Mono, "users/ada 0O1lI {}"),
            (Type::MonoSmall, "2026-01-31T12:00:00Z"),
        ];
        let colors = [
            ("Canvas", c.canvas),
            ("Surface", c.surface),
            ("Raised", c.raised),
            ("Hover", c.hover),
            ("Selected", c.selected),
            ("Accent", c.accent),
            ("Fill", c.accent_fill),
            ("Danger", c.danger),
            ("Warning", c.warning),
            ("Success", c.success),
            ("Info", c.info),
            ("String", c.data.string),
            ("Number", c.data.number),
            ("Boolean", c.data.boolean),
            ("Timestamp", c.data.time),
            ("Reference", c.data.reference),
        ]
        .map(|(name, color)| {
            let swatch = div()
                .w(px(theme.widths.tab[0]))
                .h(theme.space.xxxl)
                .rounded(theme.radius_control)
                .bg(color)
                .border(theme.hairline)
                .border_color(c.border);
            specimen(theme, name, swatch)
        });
        let icons = Icon::ALL.iter().chain(&Icon::MORE).map(|icon| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(theme.control_large)
                .child(icon.draw(theme.icon_m, c.text_secondary))
        });
        vec![
            section(
                theme,
                "Type",
                steps.map(|(step, text)| {
                    div()
                        .id(text)
                        .typeset(step, theme)
                        .max_w_full()
                        .truncate()
                        .child(text)
                }),
            ),
            section(theme, "Color", [wrap(theme).id("colors").children(colors)]),
            section(
                theme,
                "Icons",
                [div()
                    .id("icons")
                    .flex()
                    .flex_wrap()
                    .gap(theme.space.xs)
                    .children(icons)],
            ),
            section(
                theme,
                "Work under way",
                [wrap(theme)
                    .id("spinners")
                    .items_center()
                    .child(spinner(
                        "small",
                        theme.icon_s,
                        c.text_secondary.into(),
                        theme,
                    ))
                    .child(spinner("large", theme.icon_l, c.accent.into(), theme))],
            ),
        ]
    }
}

struct Nothing;

impl Rows for Nothing {
    fn count(&self) -> usize {
        0
    }

    fn cell(&self, _: usize, _: &str) -> Cell {
        Cell::default()
    }
}

/// The name of a state, how a control is drawn in it, and whether it can be used.
type State = (&'static str, Look, fn() -> Use);

/// Every state a control can be in, side by side.
const STATES: [State; 6] = [
    ("Rest", Look::Live, || Use::Ready),
    ("Hover", Look::Hovered, || Use::Ready),
    ("Pressed", Look::Pressed, || Use::Ready),
    ("Focus", Look::Focused, || Use::Ready),
    ("Disabled", Look::Live, || {
        Use::Disabled(SharedString::new_static("The connection is read-only."))
    }),
    ("Busy", Look::Live, || Use::Busy),
];

/// A control with what it shows below it.
fn specimen(theme: &Theme, caption: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(theme.space.s)
        .child(control)
        .child(
            div()
                .typeset(Type::Caption, theme)
                .text_color(theme.colors.text_muted)
                .child(caption),
        )
}

fn wrap(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(theme.space.l)
        .max_w_full()
}

/// Columns as wide as a field, as many as fit.
fn columns(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(theme.space.xl)
        .w_full()
}

fn column(theme: &Theme, content: impl IntoElement) -> Div {
    div()
        .flex_grow_1()
        .flex_basis(px(theme.widths.field))
        .min_w_0()
        .max_w(px(theme.widths.field + f32::from(theme.space.xl)))
        .child(content)
}

fn section(
    theme: &Theme,
    title: &'static str,
    content: impl IntoIterator<Item = impl IntoElement>,
) -> AnyElement {
    let c = theme.colors;
    div()
        .id(title)
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space.l)
        .p(theme.space.xl)
        .rounded(theme.radius_card)
        .bg(c.surface)
        .border(theme.hairline)
        .border_color(c.border)
        .child(div().typeset(Type::Heading, theme).child(title))
        .children(content)
        .into_any_element()
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let narrow = theme.layout(window.viewport_size().width) == LayoutClass::Compact;
        let side = if narrow {
            theme.space.l
        } else {
            theme.space.xxl
        };
        let sections = match self.page {
            Page::Actions => self.actions_page(&theme, cx),
            Page::Fields => self.fields_page(&theme),
            Page::Choices => self.choices_page(&theme, cx),
            Page::Messages => self.messages_page(&theme, cx),
            Page::Data => self.data_page(&theme),
            Page::Workbench => self.workbench_page(narrow, &theme, cx),
            Page::Foundations => Self::foundations_page(&theme),
        };
        let turn = cx.listener(|this, at: &usize, _, cx| {
            if let Some(page) = Page::ALL.get(*at) {
                this.page = *page;
            }
            cx.notify();
        });
        let pages = Choice::tabs(
            "pages",
            "Pages",
            Page::ALL
                .iter()
                .map(|page| Item::new(page.id(), page.title()).icon(page.icon()))
                .collect(),
            Page::ALL
                .iter()
                .position(|page| *page == self.page)
                .unwrap_or(0),
        )
        .on_choose(move |at, window, cx| turn(&at, window, cx));
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.l)
            .px(side)
            .py(theme.space.xl)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xs)
                    .pb(theme.space.s)
                    .child(
                        div()
                            .typeset(Type::Display, &theme)
                            .child(self.page.title()),
                    )
                    .child(
                        div()
                            .typeset(Type::Body, &theme)
                            .text_color(c.text_secondary)
                            .child(self.page.about()),
                    ),
            )
            .children(sections);
        let layer = self.open.as_ref().map(|(dialog, _)| {
            let close = |id: &'static str, label: &'static str, kind| {
                Button::new(id, label)
                    .kind(kind)
                    .on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)))
                    .into_any_element()
            };
            dialog::layer(
                dialog,
                self.fields
                    .first()
                    .map(|field| field.clone().into_any_element()),
                vec![
                    close("cancel", "Cancel", Kind::Secondary),
                    close("rename", "Rename", Kind::Primary),
                ],
            )
        });
        keys::root(
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(c.canvas)
                .text_color(c.text)
                .typeset(Type::Small, &theme)
                .child(
                    div()
                        .flex_none()
                        .pt(theme.space.s)
                        .px(theme.space.s)
                        .pb(theme.space.s)
                        .bg(c.surface)
                        .border_b(theme.hairline)
                        .border_color(c.border)
                        .child(pages),
                )
                .child(div().flex_1().min_h_0().child(ScrollArea::new(
                    SharedString::from(format!("page-{}", self.page.id())),
                    ["Page".into(), "Page, across".into()],
                    content,
                )))
                .children(layer)
                .child(self.toasts.clone()),
        )
    }
}
