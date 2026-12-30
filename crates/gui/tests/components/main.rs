//! The components, driven as a user drives them, and read as assistive technology reads them.
#![allow(clippy::unwrap_used, reason = "tests")]

mod blocks;
mod button;
mod cards;
mod choice;
mod counting;
mod diff;
mod direction;
mod editor;
mod field;
mod fields;
mod fonts;
mod menu;
mod overlay;
mod paths;
mod scroll;
mod select;
mod selectable;
mod table;
mod toggle;
mod tree;
mod workbench;

use std::cell::RefCell;
use std::rc::Rc;

use firecraft_gui::keys;
use firecraft_gui::theme::Theme;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Window, div};

type Draw = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// A view that draws what a closure returns.
pub struct Scene {
    draw: Draw,
}

impl Render for Scene {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let content = (self.draw)(window, cx);
        keys::root(
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.m)
                .p(theme.space.l)
                .bg(theme.colors.canvas)
                .child(content),
        )
    }
}

/// Mounts what `draw` returns.
pub fn scene(
    setup: Setup,
    draw: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> Stage<Scene> {
    setup.mount(move |_, _| Scene {
        draw: Box::new(draw),
    })
}

/// What happened, in order, written by the listeners of a scene.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn add(&self, what: impl Into<String>) {
        self.0.borrow_mut().push(what.into());
    }

    /// What happened since the last call.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}
