//! Adding, renaming or removing a field in several documents (FS-218), and pasting into the cells
//! of the table (UX-206): the dialog that shows what
//! becomes of each of them before anything is sent, and where it is offered.

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::{FieldPath, Kind};
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::{Collection, DataView};
use firecraft_ui_core::app::front::firestore::many::{
    Among, Block, Doing, Many, Part, Skip, Wish, left_out_words, too_many,
};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::writing::{Answer, WriteDeed};
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::glyphs::{KINDS, type_name};
use firecraft_ui_core::data_views::paste::Unparsed;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, Focusable as _, Role, SharedString,
    Subscription, WeakEntity, Window,
};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::super::parts::{banner, failure, loading, say, short_name};
use super::super::query::inputs::source;
use super::super::tab::read;
use super::dialogs::{NAMED, answers, listed};
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::diff::Differences;
use crate::components::editor::{self, Allowed, EVERY, ValueEditor};
use crate::components::field::{self, Breaks, TextField};
use crate::components::paths::Paths;
use crate::components::select::{self, Chosen, Select};
use crate::components::suggest::{self, SuggestField};
use crate::components::tag::Tone;
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The controls of the dialog.
pub(super) struct Inputs {
    field: Option<Entity<SuggestField>>,
    to: Option<Entity<TextField>>,
    value: Option<Entity<ValueEditor>>,
    /// The type of what is pasted where no field is yet.
    absent: Option<Entity<Select>>,
    /// The pasted values that cannot be written, where they are many.
    refused: Option<Entity<Paths>>,
    /// What is changed in each of the documents that are shown.
    diffs: Vec<Entity<Differences>>,
    /// The documents that keep the change from being made, by the reason, where they are many, and
    /// then those that are left as they are.
    blocked: Vec<Option<Entity<Paths>>>,
    skipped: Vec<Option<Entity<Paths>>>,
    /// The revision that `diffs` and the lists are of.
    of: u64,
}

/// What a value of the field may be.
fn allowed(many: &Many) -> Allowed {
    let path = FieldPath::parse(many.field().trim()).ok();
    let above = path.map_or(0, |path| path.segments().len().saturating_sub(1));
    Allowed {
        this: many.this.clone(),
        edition: many.edition,
        kinds: EVERY.to_vec(),
        items: None,
        level: above,
        breaks: Breaks::of_text(&tr!(
            "Such a text is written in one document at a time, which is edited as JSON."
        )),
    }
}

/// The types that a pasted text may be read as where no field is yet: a value that is not edited
/// here is none (FS-094).
fn pasted_kinds() -> impl Iterator<Item = Kind> {
    KINDS.into_iter().filter(|kind| *kind != Kind::Vector)
}

fn skip_words(why: Skip, count: usize) -> String {
    match why {
        Skip::Has => tr!(
            one: "{count} has the field already",
            other: "{count} have the field already",
            count = count
        ),
        Skip::Same => tr!(
            one: "{count} has the field with this very value",
            other: "{count} have the field with this very value",
            count = count
        ),
        Skip::Lacks => tr!(
            one: "{count} does not have the field",
            other: "{count} do not have the field",
            count = count
        ),
        Skip::Pasted => tr!(
            one: "{count} holds what was pasted already",
            other: "{count} hold what was pasted already",
            count = count
        ),
        Skip::Taken => tr!(
            one: "{count} has a field of the new name",
            other: "{count} have a field of the new name",
            count = count
        ),
    }
}

fn block_words(why: Block, count: usize) -> String {
    match why {
        Block::NoMap => tr!(
            one: "{count} document holds a value above the field that is no map. Choose the \
                  documents without it, or another field.",
            other: "{count} documents hold a value above the field that is no map. Choose the \
                    documents without them, or another field.",
            count = count
        ),
        Block::ReadOnly => tr!(
            one: "{count} document holds a value there that FireCraft does not write, such as a \
                  vector. Choose the documents without it.",
            other: "{count} documents hold a value there that FireCraft does not write, such as a \
                    vector. Choose the documents without them.",
            count = count
        ),
        Block::Changed => tr!(
            one: "{count} document was changed by others since it was loaded. Refresh the \
                  collection, look at it, then begin again.",
            other: "{count} documents were changed by others since they were loaded. Refresh the \
                    collection, look at them, then begin again.",
            count = count
        ),
        Block::Overlaps => tr!(
            one: "In {count} document a map and a field inside of it would both be pasted. Hide \
                  one of the two columns, then paste again.",
            other: "In {count} documents a map and a field inside of it would both be pasted. \
                    Hide one of the two columns, then paste again.",
            count = count
        ),
        Block::Gone => tr!(
            one: "{count} document is not there any more. Refresh the collection, then begin \
                  again.",
            other: "{count} documents are not there any more. Refresh the collection, then begin \
                    again.",
            count = count
        ),
    }
}

