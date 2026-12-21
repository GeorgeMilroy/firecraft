//! The connection switcher in the top bar (UX-003): every saved connection in the user's groups
//! and order, each with its tag and lock, with search when there are more than eight. Choosing
//! one opens it, as Home does (UX-361). When no connection in it can be used as it is, it says
//! so with the reason and the next step (CON-127).

use egui::{RichText, Ui};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;

use super::connections;
use super::screens::Screens;
use crate::components::TextField;
use crate::components::menu::{MenuItem, menu_button};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, space};

/// The colors the switcher draws on its menu (UX-064).
pub const INKS: &[Ink] = &[GROUP, NOTE];
/// A group's heading.
const GROUP: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);
/// The state of the whole list, and that nothing matches.
const NOTE: Ink = Ink::text(Token::Text, &[Token::Raised]);

/// Draws the switcher, when there is a connection to switch to. Returns the connection chosen.
pub(crate) fn show(ui: &mut Ui, screens: &mut Screens) -> Option<String> {
    let listed: Vec<ConnectionView> = screens.connections.listed().to_vec();
    if listed.is_empty() {
        return None;
    }
    let active = screens
        .active
        .as_deref()
        .and_then(|id| listed.iter().find(|view| view.id == id));
    let (label, icon) = match active {
        Some(view) => (
            connections::short_name(view),
            connections::environment(view).icon(),
        ),
        None => (tr!("Choose a connection"), Icon::Database),
    };
    let search = &mut screens.switcher_search;
    let mut chosen = None;
    let _ = menu_button(ui, &label, Some(icon), |ui| {
        // A long name wraps in the menu's width, so that the menu fits the narrowest window.
        ui.set_min_width(tokens::shape::MENU_WIDTH);
        ui.set_max_width(tokens::shape::MENU_WIDTH);
        let palette = *Palette::of(ui.visuals().dark_mode);
        if let Some(said) = connections::whole_list_state(&listed) {
            ui.label(
                Type::Small
                    .wrapped(tr!(
                        "{state}. {next_step}",
                        state = said.state,
                        next_step = said.next_step
                    ))
                    .color(NOTE.color(&palette)),
            );
            ui.separator();
        }
        if listed.len() > tokens::SEARCH_ABOVE {
            let _ = TextField::search(tr!("Search connections"), search).show(ui);
            ui.add_space(space::XS);
        }
        let shown: Vec<&ConnectionView> = listed
            .iter()
            .filter(|view| {
                listed.len() <= tokens::SEARCH_ABOVE || connections::matches(view, search)
            })
            .collect();
        if shown.is_empty() {
            ui.label(
                Type::Small
                    .wrapped(tr!("No connection matches."))
                    .color(NOTE.color(&palette)),
            );
        }
        for (group, members) in connections::sections(&shown) {
            if let Some(group) = &group {
                ui.label(
                    RichText::new(group.as_str())
                        .text_style(Type::Caption.style())
                        .family(fonts::bold())
                        .color(GROUP.color(&palette)),
                );
            }
            for index in members {
                let Some(view) = shown.get(index) else {
                    continue;
                };
                let icon = if view.read_only {
                    Icon::Lock
                } else {
                    connections::environment(view).icon()
                };
                let mut label = connections::short_name(view);
                if let Some(said) = connections::said(view) {
                    label = tr!("{before} · {state}", before = label, state = said.state);
                }
                if MenuItem::new(label).icon(icon).show(ui).clicked() {
                    chosen = Some(view.id.clone());
                    ui.close();
                }
            }
        }
    });
    chosen
}
