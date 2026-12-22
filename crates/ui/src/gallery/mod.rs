//! The component gallery (UX-082): every component of spec 006, section 7, in every state that
//! applies to it (UX-080).
//!
//! [`show`] draws the whole gallery in the theme, density and scale already applied to the
//! context, at whatever width the `Ui` offers; [`show_section`] draws one [`Section`], which is
//! what the snapshot tests take, one image per section. The documentation takes its screenshots
//! from the same images.
//!
//! Hovered, pressed and focused samples are drawn with the state forced (see
//! [`crate::preview`]): egui's look for that state, and for focus the ring painted by the same
//! function the focus plugin uses, so that one still image holds every state. Each overlay
//! appears twice: drawn in place, so the snapshot shows it, and behind a real trigger, so the
//! keyboard test can open it and leave it with Escape.
//!
//! [`REQUIRED`] says which states each component must show, and the gallery notes each sample
//! it draws ([`shown`]); the UX-080 test compares the two, so a missing state fails it.

use egui::{
    Context, Frame, Id, Key, KeyboardShortcut, Modifiers, Response, RichText, Sense, Stroke, Ui,
    Vec2,
};
use firecraft_i18n::tr;

use crate::components::chip::{self, Environment, Status, Tone};
use crate::components::feedback::{self, ErrorReport, Notification};
use crate::components::layout::{self, Split};
use crate::components::menu::{self, MenuItem};
use crate::components::overlay::{self, Answer, Confirmation, Overlay};
use crate::components::tabs::{self, TabItem};
use crate::components::{Button, IconButton, TextArea, TextField, Variant, choice};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::preview::{self, Forced};
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, shape, space, stroke};
use crate::{data, focus, ident};

/// The colors the gallery itself draws (UX-064), on the window's canvas.
pub const INKS: &[Ink] = &[
    TITLE,
    COMPONENT_CAPTION,
    STATE_CAPTION,
    SWATCH_NAME,
    ICON,
    REGION_LABEL,
];
const TITLE: Ink = Ink::text(Token::Text, &[Token::Canvas]);
const COMPONENT_CAPTION: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
const STATE_CAPTION: Ink = Ink::text(Token::TextMuted, &[Token::Canvas]);
const SWATCH_NAME: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
const ICON: Ink = Ink::graphic(Token::Text, &[Token::Canvas]);
const REGION_LABEL: Ink = Ink::text(Token::TextMuted, &[Token::Surface]);

/// Everything the gallery's controls change. It lives as long as the gallery is shown, so
/// that typing, toggling and opening overlays behave as they would in the app.
#[derive(Clone, Debug)]
pub struct GalleryState {
    pub text: String,
    pub empty: String,
    pub invalid: String,
    pub search: String,
    pub number: String,
    pub bad_number: String,
    pub area: String,
    pub code: String,
    pub checked: bool,
    pub unchecked: bool,
    pub switch_on: bool,
    pub switch_off: bool,
    pub radio: usize,
    pub segment: usize,
    pub select: usize,
    pub combo: String,
    pub tab: usize,
    pub workspace_tab: usize,
    pub splitter: f32,
    pub dialog: Overlay,
    pub confirmation: Overlay,
    pub peek: Overlay,
    /// Whether the samples that animate (the busy buttons, the spinner and the indeterminate
    /// progress bar) are drawn. The idle-repaint test turns them off to check that nothing
    /// else asks for frames with motion on.
    pub show_animated: bool,
    /// The last thing a control in the gallery reported, shown at the bottom. Tests read it to
    /// see that an action arrived.
    pub last_action: Option<String>,
}

impl Default for GalleryState {
    fn default() -> Self {
        Self {
            text: String::from(data!("orders-prod")),
            empty: String::new(),
            invalid: String::from(data!("orders prod")),
            search: String::from(data!("status")),
            number: String::from(data!("250")),
            bad_number: String::from(data!("2.5k")),
            area: String::from(data!("Nightly export of open orders.")),
            code: String::from(data!("{\n  \"status\": \"open\",\n  \"total\": 42.5\n}")),
            checked: true,
            unchecked: false,
            switch_on: true,
            switch_off: false,
            radio: 0,
            segment: 0,
            select: 1,
            combo: String::from(data!("orders")),
            tab: 0,
            workspace_tab: 0,
            splitter: tokens::text::NUMBER_FIELD_WIDTH,
            dialog: Overlay::default(),
            confirmation: Overlay::default(),
            peek: Overlay::default(),
            show_animated: true,
            last_action: None,
        }
    }
}

/// A part of the gallery, drawn and snapshotted on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Type,
    Color,
    Icons,
    Buttons,
    Fields,
    Choices,
    Chips,
    Tabs,
    Menus,
    Overlays,
    Feedback,
    Layout,
}

impl Section {
    pub const ALL: [Self; 12] = [
        Self::Type,
        Self::Color,
        Self::Icons,
        Self::Buttons,
        Self::Fields,
        Self::Choices,
        Self::Chips,
        Self::Tabs,
        Self::Menus,
        Self::Overlays,
        Self::Feedback,
        Self::Layout,
    ];

    /// The section's title, translated.
    #[must_use]
    pub fn title(self) -> String {
        match self {
            Self::Type => tr!("Type"),
            Self::Color => tr!("Color"),
            Self::Icons => tr!("Icons"),
            Self::Buttons => tr!("Buttons"),
            Self::Fields => tr!("Fields"),
            Self::Choices => tr!("Choices"),
            Self::Chips => tr!("Chips and tags"),
            Self::Tabs => tr!("Tabs"),
            Self::Menus => tr!("Menus and tooltips"),
            Self::Overlays => tr!("Dialogs and overlays"),
            Self::Feedback => tr!("Feedback"),
            Self::Layout => tr!("Layout"),
        }
    }

