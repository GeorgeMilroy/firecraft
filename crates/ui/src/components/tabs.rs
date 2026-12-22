//! Tabs (spec 006: "Tabs: workspace tabs and in-panel tabs").
//!
//! In-panel tabs form a named tab list whose tabs have the `Tab` role and a selected state.
//! The selected tab is marked by its accent text and an underline as well as by its fill, so
//! the selection is not carried by color alone (UX-123). A tab that is unavailable says why
//! (UX-083).
//!
//! A workspace tab adds its connection's environment (a stripe down its left edge, an icon,
//! and the name in its accessible description, UX-004) and a close button named after the tab.
//! The two highlight as one under the pointer. The workspace (`crate::app::workspace`) draws its
//! tab bars, splits and dragging with these tabs; a tab there also shows its type's icon, a pin
//! mark when pinned, and a dot when it holds unsaved changes ([`TabMarks`]).

use egui::accesskit::Role;
use egui::{
    CornerRadius, Rect, Response, RichText, Shape, Stroke, Ui, UiBuilder, Vec2, WidgetInfo,
};

use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::components::IconButton;
use crate::components::chip::Environment;
use crate::icons::{Icon, IconText as _};
use crate::tokens::color::{self, Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, radius, stroke};
use firecraft_i18n::tr;

/// The colors tabs draw (UX-064). The environment's icon and stripe use the status inks of
/// [`crate::components::Status::ink`].
pub const INKS: &[Ink] = &[TITLE, SELECTED, UNDERLINE, MARK];
const GROUND: &[Token] = &[Token::Canvas, Token::Surface, Token::Hover];
const TITLE: Ink = Ink::text(Token::Text, GROUND);
/// A tab's type icon, pin mark and unsaved-changes dot.
const MARK: Ink = Ink::graphic(Token::TextSecondary, GROUND);
const SELECTED: Ink = Ink::text(Token::Accent, GROUND);
const UNDERLINE: Ink = Ink::graphic(Token::Accent, GROUND);

/// One in-panel tab: its title, and why it is unavailable if it is.
#[derive(Clone, Debug)]
pub struct TabItem {
    pub title: String,
    pub disabled: Option<String>,
}

impl TabItem {
    /// An available tab. `title` is translated text.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            disabled: None,
        }
    }

    /// Makes the tab unavailable and says why. `reason` is translated text.
    #[must_use]
    pub fn disabled(mut self, reason: impl Into<String>) -> Self {
        self.disabled = Some(reason.into());
        self
    }
}

/// A row of in-panel tabs. `label` names the tab list for assistive technology.
pub fn tabs(ui: &mut Ui, label: &str, selected: &mut usize, items: &[TabItem]) -> Response {
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::TabList)
            .accessibility_label(label),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                for (index, item) in items.iter().enumerate() {
                    let response = tab(
                        ui,
                        &item.title,
                        *selected == index,
                        None,
                        item.disabled.as_deref(),
                    );
                    if response.clicked() {
                        *selected = index;
                    }
                }
            });
        },
    )
    .response
}

/// What a workspace tab shows besides its title and environment (UX-021, UX-306, UX-365).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabMarks {
    /// The icon of its type.
    pub kind: Option<Icon>,
    /// It is pinned: a pin mark, and no close button.
    pub pinned: bool,
    /// It holds an edit that is not saved: a dot.
    pub unsaved: bool,
    /// Its whole accessible description, in place of its environment's name.
    pub description: Option<String>,
    /// It can be dragged to another place.
    pub draggable: bool,
}

/// One tab: its title, underlined when selected.
fn tab(
    ui: &mut Ui,
    title: &str,
    selected: bool,
    environment: Option<Environment>,
    disabled: Option<&str>,
) -> Response {
    tab_with(
        ui,
        title,
        selected,
        environment,
        disabled,
        &TabMarks::default(),
    )
}

