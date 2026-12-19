//! The component gallery (UX-082): every component of spec 006, section 7, in every state that
//! applies to it (UX-080).
//!
//! [`show`] draws the whole gallery in the theme, density and scale already applied to the
//! context, at whatever width the `Ui` offers. The interface tests mount it at each snapshot
//! width in both themes and both densities; the documentation takes its screenshots from the
//! same images.
//!
//! Hovered and pressed samples are drawn with the state forced (see [`crate::preview`]), and
//! focused samples with the focus ring painted, so that one still image holds every state. Each
//! overlay appears twice: drawn in place, so the snapshot shows it, and behind a real trigger,
//! so the keyboard test can open it and leave it with Escape.

use egui::{Frame, Id, Response, RichText, Sense, Stroke, Ui, Vec2};
use firecraft_i18n::tr;

use crate::components::chip::{self, Environment, Status, Tone};
use crate::components::feedback::{self, ErrorReport, Notification};
use crate::components::layout::{self, Split};
use crate::components::overlay::{self, Answer, Confirmation};
use crate::components::{Button, IconButton, TextArea, TextField, Variant, choice, menu, tabs};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::preview::{self, Forced};
use crate::tokens::{self, color::Palette, color::Token, shape, space, stroke};
use crate::{data, focus, key};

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
    pub dialog_open: bool,
    pub confirmation_open: bool,
    pub peek_open: bool,
    /// The control that opened the overlay now open, which gets the focus back.
    pub opener: Option<Id>,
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
            dialog_open: false,
            confirmation_open: false,
            peek_open: false,
            opener: None,
            last_action: None,
        }
    }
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
            Self::Rest | Self::Focused | Self::Disabled => Forced::Natural,
        }
    }

    /// Why the sample is disabled, if it is.
    fn reason(self) -> Option<String> {
        (self == Self::Disabled).then(|| tr!("Connect to a project first"))
    }
}

/// Draws the whole gallery.
pub fn show(ui: &mut Ui, state: &mut GalleryState) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(tr!("Component gallery"))
                .text_style(Type::Display.style())
                .color(palette(ui).text),
        );
        section(ui, &tr!("Type"), type_scale);
        section(ui, &tr!("Color"), colors);
        section(ui, &tr!("Icons"), icons);
        section(ui, &tr!("Buttons"), buttons);
        section(ui, &tr!("Fields"), |ui| fields(ui, state));
        section(ui, &tr!("Choices"), |ui| choices(ui, state));
        section(ui, &tr!("Chips and tags"), chips);
        section(ui, &tr!("Tabs"), |ui| tab_samples(ui, state));
        section(ui, &tr!("Menus and tooltips"), |ui| menus(ui, state));
        section(ui, &tr!("Dialogs and overlays"), |ui| overlays(ui, state));
        section(ui, &tr!("Feedback"), |ui| feedback_samples(ui, state));
        section(ui, &tr!("Layout"), |ui| layout_samples(ui, state));
        if let Some(action) = &state.last_action {
            ui.label(
                RichText::new(tr!("Last action: {action}", action = action.as_str()))
                    .text_style(Type::Caption.style())
                    .color(palette(ui).text_secondary),
            );
        }
    });
    live_overlays(ui, state);
}

fn palette(ui: &Ui) -> Palette {
    *Palette::of(ui.visuals().dark_mode)
}

fn section(ui: &mut Ui, title: &str, contents: impl FnOnce(&mut Ui)) {
    ui.add_space(space::XL);
    ui.label(
        RichText::new(title)
            .text_style(Type::Title.style())
            .color(palette(ui).text),
    );
    ui.add_space(space::S);
    contents(ui);
}

fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .text_style(Type::Caption.style())
            .color(palette(ui).text_muted),
    );
}

/// Draws one sample with its state's name above it, forcing the state.
fn sample(ui: &mut Ui, which: Sample, add: impl FnOnce(&mut Ui, Option<&str>) -> Response) {
    layout::wrap_item(ui, |ui| {
        caption(ui, &which.name());
        let reason = which.reason();
        let response = preview::with(ui, which.forced(), |ui| add(ui, reason.as_deref()));
        if which == Sample::Focused {
            focus::paint(ui.painter(), response.rect, &palette(ui));
        }
    });
}