    /// The section's name in snapshot file names.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Type => ident!("type").as_str(),
            Self::Color => ident!("color").as_str(),
            Self::Icons => ident!("icons").as_str(),
            Self::Buttons => ident!("buttons").as_str(),
            Self::Fields => ident!("fields").as_str(),
            Self::Choices => ident!("choices").as_str(),
            Self::Chips => ident!("chips").as_str(),
            Self::Tabs => ident!("tabs").as_str(),
            Self::Menus => ident!("menus").as_str(),
            Self::Overlays => ident!("overlays").as_str(),
            Self::Feedback => ident!("feedback").as_str(),
            Self::Layout => ident!("layout").as_str(),
        }
    }
}

/// A component as the gallery shows it, for the record of states (UX-080).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Component {
    PrimaryButton,
    SecondaryButton,
    QuietButton,
    DangerButton,
    ToggleButton,
    IconButton,
    TextField,
    SearchField,
    NumberField,
    TextArea,
    CodeField,
    Checkbox,
    Switch,
    RadioGroup,
    Segmented,
    Select,
    ComboBox,
    Chip,
    FilterChip,
    Tabs,
    WorkspaceTab,
    MenuItem,
    Tooltip,
    Dialog,
    Confirmation,
    Peek,
    Toast,
    Banner,
    Progress,
    Spinner,
    EmptyState,
    ErrorPanel,
    SkeletonRows,
    NotificationList,
    Card,
    KeyValueList,
    Breadcrumb,
    Splitter,
}

/// A state of UX-080, and "open" for a control that opens a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum State {
    Rest,
    Hover,
    Pressed,
    Focused,
    Selected,
    Disabled,
    Invalid,
    Busy,
    Open,
}

const BUTTON_STATES: &[State] = &[
    State::Rest,
    State::Hover,
    State::Pressed,
    State::Focused,
    State::Disabled,
    State::Busy,
];
const CONTROL_STATES: &[State] = &[
    State::Rest,
    State::Hover,
    State::Pressed,
    State::Focused,
    State::Disabled,
];

/// The states each component must show in the gallery (UX-080, "as applicable"): what a user
/// can bring it into. Components that only display have their resting state.
pub const REQUIRED: &[(Component, &[State])] = &[
    (Component::PrimaryButton, BUTTON_STATES),
    (Component::SecondaryButton, BUTTON_STATES),
    (Component::QuietButton, BUTTON_STATES),
    (Component::DangerButton, BUTTON_STATES),
    (Component::ToggleButton, &[State::Rest, State::Selected]),
    (
        Component::IconButton,
        &[
            State::Rest,
            State::Hover,
            State::Pressed,
            State::Focused,
            State::Disabled,
            State::Selected,
        ],
    ),
    (
        Component::TextField,
        &[
            State::Rest,
            State::Hover,
            State::Focused,
            State::Disabled,
            State::Invalid,
        ],
    ),
    (
        Component::SearchField,
        &[State::Rest, State::Focused, State::Disabled],
    ),
    (Component::NumberField, &[State::Rest, State::Invalid]),
    (
        Component::TextArea,
        &[State::Rest, State::Invalid, State::Disabled],
    ),
    (Component::CodeField, &[State::Rest, State::Focused]),
    (Component::Checkbox, CONTROL_STATES),
    (Component::Switch, CONTROL_STATES),
    (Component::RadioGroup, &[State::Rest, State::Disabled]),
    (
        Component::Segmented,
        &[
            State::Rest,
            State::Hover,
            State::Pressed,
            State::Focused,
            State::Disabled,
            State::Selected,
        ],
    ),
    (
        Component::Select,
        &[
            State::Rest,
            State::Hover,
            State::Pressed,
            State::Focused,
            State::Disabled,
            State::Open,
        ],
    ),
    (
        Component::ComboBox,
        &[State::Rest, State::Focused, State::Disabled, State::Invalid],
    ),
    (Component::Chip, &[State::Rest]),
    (Component::FilterChip, &[State::Rest]),
    (
        Component::Tabs,
        &[
            State::Rest,
            State::Hover,
            State::Pressed,
            State::Focused,
            State::Selected,
            State::Disabled,
        ],
    ),
    (
        Component::WorkspaceTab,
        &[State::Rest, State::Hover, State::Selected],
    ),
    (
        Component::MenuItem,
        &[State::Rest, State::Hover, State::Disabled],
    ),
    (Component::Tooltip, &[State::Rest]),
    (Component::Dialog, &[State::Rest]),
    (Component::Confirmation, &[State::Rest]),
    (Component::Peek, &[State::Rest]),
    (Component::Toast, &[State::Rest]),
    (Component::Banner, &[State::Rest]),
    (Component::Progress, &[State::Rest, State::Busy]),
    (Component::Spinner, &[State::Busy]),
    (Component::EmptyState, &[State::Rest]),
    (Component::ErrorPanel, &[State::Rest]),
    (Component::SkeletonRows, &[State::Busy]),
    (Component::NotificationList, &[State::Rest]),
    (Component::Card, &[State::Rest]),
    (Component::KeyValueList, &[State::Rest]),
    (Component::Breadcrumb, &[State::Rest]),
    (
        Component::Splitter,
        &[State::Rest, State::Hover, State::Pressed, State::Focused],
    ),
];

fn shown_id() -> Id {
    Id::unique(ident!("firecraft-gallery-shown"))
}

/// The samples the gallery drew in its last frame, as component and state.
#[must_use]
pub fn shown(ctx: &Context) -> Vec<(Component, State)> {
    ctx.data(|data| data.get_temp::<Vec<(Component, State)>>(shown_id()))
        .unwrap_or_default()
}

/// Notes that a sample of `component` in `state` was drawn this frame.
fn note(ui: &Ui, component: Component, state: State) {
    ui.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<(Component, State)>>(shown_id())
            .push((component, state));
    });
}

/// The states a sample can be drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sample {
    Rest,
    Hover,
    Pressed,
    Focused,
    Disabled,
}

impl Sample {
    const INTERACTIVE: [Self; 5] = [
        Self::Rest,
        Self::Hover,
        Self::Pressed,
        Self::Focused,
        Self::Disabled,
    ];

    fn name(self) -> String {
        match self {
            Self::Rest => tr!(context: "component state", "Rest"),
            Self::Hover => tr!(context: "component state", "Hover"),
            Self::Pressed => tr!(context: "component state", "Pressed"),
            Self::Focused => tr!(context: "component state", "Focused"),
            Self::Disabled => tr!(context: "component state", "Disabled"),
        }
    }