/// One tab, with its marks.
fn tab_with(
    ui: &mut Ui,
    title: &str,
    selected: bool,
    environment: Option<Environment>,
    disabled: Option<&str>,
    marks: &TabMarks,
) -> Response {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut text = RichText::new(title);
    if selected {
        text = text.color(SELECTED.color(&palette));
    } else if disabled.is_none() {
        text = text.color(TITLE.color(&palette));
    }
    let marked = marks.kind.is_some() || marks.pinned || marks.unsaved;
    let response = crate::components::styled(ui, |ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_stroke = Stroke::NONE;
        widgets.hovered.bg_stroke = Stroke::NONE;
        widgets.active.bg_stroke = Stroke::NONE;
        crate::preview::settle(ui);
        let mark = MARK.color(&palette);
        let mut atoms = Vec::<egui::Atom<'_>>::new();
        if let Some(environment) = environment {
            let color = environment.status().color(&palette);
            atoms.push(environment.icon().text(tokens::icon::XS, color).into());
        }
        if let Some(kind) = marks.kind {
            atoms.push(kind.text(tokens::icon::XS, mark).into());
        }
        // The title is what gets shorter when it is long; its accessible name stays whole.
        atoms.push(egui::AtomExt::atom_shrink(text, marked));
        if marks.pinned {
            atoms.push(Icon::Pin.text(tokens::icon::XS, mark).into());
        }
        if marks.unsaved {
            atoms.push(Icon::Dot.text(tokens::icon::S, mark).into());
        }
        let mut button = egui::Button::new(egui::Atoms::from(atoms))
            .frame_when_inactive(crate::preview::forced(ui) != crate::preview::Forced::Natural)
            .min_size(Vec2::new(look.min_target(), look.control_height()));
        if marked {
            button = button.truncate();
        }
        if marks.draggable {
            button = button.sense(egui::Sense::click_and_drag());
        }
        if marked {
            ui.scope(|ui| {
                ui.set_max_width(tokens::workspace::TAB_TITLE_MAX);
                ui.add_enabled(disabled.is_none(), button)
            })
            .inner
        } else {
            ui.add_enabled(disabled.is_none(), button)
        }
    });
    let name = title.to_owned();
    let enabled = disabled.is_none();
    response.widget_info(|| WidgetInfo::selected(Role::Tab, enabled, selected, &name));
    a11y::node(&response, |node| {
        // The name is the title alone: egui would include the icons' glyphs.
        node.set_label(name.as_str());
        node.set_selected(selected);
    });
    let rect = response.rect;
    if selected {
        let y = rect.bottom() - stroke::MARK * tokens::shape::HALF;
        ui.painter().hline(
            rect.x_range(),
            y,
            Stroke::new(stroke::MARK, UNDERLINE.color(&palette)),
        );
    }
    let response = match environment {
        // The environment is said by its stripe and icon, by the tooltip on hover and focus,
        // and to assistive technology in the tab's description (UX-004).
        Some(environment) => {
            let name = environment.name();
            a11y::describe(&response, marks.description.as_deref().unwrap_or(&name));
            // A tab's context menu takes the place of its tooltip: they share the tab's popup.
            if menu_asked(ui, &response) {
                response
            } else {
                a11y::tooltip(response, &name)
            }
        }
        None => {
            if let Some(description) = &marks.description {
                a11y::describe(&response, description);
            }
            response
        }
    };
    match disabled {
        Some(reason) => a11y::explain_disabled(ui, &response, reason),
        None => response,
    }
}

/// What the user did to a workspace tab this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabEvents {
    pub activated: bool,
    pub closed: bool,
}

