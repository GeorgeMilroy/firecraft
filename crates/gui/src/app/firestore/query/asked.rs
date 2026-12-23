//! A condition whose value is asked for when the query runs (FS-057, FS-208): under which name,
//! as which type, and whether it may be left empty.

use firecraft_i18n::tr;
use firecraft_model::firestore::Kind;
use firecraft_model::firestore::query::WhenEmpty;
use firecraft_ui_core::app::front::firestore::query::check::KINDS;
use firecraft_ui_core::app::front::firestore::query::form::{
    Compared, ConditionForm, Form, PartId,
};
use firecraft_ui_core::data_views::glyphs::type_name;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Subscription, Window, div, px};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::super::parts::say;
use super::Drawn;
use super::inputs::{Condition, Which};
use crate::components::field::{self, Breaks, TextField};
use crate::components::select::{self, Chosen, Select};
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::text::Type;

/// The controls of a value that is asked for.
pub(super) struct Asked {
    name: Entity<TextField>,
    kind: Entity<Select>,
    _events: [Subscription; 2],
}

/// The types that a value of `condition` can be asked for as, when there is a choice.
fn kinds(condition: &ConditionForm) -> Option<Vec<Kind>> {
    let one = condition.operator.takes_list() || condition.is_on_id();
    // Null is no answer: a condition on it has an operator of its own.
    (!one).then(|| {
        let all = KINDS.iter().copied();
        all.filter(|kind| *kind != Kind::Null).collect()
    })
}

impl AppView {
    /// Has the controls of `condition` follow how its value is asked for, if it is.
    pub(super) fn sync_asked(
        &self,
        which: Which,
        form: &Form,
        condition: &ConditionForm,
        controls: &mut Condition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match &condition.compared {
            Compared::Asked { name, .. } if condition.operator.takes_value() => name,
            _ => {
                controls.asked = None;
                return;
            }
        };
        let kind = form.declared(name).map(|it| it.kind);
        let all: Vec<Kind> = kinds(condition).unwrap_or_else(|| kind.into_iter().collect());
        let at = all.iter().position(|it| Some(*it) == kind);
        let choices = || {
            let all = all.iter();
            all.map(|kind| select::Choice::new(type_name(*kind)))
                .collect::<Vec<_>>()
        };
        let id = condition.id;
        let asked = controls
            .asked
            .get_or_insert_with(|| Self::asked(which, id, name, choices(), at, window, cx));
        asked.name.update(cx, |field, cx| {
            if field.value() != name {
                field.set(name.clone(), cx);
            }
        });
        asked.kind.update(cx, |select, cx| {
            select.set(choices(), at, window, cx);
        });
    }

    fn asked(
        which: Which,
        id: PartId,
        name: &str,
        choices: Vec<select::Choice>,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Asked {
        let field = cx.new(|cx| {
            TextField::new(tr!("Asked for as"), Breaks::of_name(), window, cx)
                .label_hidden()
                .compact()
                .mono()
                .placeholder(tr!("Name"))
                .error_apart()
                .text(name)
        });
        let kind = cx.new(|cx| {
            Select::new(tr!("Type of the answer"), choices, at, cx)
                .label_hidden()
                .compact()
        });
        let named = cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
            if *event == field::Event::Changed {
                let name = field.read(cx).value().to_owned();
                this.change_query(which, |form| form.name_value(id, &name), window, cx);
            }
        });
        let chosen = cx.subscribe_in(
            &kind,
            window,
            move |this, _, chosen: &Chosen, window, cx| {
                let at = chosen.0;
                let change = |form: &mut Form| {
                    let conditions = form.conditions();
                    let condition = conditions.into_iter().find(|it| it.id == id)?;
                    let kind = *kinds(condition)?.get(at)?;
                    let Compared::Asked { name, .. } = &condition.compared else {
                        return None;
                    };
                    let name = name.clone();
                    form.set_asked_kind(&name, kind);
                    Some(())
                };
                this.change_query(which, change, window, cx);
            },
        );
        Asked {
            name: field,
            kind,
            _events: [named, chosen],
        }
    }

    /// The controls in place of the value of `condition`.
    pub(super) fn asked_controls(
        &self,
        drawn: &Drawn<'_>,
        id: PartId,
        condition: &ConditionForm,
        asked: &Asked,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, which) = (drawn.theme, drawn.which);
        let Compared::Asked { name, .. } = &condition.compared else {
            return div().into_any_element();
        };
        let sizes = theme.widths.query;
        let leaves_out = drawn
            .form
            .declared(name)
            .is_some_and(|it| it.when_empty == WhenEmpty::DropCondition);
        let of = name.clone();
        let empty = Toggle::checkbox(("may-be-empty", id), tr!("May be left empty"), leaves_out)
            .on_change(cx.processor(move |this: &mut Self, on: bool, window, cx| {
                let when = if on {
                    WhenEmpty::DropCondition
                } else {
                    WhenEmpty::Error
                };
                this.change_query(which, |form| form.set_when_empty(&of, when), window, cx);
            }));
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.xs)
            .child(say(
                &tr!("asks for"),
                Type::Caption,
                theme.colors.text_secondary,
                theme,
            ))
            .child(
                div()
                    .flex_grow_1()
                    .flex_basis(px(sizes.path[0]))
                    .min_w_0()
                    .max_w(px(sizes.path[1]))
                    .child(asked.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(sizes.kind))
                    .child(asked.kind.clone()),
            )
            .child(empty)
            .into_any_element()
    }

    /// Asking for the value of the condition `id` when the query runs, or writing it here again.
    /// The local filter asks for nothing.
    pub(super) fn asking_offers(&self, which: Which, id: PartId) -> Vec<Offer> {
        let Which::Query(tab) = which else {
            return Vec::new();
        };
        let builder = self.written(which);
        let conditions = builder.map(|it| it.form().conditions()).unwrap_or_default();
        let condition = conditions.into_iter().find(|it| it.id == id);
        let Some(condition) = condition.filter(|it| it.operator.takes_value()) else {
            return Vec::new();
        };
        let asks = matches!(condition.compared, Compared::Value(_));
        let label = if asks {
            tr!("Ask for the value when it runs")
        } else {
            tr!("Write the value here")
        };
        let deed = Deed::does(label, Some(Icon::CircleHelp), move |this, window, cx| {
            let this_database = this.front.firestore.collection(tab);
            let Some(database) = this_database.map(|it| it.this().clone()) else {
                return;
            };
            this.change_parts(
                which,
                |form| {
                    if asks {
                        form.ask_for(id);
                    } else {
                        form.write_value(id, &database);
                    }
                    Some(id)
                },
                window,
                cx,
            );
        });
        vec![Offer::Line, deed.into()]
    }
}