    const fn forced(self) -> Forced {
        match self {
            Self::Hover => Forced::Hover,
            Self::Pressed => Forced::Pressed,
            Self::Focused => Forced::Focused,
            Self::Rest | Self::Disabled => Forced::Natural,
        }
    }

    const fn state(self) -> State {
        match self {
            Self::Rest => State::Rest,
            Self::Hover => State::Hover,
            Self::Pressed => State::Pressed,
            Self::Focused => State::Focused,
            Self::Disabled => State::Disabled,
        }
    }

    /// Why the sample is disabled, if it is.
    fn reason(self) -> Option<String> {
        (self == Self::Disabled).then(|| tr!("Connect to a project first"))
    }
}

/// Draws the whole gallery.
pub fn show(ui: &mut Ui, state: &mut GalleryState) {
    ui.ctx()
        .data_mut(|data| data.remove::<Vec<(Component, State)>>(shown_id()));
    ui.vertical(|ui| {
        ui.label(
            RichText::new(tr!("Component gallery"))
                .text_style(Type::Display.style())
                .color(TITLE.color(&palette(ui))),
        );
        for section in Section::ALL {
            ui.add_space(space::XL);
            section_contents(ui, state, section);
        }
        if let Some(action) = &state.last_action {
            ui.label(
                RichText::new(tr!("Last action: {action}", action = action.as_str()))
                    .text_style(Type::Caption.style())
                    .color(COMPONENT_CAPTION.color(&palette(ui))),
            );
        }
    });
    live_overlays(ui, state);
}

/// Draws one section of the gallery, with its title.
pub fn show_section(ui: &mut Ui, state: &mut GalleryState, section: Section) {
    ui.ctx()
        .data_mut(|data| data.remove::<Vec<(Component, State)>>(shown_id()));
    ui.vertical(|ui| section_contents(ui, state, section));
}

fn section_contents(ui: &mut Ui, state: &mut GalleryState, section: Section) {
    ui.label(
        RichText::new(section.title())
            .text_style(Type::Title.style())
            .color(TITLE.color(&palette(ui))),
    );
    ui.add_space(space::S);
    match section {
        Section::Type => type_scale(ui),
        Section::Color => colors(ui),
        Section::Icons => icons(ui),
        Section::Buttons => buttons(ui, state),
        Section::Fields => fields(ui, state),
        Section::Choices => choices(ui, state),
        Section::Chips => chips(ui),
        Section::Tabs => tab_samples(ui, state),
        Section::Menus => menus(ui, state),
        Section::Overlays => overlays(ui, state),
        Section::Feedback => feedback_samples(ui, state),
        Section::Layout => layout_samples(ui, state),
    }
}

fn palette(ui: &Ui) -> Palette {
    *Palette::of(ui.visuals().dark_mode)
}

/// The name of a component above its samples, set apart from the state names below it.
fn component(ui: &mut Ui, text: &str) {
    ui.add_space(space::M);
    ui.label(
        RichText::new(text)
            .text_style(Type::Small.style())
            .family(fonts::bold())
            .color(COMPONENT_CAPTION.color(&palette(ui))),
    );
    ui.add_space(space::XXS);
}

/// The name of a state above one sample.
fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .text_style(Type::Caption.style())
            .color(STATE_CAPTION.color(&palette(ui))),
    );
}

/// A row of samples, wrapping on narrow windows: tops aligned, so samples of different
/// heights line up under their captions, with room between them and between rows.
fn samples_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(
        egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
        |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(space::L, space::L);
            add(ui)
        },
    )
    .inner
}

/// Gives a sample the spacing components are designed for, not the row's.
fn natural_spacing(ui: &mut Ui) {
    ui.spacing_mut().item_spacing = ui.ctx().global_style().spacing.item_spacing;
}

/// Draws one sample with its state's name above it, forcing the state, and notes it.
fn sample(
    ui: &mut Ui,
    of: Component,
    which: Sample,
    add: impl FnOnce(&mut Ui, Option<&str>) -> Response,
) {
    layout::wrap_item(ui, |ui| {
        // Samples of one component share their labels, and with them their ids (see
        // `components`): each sample gets its own id scope.
        ui.push_id((of, which.state()), |ui| {
            natural_spacing(ui);
            caption(ui, &which.name());
            let reason = which.reason();
            let response = preview::with(ui, which.forced(), |ui| add(ui, reason.as_deref()));
            if which == Sample::Focused {
                // The ring of real focus, painted by the same function.
                focus::paint(ui.painter(), response.rect, &palette(ui));
            }
            note(ui, of, which.state());
        });
    });
}

/// Draws a sample in each of `which`, side by side, wrapping on narrow windows.
fn states(
    ui: &mut Ui,
    of: Component,
    which: &[Sample],
    mut add: impl FnMut(&mut Ui, Option<&str>) -> Response,
) {
    samples_row(ui, |ui| {
        for which in which {
            sample(ui, of, *which, &mut add);
        }
    });
}

/// Draws a sample in every interactive state.
fn every_state(ui: &mut Ui, of: Component, add: impl FnMut(&mut Ui, Option<&str>) -> Response) {
    states(ui, of, &Sample::INTERACTIVE, add);
}

/// Draws a named extra sample (busy, selected, invalid) and notes it in `state`.
fn extra(ui: &mut Ui, of: Component, state: State, name: &str, add: impl FnOnce(&mut Ui)) {
    layout::wrap_item(ui, |ui| {
        ui.push_id((of, state, name), |ui| {
            natural_spacing(ui);
            caption(ui, name);
            add(ui);
            note(ui, of, state);
        });
    });
}

fn type_name(kind: Type) -> String {
    match kind {
        Type::Display => tr!(context: "type style", "Display"),
        Type::Title => tr!(context: "type style", "Title"),
        Type::Heading => tr!(context: "type style", "Heading"),
        Type::Body => tr!(context: "type style", "Body"),
        Type::Button => tr!(context: "type style", "Button"),
        Type::Small => tr!(context: "type style", "Small"),
        Type::Caption => tr!(context: "type style", "Caption"),
        Type::Mono => tr!(context: "type style", "Monospace"),
        Type::MonoSmall => tr!(context: "type style", "Monospace small"),
    }
}