/// Draws a sample in every interactive state, side by side, wrapping on narrow windows.
fn every_state(ui: &mut Ui, mut add: impl FnMut(&mut Ui, Option<&str>) -> Response) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        for which in Sample::INTERACTIVE {
            sample(ui, which, &mut add);
        }
    });
}

/// Draws a labelled extra sample (busy, selected, invalid) next to the state samples.
fn extra(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> Response) {
    layout::wrap_item(ui, |ui| {
        caption(ui, name);
        add(ui);
    });
}

fn type_name(kind: Type) -> String {
    match kind {
        Type::Display => tr!(context: "type style", "Display"),
        Type::Title => tr!(context: "type style", "Title"),
        Type::Heading => tr!(context: "type style", "Heading"),
        Type::Body => tr!(context: "type style", "Body"),
        Type::Small => tr!(context: "type style", "Small"),
        Type::Caption => tr!(context: "type style", "Caption"),
        Type::Mono => tr!(context: "type style", "Monospace"),
        Type::MonoSmall => tr!(context: "type style", "Monospace small"),
    }
}

fn type_scale(ui: &mut Ui) {
    let text = palette(ui).text;
    for kind in Type::ALL {
        ui.label(
            RichText::new(type_name(kind))
                .text_style(kind.style())
                .color(text),
        );
    }
}

fn colors(ui: &mut Ui) {
    let palette = palette(ui);
    ui.horizontal_wrapped(|ui| {
        for token in Token::ALL {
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
                        .color(palette.text_secondary),
                );
            });
        }
    });
}

fn icons(ui: &mut Ui) {
    let color = palette(ui).text;
    ui.horizontal_wrapped(|ui| {
        for icon in Icon::ALL {
            let response = ui.label(icon.text(tokens::icon::M, color));
            // A glyph is no name: the gallery shows icons to the eye only.
            crate::a11y::node(&response, |node| node.set_hidden());
        }
    });
}