/// A workspace tab: title, environment of its connection, and a close button.
pub fn workspace_tab(
    ui: &mut Ui,
    title: &str,
    environment: Option<Environment>,
    active: bool,
) -> TabEvents {
    let palette = *Palette::of(ui.visuals().dark_mode);
    // A tab is a group of two controls; it goes on a new row as a whole.
    crate::components::layout::wrap_item(ui, |ui| {
        // The background is painted behind both controls once their extent is known, so the
        // tab and its close button highlight as one.
        let background = ui.painter().add(Shape::Noop);
        let inner = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            crate::components::styled(ui, |ui| {
                // The group draws the hover; the controls inside it draw none of their own.
                let widgets = &mut ui.visuals_mut().widgets;
                for state in [&mut widgets.hovered, &mut widgets.active] {
                    state.weak_bg_fill = color::CLEAR;
                    state.bg_fill = color::CLEAR;
                }
                let tab = tab(ui, title, active, environment, None);
                let close = IconButton::new(Icon::X, tr!("Close {tab}", tab = title)).show(ui);
                let hovered = tab.hovered()
                    || close.hovered()
                    || crate::preview::forced(ui) != crate::preview::Forced::Natural;
                (tab.clicked(), close.clicked(), hovered)
            })
        });
        let (activated, closed, hovered) = inner.inner;
        let rect = inner.response.rect;
        let mut shapes = Vec::new();
        if hovered {
            shapes.push(Shape::rect_filled(
                rect,
                CornerRadius::same(radius::CONTROL),
                palette.hover,
            ));
        }
        if let Some(environment) = environment {
            let stripe = Rect::from_min_max(
                rect.min,
                egui::pos2(rect.left() + stroke::STRIPE, rect.bottom()),
            );
            shapes.push(Shape::rect_filled(
                stripe,
                CornerRadius {
                    nw: radius::CONTROL,
                    sw: radius::CONTROL,
                    ne: 0,
                    se: 0,
                },
                environment.status().color(&palette),
            ));
        }
        ui.painter().set(background, Shape::Vec(shapes));
        TabEvents { activated, closed }
    })
}

/// What the user did to a workspace tab with marks this frame, and the tab itself, which its
/// context menu opens from and which is dragged.
#[derive(Debug)]
pub struct MarkedTab {
    pub activated: bool,
    pub closed: bool,
    /// The tab, without its close button.
    pub tab: Response,
    /// The tab and its close button together.
    pub rect: Rect,
}

/// A workspace tab of the workspace's tab bar: title, environment of its connection, its marks
/// (type, pin, unsaved changes) and, unless it is pinned, a close button named after it
/// (UX-004, UX-021, UX-306, UX-365).
pub fn marked_workspace_tab(
    ui: &mut Ui,
    title: &str,
    environment: Option<Environment>,
    selected: bool,
    marks: &TabMarks,
) -> MarkedTab {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let background = ui.painter().add(Shape::Noop);
    let inner = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        crate::components::styled(ui, |ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            for state in [&mut widgets.hovered, &mut widgets.active] {
                state.weak_bg_fill = color::CLEAR;
                state.bg_fill = color::CLEAR;
            }
            let tab = tab_with(ui, title, selected, environment, None, marks);
            // A pinned tab has no close button: it closes from its menu or by the shortcut.
            let close = (!marks.pinned)
                .then(|| IconButton::new(Icon::X, tr!("Close {tab}", tab = title)).show(ui));
            let hovered = tab.hovered()
                || close.as_ref().is_some_and(Response::hovered)
                || crate::preview::forced(ui) != crate::preview::Forced::Natural;
            let closed = close.as_ref().is_some_and(Response::clicked);
            (tab, closed, hovered)
        })
    });
    let (tab, closed, hovered) = inner.inner;
    let rect = inner.response.rect;
    let mut shapes = Vec::new();
    if hovered {
        shapes.push(Shape::rect_filled(
            rect,
            CornerRadius::same(radius::CONTROL),
            palette.hover,
        ));
    }
    if let Some(environment) = environment {
        let stripe = Rect::from_min_max(
            rect.min,
            egui::pos2(rect.left() + stroke::STRIPE, rect.bottom()),
        );
        shapes.push(Shape::rect_filled(
            stripe,
            CornerRadius {
                nw: radius::CONTROL,
                sw: radius::CONTROL,
                ne: 0,
                se: 0,
            },
            environment.status().color(&palette),
        ));
    }
    ui.painter().set(background, Shape::Vec(shapes));
    MarkedTab {
        activated: tab.clicked(),
        closed,
        tab,
        rect,
    }
}

/// Whether the context menu of the tab of `response` is open, or asked for in this frame from
/// the keyboard or by a secondary click (UX-028).
fn menu_asked(ui: &Ui, response: &Response) -> bool {
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(response));
    let keyboard = response.has_focus()
        && ui.input(|input| {
            (input.modifiers.shift && input.key_pressed(egui::Key::F10))
                || input.key_pressed(egui::Key::Menu)
        });
    open || keyboard || response.secondary_clicked()
}