/// What the main button says, for `count` documents.
pub(super) fn button_words(doing: Doing, count: usize) -> String {
    match doing {
        Doing::Add => tr!(
            one: "Add it to {count} document",
            other: "Add it to {count} documents",
            count = count
        ),
        Doing::Rename => tr!(
            one: "Rename it in {count} document",
            other: "Rename it in {count} documents",
            count = count
        ),
        Doing::Remove => tr!(
            one: "Remove it from {count} document",
            other: "Remove it from {count} documents",
            count = count
        ),
        Doing::Paste => tr!(
            one: "Paste into {count} document",
            other: "Paste into {count} documents",
            count = count
        ),
    }
}

/// The question about `count` documents.
pub(super) fn question_words(doing: Doing, count: usize) -> String {
    match doing {
        Doing::Add => tr!(
            one: "Add a field to {count} document?",
            other: "Add a field to {count} documents?",
            count = count
        ),
        Doing::Rename => tr!(
            one: "Rename a field in {count} document?",
            other: "Rename a field in {count} documents?",
            count = count
        ),
        Doing::Remove => tr!(
            one: "Remove a field from {count} document?",
            other: "Remove a field from {count} documents?",
            count = count
        ),
        Doing::Paste => tr!(
            one: "Paste into {count} document?",
            other: "Paste into {count} documents?",
            count = count
        ),
    }
}

/// That all documents are of the collection at `path`, which is below a document.
pub(super) fn all_of(path: &str) -> String {
    tr!(
        "All are of the collection {collection}.",
        collection = short_name(path)
    )
}

/// The title of the dialog, and which documents it is about.
pub(super) fn words(many: &Many) -> (String, String, Tone) {
    let title = match many.doing {
        Doing::Add => tr!("Add a field"),
        Doing::Rename => tr!("Rename a field"),
        Doing::Remove => tr!("Remove a field"),
        Doing::Paste => tr!("Paste into the table"),
    };
    let count = many.count();
    let about = match many.among {
        _ if many.doing == Doing::Paste => tr!(
            one: "It falls on {count} document. Nothing is sent before you agree below.",
            other: "It falls on {count} documents. Nothing is sent before you agree below.",
            count = count
        ),
        Among::Picked | Among::AllSelected | Among::AllAcross if many.is_apart() => tr!(
            one: "At the {count} selected path. Nothing is sent before you agree below.",
            other: "At each of the {count} selected paths, which are of different collections. \
                    Nothing is sent before you agree below.",
            count = count
        ),
        Among::Picked | Among::AllSelected | Among::AllAcross => tr!(
            one: "In the {count} selected document. Nothing is sent before you agree below.",
            other: "In the {count} selected documents. Nothing is sent before you agree below.",
            count = count
        ),
        Among::Loaded => tr!(
            one: "In the {count} loaded document. Nothing is sent before you agree below.",
            other: "In the {count} loaded documents, and in none that is not loaded. Nothing is \
                    sent before you agree below.",
            count = count
        ),
    };
    let place = if many.doing == Doing::Paste {
        // Which panel or table it was asked for in is not seen from here.
        many.collection()
    } else {
        many.below()
    };
    let about = match place {
        Some(place) if many.doing == Doing::Paste => {
            let place = short_name(&place);
            format!(
                "{about} {}",
                tr!(
                    "It writes to the collection {collection}.",
                    collection = place
                )
            )
        }
        None if many.doing == Doing::Paste => {
            let said = tr!("It writes to several collections, which the paths below name.");
            format!("{about} {said}")
        }
        Some(place) if count > 1 => format!("{about} {}", all_of(&place)),
        _ => about,
    };
    let about = match left_out_words(many.without_document) {
        Some(left_out) => format!("{about} {left_out}"),
        None => about,
    };
    let tone = match many.doing {
        Doing::Add => Tone::Neutral,
        Doing::Paste if !many.destroys() => Tone::Neutral,
        Doing::Rename | Doing::Remove | Doing::Paste => Tone::Warning,
    };
    (title, about, tone)
}