fn type_scale(ui: &mut Ui) {
    let text = TITLE.color(&palette(ui));
    for kind in Type::ALL {
        ui.label(
            RichText::new(type_name(kind))
                .text_style(kind.style())
                .color(text),
        );
    }
    component(ui, &tr!("Wrapped text"));
    ui.scope(|ui| {
        ui.set_max_width(tokens::text::MEASURE.min(ui.available_width()));
        ui.label(
            Type::Body
                .wrapped(tr!(
                    "Wrapped text is set with lines 1.5 times its size apart, so a paragraph stays easy to follow from one line to the next."
                ))
                .color(text),
        );
    });
}

fn colors(ui: &mut Ui) {
    let palette = palette(ui);
    samples_row(ui, |ui| {
        // The eight connection colours follow the tokens every screen is built from (CON-112).
        for token in Token::ALL.into_iter().chain(Token::CONNECTION) {
            layout::wrap_item(ui, |ui| {
                ui.set_width(tokens::shape::KEY_COLUMN);
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(tokens::shape::KEY_COLUMN, space::XL),
                    Sense::hover(),
                );
                ui.painter().rect(
                    rect,
                    egui::CornerRadius::same(tokens::radius::ROW),
                    palette.get(token),
                    Stroke::new(stroke::HAIRLINE, palette.border),
                    egui::StrokeKind::Inside,
                );
                ui.label(
                    RichText::new(token.name())
                        .text_style(Type::MonoSmall.style())
                        .color(SWATCH_NAME.color(&palette)),
                );
            });
        }
    });
}

fn icons(ui: &mut Ui) {
    let color = ICON.color(&palette(ui));
    ui.horizontal_wrapped(|ui| {
        for icon in Icon::ALL {
            // A glyph is no name: the gallery shows icons to the eye only.
            crate::a11y::icon_label(ui, icon, tokens::icon::M, color);
        }
    });
}

fn buttons(ui: &mut Ui, state: &GalleryState) {
    let variants = [
        (Variant::Primary, Component::PrimaryButton, tr!("Primary")),
        (
            Variant::Secondary,
            Component::SecondaryButton,
            tr!("Secondary"),
        ),
        (Variant::Quiet, Component::QuietButton, tr!("Quiet")),
        (Variant::Danger, Component::DangerButton, tr!("Danger")),
    ];
    for (variant, of, name) in variants {
        component(ui, &name);
        samples_row(ui, |ui| {
            for which in Sample::INTERACTIVE {
                sample(ui, of, which, |ui, reason| {
                    let icon = if variant == Variant::Danger {
                        Icon::Trash
                    } else {
                        Icon::Plus
                    };
                    let label = if variant == Variant::Danger {
                        tr!("Delete")
                    } else {
                        tr!("Add field")
                    };
                    Button::new(label)
                        .variant(variant)
                        .icon(icon)
                        .disabled_if(reason.map(str::to_owned))
                        .show(ui)
                });
            }
            if state.show_animated {
                extra(
                    ui,
                    of,
                    State::Busy,
                    &tr!(context: "component state", "Busy"),
                    |ui| {
                        Button::new(tr!("Saving"))
                            .variant(variant)
                            .busy(true)
                            .show(ui);
                    },
                );
            }
        });
    }
    component(ui, &tr!("Toggle button"));
    samples_row(ui, |ui| {
        extra(
            ui,
            Component::ToggleButton,
            State::Rest,
            &tr!(context: "component state", "Rest"),
            |ui| {
                Button::new(tr!("Wrap lines")).selected(false).show(ui);
            },
        );
        extra(
            ui,
            Component::ToggleButton,
            State::Selected,
            &tr!(context: "component state", "Selected"),
            |ui| {
                Button::new(tr!("Wrap lines")).selected(true).show(ui);
            },
        );
    });
    component(ui, &tr!("Icon button"));
    samples_row(ui, |ui| {
        for which in Sample::INTERACTIVE {
            sample(ui, Component::IconButton, which, |ui, reason| {
                let button = IconButton::new(Icon::RefreshCw, tr!("Refresh"));
                match reason {
                    Some(reason) => button.disabled(reason).show(ui),
                    None => button.show(ui),
                }
            });
        }
        extra(
            ui,
            Component::IconButton,
            State::Selected,
            &tr!(context: "component state", "Selected"),
            |ui| {
                IconButton::new(Icon::Eye, tr!("Show hidden fields"))
                    .selected(true)
                    .show(ui);
            },
        );
    });
}