fn buttons(ui: &mut Ui) {
    let variants = [
        (Variant::Primary, tr!("Primary")),
        (Variant::Secondary, tr!("Secondary")),
        (Variant::Quiet, tr!("Quiet")),
        (Variant::Danger, tr!("Danger")),
    ];
    for (variant, name) in variants {
        caption(ui, &name);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::L;
            for which in Sample::INTERACTIVE {
                sample(ui, which, |ui, reason| {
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
            extra(ui, &tr!(context: "component state", "Busy"), |ui| {
                Button::new(tr!("Saving"))
                    .variant(variant)
                    .busy(true)
                    .show(ui)
            });
        });
    }
    caption(ui, &tr!("Toggle button"));
    ui.horizontal_wrapped(|ui| {
        extra(ui, &tr!(context: "component state", "Rest"), |ui| {
            Button::new(tr!("Wrap lines")).selected(false).show(ui)
        });
        extra(ui, &tr!(context: "component state", "Selected"), |ui| {
            Button::new(tr!("Wrap lines")).selected(true).show(ui)
        });
    });
    caption(ui, &tr!("Icon button"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        for which in Sample::INTERACTIVE {
            sample(ui, which, |ui, reason| {
                let button = IconButton::new(Icon::RefreshCw, tr!("Refresh"));
                match reason {
                    Some(reason) => button.disabled(reason).show(ui),
                    None => button.show(ui),
                }
            });
        }
        extra(ui, &tr!(context: "component state", "Selected"), |ui| {
            IconButton::new(Icon::Eye, tr!("Show hidden fields"))
                .selected(true)
                .show(ui)
        });
    });
}

fn fields(ui: &mut Ui, state: &mut GalleryState) {
    let width = tokens::text::FIELD_WIDTH.min(ui.available_width());
    caption(ui, &tr!("Text field"));
    every_state(ui, |ui, reason| {
        let field = TextField::new(tr!("Connection name"), &mut state.text)
            .hint(tr!("Shown in tabs and the title bar"))
            .width(width);
        match reason {
            Some(reason) => field.disabled(reason).show(ui),
            None => field.show(ui),
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        extra(ui, &tr!(context: "component state", "Empty"), |ui| {
            TextField::new(tr!("Project ID"), &mut state.empty)
                .placeholder(tr!("For example, my-project-123"))
                .width(width)
                .show(ui)
        });
        extra(ui, &tr!(context: "component state", "Invalid"), |ui| {
            TextField::new(tr!("Connection name"), &mut state.invalid)
                .error(Some(tr!("Use letters, digits and hyphens only")))
                .width(width)
                .show(ui)
        });
    });
    caption(ui, &tr!("Search field"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        extra(ui, &tr!(context: "component state", "Rest"), |ui| {
            TextField::search(tr!("Search fields"), &mut state.search)
                .width(width)
                .show(ui)
        });
    });
    caption(ui, &tr!("Number field"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        extra(ui, &tr!(context: "component state", "Rest"), |ui| {
            TextField::number(tr!("Page size"), &mut state.number)
                .hint(tr!("Documents per page"))
                .show(ui)
        });
        extra(ui, &tr!(context: "component state", "Invalid"), |ui| {
            TextField::number(tr!("Page size"), &mut state.bad_number).show(ui)
        });
    });
    caption(ui, &tr!("Text area"));
    TextArea::new(tr!("Description"), &mut state.area)
        .hint(tr!("Optional"))
        .show(ui);
    caption(ui, &tr!("Code field"));
    TextArea::code(tr!("Document"), &mut state.code).show(ui);
}

fn choices(ui: &mut Ui, state: &mut GalleryState) {
    caption(ui, &tr!("Checkbox"));
    every_state(ui, |ui, reason| {
        choice::checkbox(
            ui,
            &mut state.checked,
            &tr!("Include subcollections"),
            false,
            reason,
        )
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        extra(ui, &tr!(context: "component state", "Off"), |ui| {
            choice::checkbox(
                ui,
                &mut state.unchecked,
                &tr!("Include metadata"),
                false,
                None,
            )
        });
        extra(ui, &tr!(context: "component state", "Mixed"), |ui| {
            let mut mixed = false;
            choice::checkbox(ui, &mut mixed, &tr!("Select all"), true, None)
        });
    });
    caption(ui, &tr!("Switch"));
    every_state(ui, |ui, reason| {
        choice::switch(ui, &mut state.switch_on, &tr!("Live updates"), reason)
    });
    ui.horizontal_wrapped(|ui| {
        extra(ui, &tr!(context: "component state", "Off"), |ui| {
            choice::switch(ui, &mut state.switch_off, &tr!("Show hidden fields"), None)
        });
    });
    let options = vec![tr!("Ascending"), tr!("Descending"), tr!("Unsorted")];
    caption(ui, &tr!("Radio group"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        extra(ui, &tr!(context: "component state", "Rest"), |ui| {
            choice::radio_group(ui, &tr!("Sort order"), &mut state.radio, &options, None)
        });
        let reason = Sample::Disabled.reason();
        extra(ui, &tr!(context: "component state", "Disabled"), |ui| {
            choice::radio_group(
                ui,
                &tr!("Sort order"),
                &mut state.radio,
                &options,
                reason.as_deref(),
            )
        });
    });
    caption(ui, &tr!("Segmented control"));
    let views = vec![tr!("Table"), tr!("Tree"), tr!("JSON")];
    choice::segmented(ui, &tr!("View"), &mut state.segment, &views);
    caption(ui, &tr!("Select"));
    let regions = vec![
        String::from(data!("europe-west1")),
        String::from(data!("us-central1")),
        String::from(data!("asia-east1")),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
        let mut index = 0_usize;
        for which in [Sample::Rest, Sample::Focused, Sample::Disabled] {
            index = index.saturating_add(1);
            sample(ui, which, |ui, reason| {
                choice::select(
                    ui,
                    (key!("region"), index),
                    &tr!("Region"),
                    &mut state.select,
                    &regions,
                    reason,
                )
            });
        }
    });
    caption(ui, &tr!("Combo box"));
    let collections = vec![
        String::from(data!("orders")),
        String::from(data!("order-items")),
        String::from(data!("customers")),
    ];
    choice::combo_box(ui, &tr!("Collection"), &mut state.combo, &collections);
}

fn chips(ui: &mut Ui) {
    caption(ui, &tr!("Environment tags"));
    ui.horizontal_wrapped(|ui| {
        for environment in Environment::ALL {
            chip::environment_tag(ui, environment);
        }
    });
    caption(ui, &tr!("Status chips"));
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
    caption(ui, &tr!("Filter chips"));
    ui.horizontal_wrapped(|ui| {
        chip::filter_chip(ui, data!("status == \"open\""));
        chip::filter_chip(ui, data!("total > 40"));
    });
}

fn tab_samples(ui: &mut Ui, state: &mut GalleryState) {
    caption(ui, &tr!("In-panel tabs"));
    let titles = vec![tr!("Data"), tr!("Indexes"), tr!("Rules")];
    tabs::tabs(ui, &tr!("Collection views"), &mut state.tab, &titles);
    caption(ui, &tr!("Workspace tabs"));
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
    caption(ui, &tr!(context: "component state", "Hover"));
    preview::with(ui, Forced::Hover, |ui| {
        tabs::workspace_tab(ui, data!("payments"), Some(Environment::Development), false);
    });
}

fn menu_items(ui: &mut Ui) -> Option<String> {
    let mut action = None;
    if menu::menu_item(
        ui,
        Some(Icon::Copy),
        &tr!("Copy path"),
        Some(data!("Ctrl+Shift+C")),
    )
    .clicked()
    {
        action = Some(tr!("Copy path"));
    }
    if menu::menu_item(ui, Some(Icon::Pencil), &tr!("Rename"), Some(data!("F2"))).clicked() {
        action = Some(tr!("Rename"));
    }
    if menu::menu_item(ui, None, &tr!("Open in new tab"), None).clicked() {
        action = Some(tr!("Open in new tab"));
    }
    ui.separator();
    if menu::danger_item(ui, Icon::Trash, &tr!("Delete"), Some(data!("Del"))).clicked() {
        action = Some(tr!("Delete"));
    }
    action
}

fn menus(ui: &mut Ui, state: &mut GalleryState) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::XL;
        extra(ui, &tr!("Menu"), |ui| {
            Frame::menu(ui.style())
                .show(ui, |ui| {
                    ui.set_width(shape::MENU_WIDTH.min(ui.available_width()));
                    if let Some(action) = menu_items(ui) {
                        state.last_action = Some(action);
                    }
                })
                .response
        });
        extra(ui, &tr!("Tooltip"), |ui| {
            Frame::popup(ui.style())
                .show(ui, |ui| {
                    ui.set_max_width(tokens::text::MEASURE.min(ui.available_width()));
                    ui.label(tr!("Connect to a project first"));
                })
                .response
        });
    });
    ui.horizontal_wrapped(|ui| {
        let mut chosen = None;
        menu::menu_button(ui, &tr!("Actions"), Some(Icon::Ellipsis), |ui| {
            chosen = menu_items(ui);
        });
        let row = ui.add(
            egui::Button::new(RichText::new(data!("orders/A1b2C3")).text_style(Type::Mono.style()))
                .frame_when_inactive(false),
        );
        crate::describe(&row, &tr!("Right-click or press Shift+F10 for actions"));
        menu::context_menu(ui, &row, |ui| {
            chosen = menu_items(ui);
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
        target: String::from(data!("shop-prod / orders/A1b2C3")),
        environment: Some(Environment::Production),
        confirm: tr!("Delete document"),
    }
}

fn dialog_body(ui: &mut Ui) {
    ui.label(tr!(
        "A dialog holds a task that must be finished or cancelled."
    ));
}

fn dialog_actions(ui: &mut Ui) -> bool {
    let done = Button::primary(tr!("Save")).show(ui).clicked();
    let cancel = Button::new(tr!("Cancel")).show(ui).clicked();
    done || cancel
}

fn overlays(ui: &mut Ui, state: &mut GalleryState) {
    let width = shape::DIALOG_MAX_WIDTH.min(ui.available_width());
    caption(ui, &tr!("Dialog"));
    ui.scope(|ui| {
        ui.set_max_width(width);
        overlay::dialog_frame(ui, &tr!("Rename connection"), dialog_body, |ui| {
            Button::primary(tr!("Save")).show(ui);
            Button::new(tr!("Cancel")).show(ui);
        });
    });
    caption(ui, &tr!("Confirmation"));
    ui.scope(|ui| {
        ui.set_max_width(width);
        overlay::confirmation_frame(ui, &sample_confirmation(), false);
    });
    caption(ui, &tr!("Peek overlay"));
    ui.scope(|ui| {
        ui.set_max_width(shape::PEEK_MAX_WIDTH.min(ui.available_width()));
        overlay::peek_frame(ui, data!("orders/A1b2C3"), peek_contents);
    });
    caption(ui, &tr!("Open for real"));
    ui.horizontal_wrapped(|ui| {
        let open_dialog = Button::new(tr!("Open dialog")).show(ui);
        if open_dialog.clicked() {
            state.dialog_open = true;
            state.opener = overlay::opener(&open_dialog);
        }
        let open_confirmation = Button::danger(tr!("Open confirmation")).show(ui);
        if open_confirmation.clicked() {
            state.confirmation_open = true;
            state.opener = overlay::opener(&open_confirmation);
        }
        let open_peek = Button::new(tr!("Open peek")).icon(Icon::Eye).show(ui);
        if open_peek.clicked() {
            state.peek_open = true;
            state.opener = overlay::opener(&open_peek);
        }
    });
}

fn peek_contents(ui: &mut Ui) {
    layout::key_value_list(ui, key!("peek-fields"), &sample_fields());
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
        Id::unique(key!("gallery-dialog")),
        &tr!("Rename connection"),
        &mut state.dialog_open,
        state.opener,
        dialog_body,
        dialog_actions,
    );
    if finished == Some(true) {
        overlay::close(&ctx, &mut state.dialog_open, state.opener);
    }
    let answer = overlay::confirmation(
        &ctx,
        Id::unique(key!("gallery-confirmation")),
        &sample_confirmation(),
        &mut state.confirmation_open,
        state.opener,
    );
    if answer == Answer::Confirmed {
        state.last_action = Some(tr!("Delete document"));
    }
    let events = overlay::peek(
        &ctx,
        Id::unique(key!("gallery-peek")),
        data!("orders/A1b2C3"),
        &mut state.peek_open,
        state.opener,
        peek_contents,
    );
    if events.open_in_tab {
        state.last_action = Some(tr!("Open in tab"));
    }
}

fn feedback_samples(ui: &mut Ui, state: &mut GalleryState) {
    let width = tokens::text::MEASURE.min(ui.available_width());
    caption(ui, &tr!("Toast"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::L;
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
    caption(ui, &tr!("Banner"));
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
    caption(ui, &tr!("Progress bar and spinner"));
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
        layout::wrap_item(ui, |ui| {
            ui.set_width(tokens::text::FIELD_WIDTH.min(ui.available_width()));
            feedback::progress(ui, &tr!("Counting documents"), None);
        });
        feedback::spinner(ui, &tr!("Loading"));
    });
    caption(ui, &tr!("Empty state"));
    if feedback::empty_state(
        ui,
        Icon::Database,
        &tr!("No connections yet"),
        &tr!("A connection holds a project's credentials and environment."),
        &tr!("Add connection"),
    ) {
        state.last_action = Some(tr!("Add connection"));
    }
    caption(ui, &tr!("Error panel"));
    let report = ErrorReport {
        category: tr!("Permission denied"),
        message: tr!("The service account cannot read this collection."),
        next_step: tr!("Grant it the Cloud Datastore Viewer role, then retry."),
        detail: String::from(data!(
            "PERMISSION_DENIED: Missing or insufficient permissions."
        )),
    };
    if feedback::error_panel(ui, &report) {
        state.last_action = Some(tr!("Copy details"));
    }
    caption(ui, &tr!("Skeleton rows"));
    feedback::skeleton_rows(ui, tokens::SKELETON_ROWS);
    caption(ui, &tr!("Notification list"));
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
}

fn layout_samples(ui: &mut Ui, state: &mut GalleryState) {
    caption(ui, &tr!("Card and key-value list"));
    ui.scope(|ui| {
        ui.set_max_width(tokens::text::MEASURE.min(ui.available_width()));
        layout::card(ui, Some(&tr!("Fields")), |ui| {
            layout::key_value_list(ui, key!("card-fields"), &sample_fields());
        });
    });
    caption(ui, &tr!("Breadcrumb path"));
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
    caption(ui, &tr!("Splitter"));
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
            Id::unique(key!("gallery-splitter")),
            &tr!("Resize the tree"),
            Split::Horizontal,
            &mut state.splitter,
            shape::KEY_COLUMN * shape::HALF..=max,
            height,
        );
        let rest = ui.available_width();
        region(ui, &tr!("Inspector"), Vec2::new(rest, height), &palette);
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
                .color(palette.text_muted),
        ),
    );
}