impl AppView {
    /// Changes what is typed in the dialog `number`, while it is the open question.
    fn change_many(
        &mut self,
        number: u64,
        change: impl FnOnce(&mut Many),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(many) = self.front.firestore.writing.many_mut(number) {
            change(many);
        }
        self.settle(window, cx);
    }

    /// The controls of the dialog, and what has the focus first. Enter in a field sends nothing.
    pub(super) fn many_inputs(
        &self,
        many: &Many,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Inputs, Option<FocusHandle>, Vec<Subscription>) {
        if many.doing == Doing::Paste {
            return Self::pasted_inputs(many, window, cx);
        }
        let number = many.number;
        let mut events = Vec::new();
        let known = self.front.firestore.collection(many.tab());
        let known = known.map_or_else(Rc::default, Collection::known_fields);
        let field = cx.new(|cx| {
            TextField::new(tr!("Field"), Breaks::of_path(), window, cx)
                .mono()
                .text(many.field().to_owned())
        });
        let field = cx.new(|cx| {
            let list = tr!("Fields of the loaded documents");
            SuggestField::new(field, list, source(known), cx)
        });
        events.push(
            cx.subscribe_in(&field, window, move |this, field, event, window, cx| {
                if *event == suggest::Event::Changed {
                    let text = field.read(cx).field().read(cx).value().to_owned();
                    this.change_many(number, |many| many.set_field(text), window, cx);
                }
            }),
        );
        let to = (many.doing == Doing::Rename).then(|| {
            let to =
                cx.new(|cx| TextField::new(tr!("New name"), Breaks::of_name(), window, cx).mono());
            events.push(
                cx.subscribe_in(&to, window, move |this, to, event, window, cx| {
                    if matches!(event, field::Event::Changed) {
                        let text = to.read(cx).value().to_owned();
                        this.change_many(number, |many| many.set_to(text), window, cx);
                    }
                }),
            );
            to
        });
        let value = (many.doing == Doing::Add).then(|| {
            let (draft, allowed) = (many.draft().clone(), allowed(many));
            let value = cx.new(|cx| ValueEditor::new(draft, allowed, window, cx).loads());
            events.push(cx.subscribe_in(
                &value,
                window,
                move |this, value, _: &editor::Changed, window, cx| {
                    let draft = value.read(cx).draft().clone();
                    this.change_many(number, |many| many.set_draft(draft), window, cx);
                },
            ));
            value
        });
        let first = if many.field().is_empty() {
            Some(field.focus_handle(cx))
        } else {
            let to = to.as_ref().map(|to| to.focus_handle(cx));
            to.or_else(|| value.as_ref().map(|value| value.focus_handle(cx)))
        };
        let inputs = Inputs {
            field: Some(field),
            to,
            value,
            absent: None,
            refused: None,
            diffs: Vec::new(),
            blocked: Vec::new(),
            skipped: Vec::new(),
            of: 0,
        };
        (inputs, first, events)
    }

    /// The only choice there is about what is pasted, which has no answer before the user gives it.
    fn pasted_inputs(
        many: &Many,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Inputs, Option<FocusHandle>, Vec<Subscription>) {
        let number = many.number;
        let absent = cx.new(|cx| {
            let choices = pasted_kinds().map(|kind| select::Choice::new(type_name(kind)));
            let name = tr!("Type of the values for fields that are not there yet");
            Select::new(name, choices.collect(), None, cx).placeholder(tr!("Choose a type"))
        });
        let chosen = cx.subscribe_in(&absent, window, move |this, _, at: &Chosen, window, cx| {
            if let Some(kind) = pasted_kinds().nth(at.0) {
                this.change_many(number, |many| many.set_absent(kind), window, cx);
            }
        });
        let first = many.plan.needs_type.then(|| absent.focus_handle(cx));
        let inputs = Inputs {
            field: None,
            to: None,
            value: None,
            absent: Some(absent),
            refused: None,
            diffs: Vec::new(),
            blocked: Vec::new(),
            skipped: Vec::new(),
            of: 0,
        };
        (inputs, first, vec![chosen])
    }