fn fields(ui: &mut Ui, state: &mut GalleryState) {
    let width = tokens::text::FIELD_WIDTH.min(ui.available_width());
    component(ui, &tr!("Text field"));
    // A field has no pressed look of its own: pressing it focuses it.
    let field_states = [
        Sample::Rest,
        Sample::Hover,
        Sample::Focused,
        Sample::Disabled,
    ];
    states(ui, Component::TextField, &field_states, |ui, reason| {
        let field = TextField::new(tr!("Connection name"), &mut state.text)
            .hint(tr!("Shown in tabs and the title bar"))
            .width(width);
        match reason {
            Some(reason) => field.disabled(reason).show(ui),
            None => field.show(ui),
        }
    });
    samples_row(ui, |ui| {
        extra(
            ui,
            Component::TextField,
            State::Rest,
            &tr!(context: "component state", "Empty"),
            |ui| {
                TextField::new(tr!("Project ID"), &mut state.empty)
                    .placeholder(tr!("For example, my-project-123"))
                    .width(width)
                    .show(ui);
            },
        );
        extra(
            ui,
            Component::TextField,
            State::Invalid,
            &tr!(context: "component state", "Invalid"),
            |ui| {
                TextField::new(tr!("Connection name"), &mut state.invalid)
                    .error(Some(tr!("Use letters, digits and hyphens only")))
                    .width(width)
                    .show(ui);
            },
        );
    });
    component(ui, &tr!("Search field"));
    states(
        ui,
        Component::SearchField,
        &[Sample::Rest, Sample::Focused, Sample::Disabled],
        |ui, reason| {
            let field = TextField::search(tr!("Search fields"), &mut state.search).width(width);
            match reason {
                Some(reason) => field.disabled(reason).show(ui),
                None => field.show(ui),
            }
        },
    );
    component(ui, &tr!("Number field"));
    samples_row(ui, |ui| {
        extra(
            ui,
            Component::NumberField,
            State::Rest,
            &tr!(context: "component state", "Rest"),
            |ui| {
                TextField::number(tr!("Page size"), &mut state.number)
                    .hint(tr!("Documents per page"))
                    .show(ui);
            },
        );
        extra(
            ui,
            Component::NumberField,
            State::Invalid,
            &tr!(context: "component state", "Invalid"),
            |ui| {
                TextField::number(tr!("Page size"), &mut state.bad_number).show(ui);
            },
        );
    });
    component(ui, &tr!("Text area"));
    samples_row(ui, |ui| {
        let area_width = tokens::text::MEASURE.min(ui.available_width());
        extra(
            ui,
            Component::TextArea,
            State::Rest,
            &tr!(context: "component state", "Rest"),
            |ui| {
                ui.set_width(area_width);
                TextArea::new(tr!("Description"), &mut state.area)
                    .hint(tr!("Optional"))
                    .rows(tokens::text::AREA_ROWS)
                    .show(ui);
            },
        );
        extra(
            ui,
            Component::TextArea,
            State::Invalid,
            &tr!(context: "component state", "Invalid"),
            |ui| {
                ui.set_width(area_width);
                TextArea::new(tr!("Description"), &mut state.area)
                    .error(Some(tr!("Keep it under 200 characters")))
                    .show(ui);
            },
        );
        let reason = Sample::Disabled.reason();
        extra(
            ui,
            Component::TextArea,
            State::Disabled,
            &tr!(context: "component state", "Disabled"),
            |ui| {
                ui.set_width(area_width);
                let area = TextArea::new(tr!("Description"), &mut state.area);
                match reason {
                    Some(reason) => area.disabled(reason).show(ui),
                    None => area.show(ui),
                };
            },
        );
    });
    component(ui, &tr!("Code field"));
    samples_row(ui, |ui| {
        let area_width = tokens::text::MEASURE.min(ui.available_width());
        for which in [Sample::Rest, Sample::Focused] {
            sample(ui, Component::CodeField, which, |ui, _| {
                ui.set_width(area_width);
                TextArea::code(tr!("Document"), &mut state.code).show(ui)
            });
        }
    });
}

fn choices(ui: &mut Ui, state: &mut GalleryState) {
    component(ui, &tr!("Checkbox"));
    every_state(ui, Component::Checkbox, |ui, reason| {
        choice::checkbox(
            ui,
            &mut state.checked,
            &tr!("Include subcollections"),
            false,
            reason,
        )
    });
    samples_row(ui, |ui| {
        extra(
            ui,
            Component::Checkbox,
            State::Rest,
            &tr!(context: "component state", "Off"),
            |ui| {
                choice::checkbox(
                    ui,
                    &mut state.unchecked,
                    &tr!("Include metadata"),
                    false,
                    None,
                );
            },
        );
        extra(
            ui,
            Component::Checkbox,
            State::Rest,
            &tr!(context: "component state", "Mixed"),
            |ui| {
                let mut mixed = false;
                choice::checkbox(ui, &mut mixed, &tr!("Select all"), true, None);
            },
        );
    });
    component(ui, &tr!("Switch"));
    every_state(ui, Component::Switch, |ui, reason| {
        choice::switch(ui, &mut state.switch_on, &tr!("Live updates"), reason)
    });
    samples_row(ui, |ui| {
        for (which, forced) in [
            (tr!(context: "component state", "Off"), Forced::Natural),
            (tr!(context: "component state", "Off, hover"), Forced::Hover),
        ] {
            extra(ui, Component::Switch, State::Rest, &which, |ui| {
                preview::with(ui, forced, |ui| {
                    choice::switch(ui, &mut state.switch_off, &tr!("Show hidden fields"), None)
                });
            });
        }
    });
    let options = vec![tr!("Ascending"), tr!("Descending"), tr!("Unsorted")];
    component(ui, &tr!("Radio group"));
    samples_row(ui, |ui| {
        extra(
            ui,
            Component::RadioGroup,
            State::Rest,
            &tr!(context: "component state", "Rest"),
            |ui| {
                choice::radio_group(ui, &tr!("Sort order"), &mut state.radio, &options, None);
            },
        );
        let reason = Sample::Disabled.reason();
        extra(
            ui,
            Component::RadioGroup,
            State::Disabled,
            &tr!(context: "component state", "Disabled"),
            |ui| {
                choice::radio_group(
                    ui,
                    &tr!("Sort order"),
                    &mut state.radio,
                    &options,
                    reason.as_deref(),
                );
            },
        );
    });
    component(ui, &tr!("Segmented control"));
    let views = vec![tr!("Table"), tr!("Tree"), tr!("JSON")];
    every_state(ui, Component::Segmented, |ui, reason| {
        note(ui, Component::Segmented, State::Selected);
        choice::segmented(ui, &tr!("View"), &mut state.segment, &views, reason)
    });
    component(ui, &tr!("Select"));
    let regions = vec![
        String::from(data!("europe-west1")),
        String::from(data!("us-central1")),
        String::from(data!("asia-east1")),
    ];
    samples_row(ui, |ui| {
        for which in Sample::INTERACTIVE {
            sample(ui, Component::Select, which, |ui, reason| {
                choice::select(ui, &tr!("Region"), &mut state.select, &regions, reason)
            });
        }
        extra(
            ui,
            Component::Select,
            State::Open,
            &tr!(context: "component state", "Open"),
            |ui| {
                choice::select_list_frame(ui, &tr!("Region"), &mut state.select, &regions);
            },
        );
    });
    component(ui, &tr!("Combo box"));
    let collections = vec![
        String::from(data!("orders")),
        String::from(data!("order-items")),
        String::from(data!("customers")),
    ];
    samples_row(ui, |ui| {
        for which in [Sample::Rest, Sample::Focused, Sample::Disabled] {
            sample(ui, Component::ComboBox, which, |ui, reason| {
                choice::combo_box(
                    ui,
                    &tr!("Collection"),
                    &mut state.combo,
                    &collections,
                    None,
                    reason,
                )
            });
        }
        extra(
            ui,
            Component::ComboBox,
            State::Invalid,
            &tr!(context: "component state", "Invalid"),
            |ui| {
                let mut missing = String::from(data!("ordrs"));
                choice::combo_box(
                    ui,
                    &tr!("Collection"),
                    &mut missing,
                    &collections,
                    Some(&tr!("No collection has this name")),
                    None,
                );
            },
        );
    });
}

