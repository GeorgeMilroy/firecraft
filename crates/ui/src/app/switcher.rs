//! The connection switcher in the top bar (UX-003): every saved connection in the user's groups
//! and order, each with its tag by text, icon and colour, its lock as a mark of its own, its
//! colour beside the tag, and its project ID beside its name; with search when there are more
//! than eight. It can also group the list by credential, under each credential's principal
//! (CON-108). Choosing one opens it, as Home does (UX-361). When no connection in it can be used
//! as it is, it says so with the reason and the next step (CON-127).

use egui::accesskit::Role;
use egui::{Atom, Response, RichText, Ui, Vec2};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;

use super::connections;
use super::editing::{self, colour};
use super::screens::Screens;
use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::components::TextField;
use crate::components::choice::segmented;
use crate::components::menu::menu_button;
use crate::fonts::{self, Type};
use crate::icons::{Icon, IconText as _};
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, space};
use firecraft_engine::settings::SwitcherGrouping;

/// The colors the switcher draws on its menu (UX-064).
pub const INKS: &[Ink] = &[GROUP, NOTE, NAME, DETAIL, LOCK];
/// A group's heading.
const GROUP: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);
/// The state of the whole list, and that nothing matches.
const NOTE: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// A connection's name, on the menu and on the item under the pointer.
const NAME: Ink = Ink::text(Token::Text, &[Token::Raised, Token::Hover]);
/// Its project ID, tag and state.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Raised, Token::Hover]);
/// The lock of a read-only connection.
const LOCK: Ink = Ink::graphic(Token::TextSecondary, &[Token::Raised, Token::Hover]);

/// One connection in the menu: the tag's icon in its colour, the name, the project ID, the tag's
/// name, the colour, the lock and, when it is not ready, its state.
fn item(ui: &mut Ui, view: &ConnectionView, palette: &Palette) -> Response {
    let look = Look::of(ui.ctx());
    let environment = connections::environment(view);
    let said = super::overview::said(view);
    let mut atoms: Vec<Atom<'_>> = vec![
        environment
            .icon()
            .text(tokens::icon::S, environment.status().color(palette))
            .into(),
        egui::AtomExt::atom_shrink(
            RichText::new(view.name.as_str())
                .family(fonts::bold())
                .color(NAME.color(palette)),
            true,
        ),
        RichText::new(view.project_id.as_str())
            .text_style(Type::MonoSmall.style())
            .color(DETAIL.color(palette))
            .into(),
        RichText::new(environment.name())
            .text_style(Type::Caption.style())
            .color(DETAIL.color(palette))
            .into(),
    ];
    if let Some(chosen) = view.colour {
        atoms.push(Atom::paint(
            Vec2::splat(tokens::icon::XS),
            move |ui: &Ui, args: egui::AtomPaintArgs| colour::paint(ui, args.rect, chosen),
        ));
    }
    if view.read_only {
        atoms.push(
            Icon::Lock
                .text(tokens::icon::XS, LOCK.color(palette))
                .into(),
        );
    }
    if let Some(said) = &said {
        atoms.push(
            RichText::new(said.state.as_str())
                .text_style(Type::Caption.style())
                .color(DETAIL.color(palette))
                .into(),
        );
    }
    let button = egui::Button::new(egui::Atoms::from(atoms))
        .wrap()
        .frame_when_inactive(crate::preview::forced(ui) != crate::preview::Forced::Natural)
        .min_size(Vec2::new(
            ui.available_width().max(look.min_target()),
            look.row_height(),
        ));
    let response = crate::components::styled(ui, |ui| {
        crate::preview::settle(ui);
        ui.add(button)
    });
    // What the item says aloud: the name and tag, the lock, the state and the colour (UX-120).
    let mut label = connections::short_name(view);
    if let Some(said) = said {
        label = tr!("{before} · {state}", before = label, state = said.state);
    }
    let label = colour::named(label, view.colour);
    a11y::node(&response, |node| {
        node.set_role(Role::MenuItem);
        node.set_label(label.as_str());
    });
    response
}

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
    let width = tokens::shape::SWITCHER_WIDTH
        .min(ui.ctx().content_rect().width() - space::XL)
        .max(tokens::shape::MENU_WIDTH.min(ui.ctx().content_rect().width()));
    // The OAuth client of each signed-in account, by the ID of its credential: what tells two
    // sign-ins of one account apart when the list is grouped by credential (CON-108).
    let clients: Vec<(String, Option<String>)> = screens
        .accounts
        .listed()
        .iter()
        .map(|account| (account.id.clone(), account.client.name.clone()))
        .collect();
    let client_of = |view: &ConnectionView| {
        let credential = view.credential.as_deref()?;
        clients
            .iter()
            .find(|(id, _)| id == credential)
            .and_then(|(_, name)| name.clone())
    };
    let search = &mut screens.switcher_search;
    // Read from and kept in the setting `interface.switcher_grouping` (CON-108).
    let mut grouping = screens.preferences.switcher_grouping;
    let mut chosen = None;
    let _ = menu_button(ui, &label, Some(icon), |ui| {
        // A long name wraps in the menu's width, so that the menu fits the narrowest window.
        ui.set_min_width(width);
        ui.set_max_width(width);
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
        // The user's groups, or one group per credential (CON-108).
        let mut by = usize::from(grouping == SwitcherGrouping::Credential);
        let _ = segmented(
            ui,
            &tr!("Group by"),
            &mut by,
            &[tr!("Your groups"), tr!("Credential")],
            None,
        );
        grouping = if by == 1 {
            SwitcherGrouping::Credential
        } else {
            SwitcherGrouping::Groups
        };
        ui.add_space(space::XS);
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
        let sections = match grouping {
            SwitcherGrouping::Groups => connections::sections(&shown),
            SwitcherGrouping::Credential => editing::by_credential(&shown, client_of),
        };
        for (group, members) in sections {
            if let Some(group) = &group {
                // A heading that wraps, such as a principal with the end of a key's ID, keeps
                // its words together: the menu's layout would spread them over the line.
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.label(
                        RichText::new(group.as_str())
                            .text_style(Type::Caption.style())
                            .family(fonts::bold())
                            .color(GROUP.color(&palette)),
                    );
                });
            }
            for index in members {
                let Some(view) = shown.get(index) else {
                    continue;
                };
                if item(ui, view, &palette).clicked() {
                    chosen = Some(view.id.clone());
                    ui.close();
                }
            }
        }
    });
    if grouping != screens.preferences.switcher_grouping {
        let mut preferences = screens.preferences.clone();
        preferences.switcher_grouping = grouping;
        screens.set_preferences(preferences);
    }
    chosen
}