    /// Shows what is wrong at its field and what becomes of the documents.
    pub(super) fn sync_many_inputs(
        many: &Many,
        inputs: &mut Inputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wrong = |part: Part, text: &str| -> Option<SharedString> {
            let fault = many.plan.fault.as_ref();
            let fault = fault.filter(|(at, _)| *at == part && !text.trim().is_empty());
            fault.map(|(_, said)| said.clone().into())
        };
        let usable = || {
            if many.is_sending() {
                Use::Disabled(tr!("Wait until it is answered.").into())
            } else {
                Use::Ready
            }
        };
        if let Some(field) = &inputs.field {
            let error = wrong(Part::Field, many.field());
            let field = field.read(cx).field().clone();
            field.update(cx, |field, cx| {
                field.set_error(error, cx);
                field.set_usable(usable(), cx);
            });
        }
        if let Some(absent) = &inputs.absent {
            absent.update(cx, |absent, cx| absent.set_usable(usable(), window, cx));
        }
        if let Some(to) = &inputs.to {
            let error = wrong(Part::To, many.to());
            to.update(cx, |to, cx| {
                to.set_error(error, cx);
                to.set_usable(usable(), cx);
            });
        }
        if let Some(value) = &inputs.value {
            // While it is sent, what is typed is not taken over, and not shown either.
            let allowed = allowed(many);
            value.update(cx, |value, cx| {
                value.set(many.draft(), allowed, window, cx);
            });
        }
        if inputs.of != many.revision {
            inputs.of = many.revision;
            inputs.diffs.clear();
            let plan = &many.plan;
            let blocked = plan.blocked.iter();
            inputs.blocked = blocked
                .map(|(_, all)| listed(&many.paths(all), cx))
                .collect();
            inputs.refused = (plan.refused.len() > NAMED).then(|| {
                let all: Vec<String> = plan.refused.iter().map(Unparsed::said).collect();
                cx.new(|cx| Paths::new(tr!("Values that cannot be written"), &all, cx))
            });
            let skipped = plan.skipped.iter();
            inputs.skipped = skipped
                .map(|(_, all)| listed(&many.paths(all), cx))
                .collect();
        }
        let changed = many.plan.changed.iter().take(many.shown);
        for at in changed.skip(inputs.diffs.len()) {
            if let Some(diff) = many.diff(*at) {
                let title = inert(&many.path(*at)).0;
                let this = many.this.clone();
                let names = [tr!("Now").into(), tr!("After it").into()];
                // The first one holds the choice for all of them.
                let follows = !inputs.diffs.is_empty();
                let shown = Differences::new(title, names, diff, this).follows(follows);
                inputs.diffs.push(cx.new(|_| shown));
            }
        }
    }