fn chips(ui: &mut Ui) {
    component(ui, &tr!("Environment tags"));
    ui.horizontal_wrapped(|ui| {
        for environment in Environment::ALL {
            chip::environment_tag(ui, environment);
        }
    });
    component(ui, &tr!("Status chips"));
    ui.horizontal_wrapped(|ui| {
        let statuses = [
            (Status::Danger, tr!("Failed")),
            (Status::Warning, tr!("Partial results")),
            (Status::Success, tr!("Connected")),
            (Status::Info, tr!("Emulator")),
        ];
        for (status, label) in statuses {
            chip::chip(ui, &label, Some(status.icon()), Tone::Status(status));
        }
        chip::chip(ui, &tr!("Read-only"), Some(Icon::Lock), Tone::Neutral);
        chip::chip(ui, data!("string"), None, Tone::Neutral);
    });
    note(ui, Component::Chip, State::Rest);
    component(ui, &tr!("Filter chips"));
    ui.horizontal_wrapped(|ui| {
        chip::filter_chip(ui, data!("status == \"open\""));
        chip::filter_chip(ui, data!("total > 40"));
    });
    note(ui, Component::FilterChip, State::Rest);
}

fn tab_samples(ui: &mut Ui, state: &mut GalleryState) {
    component(ui, &tr!("In-panel tabs"));
    let reason = Sample::Disabled.reason().unwrap_or_default();
    let items = vec![
        TabItem::new(tr!("Data")),
        TabItem::new(tr!("Indexes")),
        TabItem::new(tr!("Rules")).disabled(reason),
    ];
    samples_row(ui, |ui| {
        extra(
            ui,
            Component::Tabs,
            State::Selected,
            &tr!(context: "component state", "Selected, rest and disabled"),
            |ui| {
                tabs::tabs(ui, &tr!("Collection views"), &mut state.tab, &items);
                note(ui, Component::Tabs, State::Rest);
                note(ui, Component::Tabs, State::Disabled);
            },
        );
        for which in [Sample::Hover, Sample::Pressed, Sample::Focused] {
            sample(ui, Component::Tabs, which, |ui, _| {
                // One tab, not selected, in the forced state.
                let mut none = usize::MAX;
                tabs::tabs(
                    ui,
                    &tr!("Collection views"),
                    &mut none,
                    &[TabItem::new(tr!("Indexes"))],
                )
            });
        }
    });
    component(ui, &tr!("Workspace tabs"));
    ui.horizontal_wrapped(|ui| {
        let workspace = [
            (data!("orders"), Some(Environment::Production)),
            (data!("users"), Some(Environment::Staging)),
            (data!("scratch"), None),
        ];
        for (index, (title, environment)) in workspace.into_iter().enumerate() {
            let events = tabs::workspace_tab(ui, title, environment, state.workspace_tab == index);
            if events.activated {
                state.workspace_tab = index;
            }
            if events.closed {
                state.last_action = Some(tr!("Closed {tab}", tab = title));
            }
        }
    });
    note(ui, Component::WorkspaceTab, State::Rest);
    note(ui, Component::WorkspaceTab, State::Selected);
    caption(ui, &tr!(context: "component state", "Hover"));
    preview::with(ui, Forced::Hover, |ui| {
        tabs::workspace_tab(ui, data!("payments"), Some(Environment::Development), false);
    });
    note(ui, Component::WorkspaceTab, State::Hover);
}

/// The shortcuts the sample menu shows. `COMMAND` is Ctrl, or Command on macOS.
const COPY_PATH: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::C);
const RENAME: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F2);
const DELETE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Delete);

/// The items of the sample menu. `hover` draws the first item hovered.
fn menu_items(ui: &mut Ui, hover: bool) -> Option<String> {
    let mut action = None;
    let forced = if hover {
        Forced::Hover
    } else {
        Forced::Natural
    };
    let copy = preview::with(ui, forced, |ui| {
        MenuItem::new(tr!("Copy path"))
            .icon(Icon::Copy)
            .shortcut(COPY_PATH)
            .show(ui)
    });
    if copy.clicked() {
        action = Some(tr!("Copy path"));
    }
    if MenuItem::new(tr!("Rename"))
        .icon(Icon::Pencil)
        .shortcut(RENAME)
        .show(ui)
        .clicked()
    {
        action = Some(tr!("Rename"));
    }
    if MenuItem::new(tr!("Open in new tab")).show(ui).clicked() {
        action = Some(tr!("Open in new tab"));
    }
    MenuItem::new(tr!("Open in new window"))
        .icon(Icon::ExternalLink)
        .disabled(tr!("The web app opens one window"))
        .show(ui);
    ui.separator();
    if MenuItem::new(tr!("Delete"))
        .icon(Icon::Trash)
        .shortcut(DELETE)
        .danger()
        .show(ui)
        .clicked()
    {
        action = Some(tr!("Delete"));
    }
    action
}

