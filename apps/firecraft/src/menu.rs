//! The application menu of a Mac (UX-007): About, Hide, Hide Others, Show All and Quit. No other
//! system shows one, and there none is made.

use firecraft_gui::app::AppView;
use firecraft_ui_core::app::window::{MenuWord, name};
use gpui::{AnyWindowHandle, App, Entity, KeyBinding, Menu, MenuItem, Window, actions};

use crate::view::Desktop;

actions!(firecraft_app, [About, Hide, HideOthers, ShowAll, Quit]);

/// The menu, in its order.
fn application() -> Menu {
    Menu {
        name: name().into(),
        items: vec![
            MenuItem::action(MenuWord::About.label(), About),
            MenuItem::separator(),
            MenuItem::action(MenuWord::Hide.label(), Hide),
            MenuItem::action(MenuWord::HideOthers.label(), HideOthers),
            MenuItem::action(MenuWord::ShowAll.label(), ShowAll),
            MenuItem::separator(),
            MenuItem::action(MenuWord::Quit.label(), Quit),
        ],
        disabled: false,
    }
}

/// Does `act` to the window once the menu's own work is over: an item chosen while the window is
/// in front is handled inside that window, which cannot be reached a second time from there.
fn after(
    window: AnyWindowHandle,
    app: &Entity<AppView>,
    cx: &mut App,
    act: fn(&Entity<AppView>, &mut Window, &mut App),
) {
    let app = app.clone();
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| act(&app, window, cx));
    });
}

/// Shows the menu, whose Quit closes `window` as its close button does, so that unsaved
/// documents are asked about first (UX-365).
pub fn install(window: AnyWindowHandle, app: &Entity<AppView>, cx: &mut App) {
    let shown = app.clone();
    cx.on_action(move |_: &About, cx| {
        after(window, &shown, cx, |app, window, cx| {
            app.update(cx, |app, cx| app.show_about(window, cx));
            window.activate_window();
        });
    });
    let closed = app.clone();
    cx.on_action(move |_: &Quit, cx| after(window, &closed, cx, Desktop::close));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    cx.set_menus([application()]);
}

#[cfg(test)]
mod tests {
    use super::{About, Hide, HideOthers, Quit, ShowAll, install};
    use crate::view::tests::{interface, started};
    use firecraft_testkit::covers;
    use gpui::{Action, OwnedMenuItem};

    #[test]
    fn the_menu_holds_the_items_of_a_mac_and_its_quit_closes_the_window() {
        covers!("UX-007");
        let mut cx = started();
        let window = cx.add_window(interface);
        let app = window.root(&mut cx).unwrap();
        cx.update(|cx| install(window.into(), &app, cx));
        let menus = cx.update(|cx| cx.get_menus()).unwrap();
        assert_eq!(menus.len(), 1);
        assert_eq!(menus[0].name.as_ref(), "FireCraft");
        let expected: [Option<(&str, Box<dyn Action>)>; 7] = [
            Some(("About FireCraft", Box::new(About))),
            None,
            Some(("Hide FireCraft", Box::new(Hide))),
            Some(("Hide Others", Box::new(HideOthers))),
            Some(("Show All", Box::new(ShowAll))),
            None,
            Some(("Quit FireCraft", Box::new(Quit))),
        ];
        assert_eq!(menus[0].items.len(), expected.len());
        for (item, expected) in menus[0].items.iter().zip(expected) {
            match (item, expected) {
                (OwnedMenuItem::Separator, None) => {}
                (OwnedMenuItem::Action { name, action, .. }, Some((label, wanted))) => {
                    assert_eq!(name, label);
                    assert!(action.partial_eq(wanted.as_ref()), "{label}");
                }
                (_, expected) => panic!("not {:?}", expected.map(|(label, _)| label)),
            }
        }

        // About shows Settings, and the window stays. An item chosen while the window is in front
        // is handled inside it, as here.
        cx.dispatch_action(window.into(), About);
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        let shown = app.read_with(&cx, |app, _| app.front().destination);
        assert_eq!(shown, firecraft_ui_core::app::shell::Destination::Settings);
        cx.dispatch_action(window.into(), Quit);
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "Quit left the window");
    }
}