    /// What is typed, and what becomes of the documents by it.
    pub(super) fn many_layer(
        many: &Many,
        inputs: &Inputs,
        body: Div,
        cancel: &FocusHandle,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<AnyElement>) {
        let c = theme.colors;
        let number = many.number;
        let view = &cx.entity().downgrade();
        let line = |said: String| say(&said, Type::Small, c.text, theme).w_full();
        let overwrite = (many.doing == Doing::Add).then(|| {
            let label = tr!("Replace the value where the field is there already");
            let toggle = Toggle::checkbox("overwrite", label, many.overwrites());
            let view = view.clone();
            toggle.on_change(move |on, window, cx| {
                // The view may be gone with its window.
                let _ = view.update(cx, |this, cx| {
                    this.change_many(number, |many| many.set_overwrite(on), window, cx);
                });
            })
        });
        let fault = many.plan.fault.as_ref();
        // The editor of a value says itself why a text is no value of its type.
        let value_fault = fault.filter(|(part, _)| *part == Part::Value);
        let absent = inputs.absent.clone();
        let absent = absent.filter(|_| many.plan.needs_type);
        let value_fault =
            value_fault.map(|(_, said)| say(said, Type::Caption, c.danger, theme).w_full());
        let problem = many
            .problem
            .as_ref()
            .map(|problem| failure("not-changed", problem, Vec::new(), theme));
        let lasts = many.lasts.as_ref().map(|reason| {
            let said = tr!(
                "This cannot be undone: {reason}. The values that are replaced or removed are \
                 lost.",
                reason = reason.as_str()
            );
            banner("lasts", Status::Warning, &said, Vec::new(), theme)
        });
        let body = body
            .child(Self::goes_to(&many.target, theme))
            .children(problem)
            .children(inputs.field.clone())
            .children(inputs.to.clone())
            .children(inputs.value.clone())
            .children(absent)
            .children(value_fault)
            .children(overwrite)
            .children(lasts)
            .children(Self::reading_whole(many, view, theme));
        let judged = fault.is_none() && many.to_read() == 0;
        let body = body
            .children(Self::cannot_be_pasted(many, inputs, theme))
            .children(Self::blocked(many, inputs, theme))
            .children(Self::not_pasted(many, theme));
        let judged = judged && many.plan.refused.is_empty();
        let sends = judged && many.plan.blocked.is_empty() && !many.plan.changed.is_empty();
        let undo = (sends && many.lasts.is_none()).then(|| {
            line(tr!(
                "You can undo it afterwards. If that turns out not to be possible, FireCraft \
                 asks again before it changes anything."
            ))
        });
        let becomes = (judged && many.plan.blocked.is_empty())
            .then(|| Self::becomes(many, inputs, view, theme));
        let back = Button::new("cancel", tr!("Cancel")).focus(cancel.clone());
        let back = if many.is_sending() {
            back.disabled(tr!("Wait until it is answered."))
        } else {
            back.on_click(answers(view, number, Answer::No))
        };
        let label = if many.plan.changed.is_empty() {
            match many.doing {
                Doing::Add => tr!("Add the field"),
                Doing::Rename => tr!("Rename the field"),
                Doing::Remove => tr!("Remove the field"),
                Doing::Paste => tr!("Paste"),
            }
        } else {
            button_words(many.doing, many.plan.changed.len())
        };
        let confirm = Button::new("confirm", label).kind(if many.destroys() {
            Look::Danger
        } else {
            Look::Primary
        });
        let confirm = if many.is_sending() {
            confirm.usable(Use::Busy)
        } else if let Some(why) = many.why_not() {
            confirm.disabled(why)
        } else {
            confirm.on_click(answers(view, number, Answer::Change(many.revision)))
        };
        (
            body.children(undo).children(becomes),
            vec![back.into_any_element(), confirm.into_any_element()],
        )
    }

    /// Reading the documents whole, when only a part of them was loaded.
    fn reading_whole(many: &Many, view: &WeakEntity<Self>, theme: &Theme) -> Option<AnyElement> {
        let count = many.to_read();
        if many.is_reading() {
            let said = tr!("Reading the documents whole");
            return Some(loading("reading", &said, theme).into_any_element());
        }
        (count > 0).then(|| {
            let said = if many.target.emulator {
                tr!(
                    one: "Only some fields of {count} document were loaded. It is read whole \
                          first, to show what becomes of it.",
                    other: "Only some fields of {count} documents were loaded. They are read \
                            whole first, to show what becomes of them.",
                    count = count
                )
            } else {
                tr!(
                    one: "Only some fields of {count} document were loaded. It is read whole \
                          first, to show what becomes of it. That is billed.",
                    other: "Only some fields of {count} documents were loaded. They are read \
                            whole first, to show what becomes of them. That is billed.",
                    count = count
                )
            };
            let label = tr!(
                one: "Make {count} read",
                other: "Make {count} reads",
                count = count
            );
            let button = Button::new("read-whole", label)
                .height(Height::Compact)
                .on_click(answers(view, many.number, Answer::ReadWhole));
            let actions = vec![button.into_any_element()];
            banner("partial", Status::Info, &said, actions, theme).into_any_element()
        })
    }

    /// The documents at `all`, in their `list` where they are many.
    fn named(
        many: &Many,
        all: &[usize],
        list: Option<&Option<Entity<Paths>>>,
        theme: &Theme,
    ) -> Div {
        match list {
            Some(Some(list)) => Self::named_paths(&[], Some(list), theme),
            _ => Self::named_paths(&many.paths(all), None, theme),
        }
    }

