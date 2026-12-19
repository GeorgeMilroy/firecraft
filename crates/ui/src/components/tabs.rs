//! Tabs (spec 006: "Tabs: workspace tabs and in-panel tabs").
//!
//! In-panel tabs form a named tab list whose tabs have the `Tab` role and a selected state.
//! The selected tab is marked by its accent text and an underline as well as by its fill, so
//! the selection is not carried by color alone (UX-123).
//!
//! A workspace tab adds its connection's environment (stripe, icon, and the name in its
//! accessible description, UX-004) and a close button named after the tab. The workspace's
//! splits and tab dragging come from `egui_tiles` in a later stage; this is the tab itself.

use egui::accesskit::Role;
use egui::{Response, RichText, Stroke, Ui, UiBuilder, Vec2, WidgetInfo};

use crate::a11y;
use crate::appearance::Look;
use crate::components::IconButton;
use crate::components::chip::Environment;
use crate::icons::Icon;
use crate::tokens::{self, color::Palette, stroke};
use firecraft_i18n::tr;

/// A row of in-panel tabs. `label` names the tab list for assistive technology.
pub fn tabs(ui: &mut Ui, label: &str, selected: &mut usize, titles: &[String]) -> Response {
    ui.scope_builder(
        UiBuilder::new()
            .accessibility_role(Role::TabList)
            .accessibility_label(label),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                for (index, title) in titles.iter().enumerate() {
                    if tab(ui, title, *selected == index, None).clicked() {
                        *selected = index;
                    }
                }
            });
        },
    )
    .response
}

/// One tab: its title, underlined when selected.
fn tab(ui: &mut Ui, title: &str, selected: bool, environment: Option<Environment>) -> Response {
    let look = Look::of(ui.ctx());
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut text = RichText::new(title);
    if selected {
        text = text.color(palette.accent);
    }
    let response = crate::components::styled(ui, |ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_stroke = Stroke::NONE;
        widgets.hovered.bg_stroke = Stroke::NONE;
        crate::preview::settle(ui);
        let mut atoms = Vec::<egui::Atom<'_>>::new();
        if let Some(environment) = environment {
            let color = environment.status().color(&palette);
            atoms.push(environment.icon().text(tokens::icon::XS, color).into());
        }
        atoms.push(text.into());
        ui.add(
            egui::Button::new(egui::Atoms::from(atoms))
                .frame_when_inactive(crate::preview::forced(ui) != crate::preview::Forced::Natural)
                .min_size(Vec2::new(look.min_target(), look.control_height())),
        )
    });
    let name = title.to_owned();
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, &name));
    a11y::node(&response, |node| node.set_selected(selected));
    let rect = response.rect;
    if selected {
        let y = rect.bottom() - stroke::MARK * tokens::shape::HALF;
        ui.painter()
            .hline(rect.x_range(), y, Stroke::new(stroke::MARK, palette.accent));
    }
    if let Some(environment) = environment {
        let color = environment.status().color(&palette);
        let y = rect.top() + stroke::STRIPE * tokens::shape::HALF;
        ui.painter()
            .hline(rect.x_range(), y, Stroke::new(stroke::STRIPE, color));
        a11y::describe(&response, &environment.name());
    }
    response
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
    // A tab is a group of two controls; it goes on a new row as a whole.
    crate::components::layout::wrap_item(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let activated = tab(ui, title, active, environment).clicked();
            let closed = IconButton::new(Icon::X, tr!("Close {tab}", tab = title))
                .show(ui)
                .clicked();
            TabEvents { activated, closed }
        })
        .inner
    })
}