fn menus(ui: &mut Ui, state: &mut GalleryState) {
    samples_row(ui, |ui| {
        extra(
            ui,
            Component::MenuItem,
            State::Rest,
            &tr!("Menu: hover, rest and disabled items"),
            |ui| {
                Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_width(shape::MENU_WIDTH.min(ui.available_width()));
                    if let Some(action) = menu_items(ui, true) {
                        state.last_action = Some(action);
                    }
                });
                note(ui, Component::MenuItem, State::Hover);
                note(ui, Component::MenuItem, State::Disabled);
            },
        );
        extra(ui, Component::Tooltip, State::Rest, &tr!("Tooltip"), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(tokens::text::MEASURE.min(ui.available_width()));
                ui.label(tr!("Connect to a project first"));
            });
        });
    });
    ui.horizontal_wrapped(|ui| {
        let opened = menu::menu_button(ui, &tr!("Actions"), Some(Icon::Ellipsis), |ui| {
            menu_items(ui, false)
        });
        let mut chosen = opened.inner.flatten();
        let row = ui.add(
            egui::Button::new(RichText::new(data!("orders/A1b2C3")).text_style(Type::Mono.style()))
                .frame_when_inactive(false),
        );
        crate::describe(&row, &tr!("Right-click or press Shift+F10 for actions"));
        menu::context_menu(ui, &row, |ui| {
            if let Some(action) = menu_items(ui, false) {
                chosen = Some(action);
            }
        });
        if chosen.is_some() {
            state.last_action = chosen;
        }
    });
}

fn sample_confirmation() -> Confirmation {
    Confirmation {
        title: tr!("Delete this document?"),
        message: tr!("The document and its fields are deleted. This cannot be undone."),
        changes: Vec::new(),
        note: None,
        target: Some(String::from(data!("shop-prod / orders/A1b2C3"))),
        environment: Some(Environment::Production),
        confirm: tr!("Delete document"),
        icon: Some(Icon::Trash),
    }
}

fn dialog_body(ui: &mut Ui) {
    ui.label(Type::Body.wrapped(tr!(
        "A dialog holds a task that must be finished or cancelled."
    )));
}

fn dialog_actions(ui: &mut Ui) -> bool {
    let done = Button::primary(tr!("Save")).show(ui).clicked();
    let cancel = Button::new(tr!("Cancel")).show(ui).clicked();
    done || cancel
}

fn overlays(ui: &mut Ui, state: &mut GalleryState) {
    let width = shape::DIALOG_MAX_WIDTH.min(ui.available_width());
    component(ui, &tr!("Dialog"));
    ui.scope(|ui| {
        ui.set_max_width(width);
        overlay::dialog_frame(ui, &tr!("Rename connection"), dialog_body, |ui| {
            Button::primary(tr!("Save")).show(ui);
            Button::new(tr!("Cancel")).show(ui);
        });
    });
    note(ui, Component::Dialog, State::Rest);
    component(ui, &tr!("Confirmation"));
    ui.scope(|ui| {
        ui.set_max_width(width);
        overlay::confirmation_frame(ui, &sample_confirmation(), false);
    });
    note(ui, Component::Confirmation, State::Rest);
    component(ui, &tr!("Peek overlay"));
    ui.scope(|ui| {
        ui.set_max_width(shape::PEEK_MAX_WIDTH.min(ui.available_width()));
        overlay::peek_frame(ui, data!("orders/A1b2C3"), peek_contents);
    });
    note(ui, Component::Peek, State::Rest);
    component(ui, &tr!("Open for real"));
    ui.horizontal_wrapped(|ui| {
        let open_dialog = Button::new(tr!("Open dialog")).show(ui);
        if open_dialog.clicked() {
            state.dialog.open(&open_dialog);
        }
        let open_confirmation = Button::danger(tr!("Open confirmation")).show(ui);
        if open_confirmation.clicked() {
            state.confirmation.open(&open_confirmation);
        }
        let open_peek = Button::new(tr!("Open peek")).icon(Icon::Eye).show(ui);
        if open_peek.clicked() {
            state.peek.open(&open_peek);
        }
    });
}

fn peek_contents(ui: &mut Ui) {
    layout::key_value_list(ui, &sample_fields());
}

fn sample_fields() -> Vec<(String, String)> {
    vec![
        (
            String::from(data!("status")),
            String::from(data!("\"open\"")),
        ),
        (String::from(data!("total")), String::from(data!("42.5"))),
        (
            String::from(data!("customer")),
            String::from(data!("customers/9f8e7d")),
        ),
    ]
}

/// The overlays behind the real triggers, drawn above everything else.
fn live_overlays(ui: &mut Ui, state: &mut GalleryState) {
    let ctx = ui.ctx().clone();
    let finished = overlay::dialog(
        &ctx,
        Id::unique(ident!("gallery-dialog")),
        &tr!("Rename connection"),
        &mut state.dialog,
        dialog_body,
        dialog_actions,
    );
    if finished == Some(true) {
        state.dialog.close(&ctx);
    }
    let answer = overlay::confirmation(
        &ctx,
        Id::unique(ident!("gallery-confirmation")),
        &sample_confirmation(),
        &mut state.confirmation,
    );
    if answer == Answer::Confirmed {
        state.last_action = Some(tr!("Delete document"));
    }
    let events = overlay::peek(
        &ctx,
        Id::unique(ident!("gallery-peek")),
        data!("orders/A1b2C3"),
        &mut state.peek,
        peek_contents,
    );
    if events.open_in_tab {
        state.last_action = Some(tr!("Open in tab"));
    }
}