    /// The pasted values that cannot be written where they fall, which keep all of them from being
    /// written (UX-206).
    fn cannot_be_pasted(many: &Many, inputs: &Inputs, theme: &Theme) -> Option<Div> {
        let refused = &many.plan.refused;
        let count = refused.len();
        (count > 0).then(|| {
            let said = tr!(
                one: "{count} value cannot be written where it falls. Nothing is pasted while \
                      there is one.",
                other: "{count} values cannot be written where they fall. Nothing is pasted while \
                        there are any.",
                count = count
            );
            let named = if inputs.refused.is_some() {
                Vec::new()
            } else {
                refused.iter().map(Unparsed::said).collect()
            };
            gpui::div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xs)
                .child(banner("refused", Status::Danger, &said, Vec::new(), theme))
                .child(Self::named_paths(&named, inputs.refused.as_ref(), theme))
        })
    }

    /// What of a paste is written nowhere.
    fn not_pasted(many: &Many, theme: &Theme) -> Vec<gpui::Stateful<Div>> {
        let left_out = many.left_out();
        let left_out = (left_out > 0).then(|| {
            tr!(
                one: "{count} text falls on a column that takes no value, such as the ID. It is \
                      left out.",
                other: "{count} texts fall on columns that take no value, such as the ID. They are \
                        left out.",
                count = left_out
            )
        });
        let empty = many.plan.empty;
        let empty = (empty > 0).then(|| {
            tr!(
                one: "{count} empty text falls on a field that is not there. It writes nothing.",
                other: "{count} empty texts fall on fields that are not there. They write nothing.",
                count = empty
            )
        });
        let said = left_out.into_iter().chain(empty);
        said.map(|said| say(&said, Type::Small, theme.colors.text, theme).w_full())
            .collect()
    }

    /// The documents that keep the change from being made.
    fn blocked(many: &Many, inputs: &Inputs, theme: &Theme) -> Vec<Div> {
        let blocked = many.plan.blocked.iter().enumerate();
        let blocked = blocked.map(|(at, (why, all))| {
            let said = block_words(*why, all.len());
            gpui::div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xs)
                .child(banner(
                    ("blocked", at),
                    Status::Danger,
                    &said,
                    Vec::new(),
                    theme,
                ))
                .child(Self::named(many, all, inputs.blocked.get(at), theme))
        });
        blocked.collect()
    }

    /// The documents that are changed, with what is changed in each, and those that are not.
    fn becomes(
        many: &Many,
        inputs: &Inputs,
        view: &WeakEntity<Self>,
        theme: &Theme,
    ) -> gpui::Stateful<Div> {
        let c = theme.colors;
        let changed = many.plan.changed.len();
        let heading = if changed == 0 {
            tr!("No document is changed")
        } else {
            tr!(
                one: "{count} document is changed",
                other: "{count} documents are changed",
                count = changed
            )
        };
        let skipped: usize = many.plan.skipped.iter().map(|(_, all)| all.len()).sum();
        let left_alone = (skipped > 0).then(|| {
            let said = tr!(
                one: "{count} is left as it is",
                other: "{count} are left as they are",
                count = skipped
            );
            say(&said, Type::Button, c.text, theme).w_full()
        });
        let groups = many.plan.skipped.iter().enumerate();
        let groups = groups.map(|(at, (why, all))| {
            let said = skip_words(*why, all.len());
            gpui::div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xxs)
                .child(say(&said, Type::Small, c.text, theme).w_full())
                .child(Self::named(many, all, inputs.skipped.get(at), theme))
        });
        let more = changed.saturating_sub(many.shown);
        let more = (more > 0).then(|| {
            let label = tr!(
                one: "Show the {count} document that is left",
                other: "Show more of the {count} documents that are left",
                count = more
            );
            Button::new("more", label)
                .height(Height::Compact)
                .on_click(answers(view, many.number, Answer::More))
        });
        gpui::div()
            .id("becomes")
            .semantics(Role::Group, tr!("What becomes of them"), States::default())
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.s)
            .child(say(&heading, Type::Button, c.text, theme).w_full())
            .children(left_alone)
            .children(groups)
            .children(inputs.diffs.clone())
            .children(more)
    }

    // ----- where it is offered ------------------------------------------------------------------

    /// The changes of a field in `count` documents, which are at `spots`, in a menu of their own.
    /// `left_out` says how many were chosen besides that have none, and `of` in the table of which
    /// collection. `field` is the one that the menu is of. When they are too many, the first alone
    /// is enough.
    pub(in crate::app::firestore) fn field_offer(
        &self,
        tab: TabId,
        among: Among,
        (count, spots, left_out, of): (usize, &[Spot], usize, Option<&Spot>),
        field: Option<&str>,
        across: bool,
    ) -> Option<Offer> {
        let first = spots.first()?;
        let writing = &self.front.firestore.writing;
        // What stands for everything leaves out no document in silence (SEC-061).
        let not_all = self.why_not_among(tab, among, of);
        let place = self.chosen_in(tab, of);
        let too_many = too_many(count);
        // What cannot be chosen names no documents.
        let named = if too_many.is_some() { &[] } else { spots };
        let busy = named.iter().any(|spot| writing.is_changing(spot));
        let busy = busy.then(|| tr!("A change of them is under way."));
        let offer = |doing: Doing, label: String, icon: Icon| {
            let wish = Wish {
                doing,
                among,
                field: field.unwrap_or_default().to_owned(),
                spots: named.to_vec(),
                left_out,
                of: of.cloned(),
            };
            let deed = read(Reading::Write(WriteDeed::ChangeMany(tab, wish)));
            Deed::new(label, Some(icon), vec![deed])
        };
        let inner = if field.is_some() {
            [
                tr!("Add this field where it is missing…"),
                tr!("Rename this field…"),
                tr!("Remove this field…"),
            ]
        } else {
            [
                tr!("Add a field…"),
                tr!("Rename a field…"),
                tr!("Remove a field…"),
            ]
        };
        let [add, rename, remove] = inner;
        let menu = match among {
            _ if across && place.is_some() => tr!(
                one: "At the {count} selected path in {place}",
                other: "At each of the {count} selected paths in {place}",
                count = count,
                place = place.unwrap_or_default()
            ),
            _ if across => tr!(
                one: "At the {count} selected path",
                other: "At each of the {count} selected paths",
                count = count
            ),
            Among::Picked | Among::AllSelected if place.is_some() => tr!(
                one: "In the {count} selected document of {collection}",
                other: "In the {count} selected documents of {collection}",
                count = count,
                collection = place.unwrap_or_default()
            ),
            Among::Loaded if place.is_some() => tr!(
                one: "In the {count} loaded document of {collection}",
                other: "In the {count} loaded documents of {collection}",
                count = count,
                collection = place.unwrap_or_default()
            ),
            Among::Picked | Among::AllSelected | Among::AllAcross => tr!(
                one: "In the {count} selected document",
                other: "In the {count} selected documents",
                count = count
            ),
            Among::Loaded => tr!(
                one: "In the {count} loaded document",
                other: "In the {count} loaded documents",
                count = count
            ),
        };
        let inner = vec![
            offer(Doing::Add, add, Icon::Plus).into(),
            offer(Doing::Rename, rename, Icon::Pencil).into(),
            offer(Doing::Remove, remove, Icon::Trash).danger().into(),
        ];
        let deed = Deed::new(menu, Some(Icon::ListTree), Vec::new())
            .unless(self.why_not_written(first))
            .unless(not_all)
            .unless(too_many)
            .unless(busy);
        Some(deed.inner(inner).into())
    }

    /// How many documents are loaded in `tab`, in the panels in the one in use, without the paths at
    /// which there is none, and where they are, in the order they are shown; only the first when
    /// they are too many to be changed in one step. And the collection of their table.
    pub(in crate::app::firestore) fn loaded_spots(
        &self,
        tab: TabId,
    ) -> (usize, Vec<Spot>, Option<Spot>) {
        let Some(collection) = self.front.firestore.collection(tab) else {
            return (0, Vec::new(), None);
        };
        if collection.looks.view == DataView::Panels {
            let place = collection.place_in_use();
            let table = place.as_ref().and_then(|place| collection.table_of(place));
            let (mut spots, _) = table.map_or_else(Default::default, |it| it.documents(None));
            let count = spots.len();
            if too_many(count).is_some() {
                spots.truncate(1);
            }
            return (count, spots, place);
        }
        let count = collection.documents_shown();
        let named = if too_many(count).is_some() { 1 } else { count };
        let order = collection.order().iter();
        let there = order.filter(|at| !collection.missing().contains(at));
        let spots = there.filter_map(|at| collection.spot_of(at));
        (count, spots.take(named).collect(), None)
    }
}