fn feedback_samples(ui: &mut Ui, state: &mut GalleryState) {
    let width = tokens::text::MEASURE.min(ui.available_width());
    component(ui, &tr!("Toast"));
    samples_row(ui, |ui| {
        layout::wrap_item(ui, |ui| {
            ui.set_max_width(width);
            let events = feedback::toast(ui, Status::Success, &tr!("Document deleted"), true);
            if events.undo {
                state.last_action = Some(tr!("Undo"));
            }
        });
        layout::wrap_item(ui, |ui| {
            ui.set_max_width(width);
            feedback::toast(ui, Status::Danger, &tr!("Export failed"), false);
        });
    });
    note(ui, Component::Toast, State::Rest);
    component(ui, &tr!("Banner"));
    let banners = [
        (
            Status::Warning,
            tr!("You are offline. Changes are kept until you reconnect."),
        ),
        (Status::Info, tr!("This connection is read-only.")),
        (
            Status::Danger,
            tr!("Showing partial results: one shard did not answer."),
        ),
        (Status::Success, tr!("Connected to the emulator.")),
    ];
    for (index, (status, message)) in banners.into_iter().enumerate() {
        let action = (index == 0).then(|| tr!("Retry"));
        if feedback::banner(ui, status, &message, action.as_deref()) {
            state.last_action = Some(tr!("Retry"));
        }
    }
    note(ui, Component::Banner, State::Rest);
    component(ui, &tr!("Progress bar and spinner"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::XL;
        layout::wrap_item(ui, |ui| {
            ui.set_width(tokens::text::FIELD_WIDTH.min(ui.available_width()));
            feedback::progress(
                ui,
                &tr!("Exporting documents"),
                Some(shape::PROGRESS_SEGMENT),
            );
        });
        note(ui, Component::Progress, State::Rest);
        if state.show_animated {
            layout::wrap_item(ui, |ui| {
                ui.set_width(tokens::text::FIELD_WIDTH.min(ui.available_width()));
                feedback::progress(ui, &tr!("Counting documents"), None);
            });
            note(ui, Component::Progress, State::Busy);
            feedback::spinner(ui, &tr!("Loading"));
            note(ui, Component::Spinner, State::Busy);
        }
    });
    component(ui, &tr!("Empty state"));
    if feedback::empty_state(
        ui,
        Icon::Database,
        &tr!("No connections yet"),
        &tr!("A connection holds a project's credentials and environment."),
        &tr!("Add connection"),
    ) {
        state.last_action = Some(tr!("Add connection"));
    }
    note(ui, Component::EmptyState, State::Rest);
    component(ui, &tr!("Error panel"));
    let report = ErrorReport {
        category: tr!("Permission denied"),
        message: tr!("The service account cannot read this collection."),
        next_step: tr!("Grant it the Cloud Datastore Viewer role, then retry."),
        detail: String::from(data!(
            "PERMISSION_DENIED: Missing or insufficient permissions."
        )),
        source: None,
    };
    if feedback::error_panel(ui, &report) {
        state.last_action = Some(tr!("Copy details"));
    }
    note(ui, Component::ErrorPanel, State::Rest);
    component(ui, &tr!("Skeleton rows"));
    feedback::skeleton_rows(ui, tokens::SKELETON_ROWS);
    note(ui, Component::SkeletonRows, State::Busy);
    component(ui, &tr!("Notification list"));
    let notifications = [
        Notification {
            status: Status::Success,
            title: tr!("Export finished"),
            time: String::from(data!("09:41")),
            unread: true,
        },
        Notification {
            status: Status::Danger,
            title: tr!("Import failed"),
            time: String::from(data!("08:12")),
            unread: false,
        },
    ];
    ui.scope(|ui| {
        ui.set_max_width(width);
        if let Some(index) = feedback::notification_list(ui, &tr!("Notifications"), &notifications)
        {
            state.last_action = notifications.get(index).map(|entry| entry.title.clone());
        }
    });
    note(ui, Component::NotificationList, State::Rest);
}

fn layout_samples(ui: &mut Ui, state: &mut GalleryState) {
    component(ui, &tr!("Card and key-value list"));
    ui.scope(|ui| {
        ui.set_max_width(tokens::text::MEASURE.min(ui.available_width()));
        layout::card(ui, Some(&tr!("Fields")), |ui| {
            layout::key_value_list(ui, &sample_fields());
        });
    });
    note(ui, Component::Card, State::Rest);
    note(ui, Component::KeyValueList, State::Rest);
    component(ui, &tr!("Breadcrumb path"));
    let path = vec![
        String::from(data!("shop-prod")),
        String::from(data!("orders")),
        String::from(data!("A1b2C3")),
    ];
    let (clicked, copy) = layout::breadcrumb(ui, &path);
    if let Some(segment) = clicked.and_then(|index| path.get(index)) {
        state.last_action = Some(segment.clone());
    }
    if copy {
        state.last_action = Some(tr!("Copy path"));
    }
    note(ui, Component::Breadcrumb, State::Rest);
    component(ui, &tr!("Splitter"));
    let palette = palette(ui);
    let height = space::XXXL;
    let total = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let max = (total - shape::KEY_COLUMN).max(shape::KEY_COLUMN);
        region(
            ui,
            &tr!("Tree"),
            Vec2::new(state.splitter, height),
            &palette,
        );
        layout::splitter(
            ui,
            &tr!("Resize the tree"),
            Split::Horizontal,
            &mut state.splitter,
            shape::KEY_COLUMN * shape::HALF..=max,
            height,
        );
        let rest = ui.available_width();
        region(ui, &tr!("Inspector"), Vec2::new(rest, height), &palette);
    });
    note(ui, Component::Splitter, State::Rest);
    samples_row(ui, |ui| {
        for which in [Sample::Hover, Sample::Pressed, Sample::Focused] {
            sample(ui, Component::Splitter, which, |ui, _| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    // As tall as the largest target, so the sample's grab area is too, and
                    // wide enough for the regions' names.
                    let size = Vec2::new(shape::KEY_COLUMN, space::XXXL);
                    region(ui, &tr!("Tree"), size, &palette);
                    let mut position = space::XXXL;
                    let response = layout::splitter(
                        ui,
                        &tr!("Resize the tree"),
                        Split::Horizontal,
                        &mut position,
                        space::XXXL..=space::XXXL,
                        space::XXXL,
                    );
                    region(ui, &tr!("Inspector"), size, &palette);
                    response
                })
                .inner
            });
        }
    });
}

fn region(ui: &mut Ui, name: &str, size: Vec2, palette: &Palette) {
    // Exactly `size`, frame included: anything wider would widen the gallery a little more on
    // every frame.
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect,
        egui::CornerRadius::ZERO,
        palette.surface,
        Stroke::new(stroke::HAIRLINE, palette.border),
        egui::StrokeKind::Inside,
    );
    ui.put(
        rect.shrink(space::S),
        egui::Label::new(
            RichText::new(name)
                .text_style(Type::Caption.style())
                .color(REGION_LABEL.color(palette)),
        ),
    );
}
