//! The questions about changes of documents: what a save changes, the confirmation of a change,
//! two versions of a document side by side, a new document, and leaving what is not saved
//! (FS-080, FS-088, FS-090, FS-091, FS-161, SEC-052, UX-114, UX-365).
//!
//! A question has a number, and every answer names it: a press on what was drawn before another
//! question took its place answers nothing.

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Value};
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::drafts::Form;
use firecraft_ui_core::app::front::firestore::edit::{Edit, Meanwhile};
use firecraft_ui_core::app::front::firestore::versions::{Both, Pick, Side};
use firecraft_ui_core::app::front::firestore::writing::{
    Answer, Asks, Differs, Holds, Making, Question, Sheet, Target, What, WriteDeed, in_numbers,
};
use firecraft_ui_core::app::front::leaving::Leave;
use firecraft_ui_core::data_views::diff::{RecordDiff, diff_fields};
use firecraft_ui_core::data_views::json::value_text;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable as _, Role,
    SharedString, Subscription, WeakEntity, Window, div, px,
};

use super::super::super::AppView;
use super::super::super::parts::{banner, environment_tag, facts, failure, id_of, loading, say};
use super::super::tab::read;
use super::Click;
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::diff::Differences;
use crate::components::field::{self, TextField};
use crate::components::fields::{self, FieldsEditor};
use crate::components::tag::Tone;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;
use firecraft_ui_core::app::layout::LayoutClass;

/// How many documents are compared in one question.
const COMPARED: usize = 20;
/// How many documents are named in one question.
const NAMED: usize = 10;

/// What the open question keeps while it is open.
#[derive(Default)]
pub(in crate::app) struct Inputs {
    /// The project's ID, typed to confirm.
    project: Option<Entity<TextField>>,
    /// The ID of a new document.
    id: Option<Entity<TextField>>,
    fields: Option<Entity<FieldsEditor>>,
    diffs: Vec<Entity<Differences>>,
}

impl Inputs {
    pub(in crate::app) fn id(&self) -> Option<Entity<TextField>> {
        self.id.clone()
    }
}

/// The names of the two versions: as it was read, and as the user has it.
fn mine() -> [SharedString; 2] {
    [tr!("As it was read").into(), tr!("Your version").into()]
}

fn undoing() -> [SharedString; 2] {
    [tr!("Before the change").into(), tr!("Now").into()]
}

fn theirs() -> [SharedString; 2] {
    [tr!("Before").into(), tr!("Now").into()]
}

/// How two versions of a document differ.
fn between(both: &Both) -> RecordDiff {
    let fields = |version: &Option<_>| {
        version.as_ref().map(
            |it: &firecraft_ui_core::app::front::firestore::versions::Version| it.fields.clone(),
        )
    };
    let (before, now) = (fields(&both.before), fields(&both.now));
    diff_fields(before.as_ref(), now.as_ref())
}

fn last_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn shown_value(value: Option<&Value>, this: &DatabaseName) -> String {
    /// How much of a value is shown.
    const SHOWN: usize = 400;
    let Some(value) = value else {
        return tr!("no such field");
    };
    let text = match value {
        Value::String(text) if text.is_empty() => tr!("an empty text"),
        Value::String(text) => text.clone(),
        other => value_text(other, this),
    };
    let kind = firecraft_ui_core::data_views::glyphs::type_name(value.kind());
    let cut = text.chars().count() > SHOWN;
    let mut start: String = text.chars().take(SHOWN).collect();
    if cut {
        start.push('…');
    }
    tr!("{value} ({kind})", value = start, kind = kind)
}

/// A press that gives `answer` to the question `number`.
fn answers(
    view: &WeakEntity<AppView>,
    number: u64,
    answer: Answer,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
    let view = view.clone();
    move |_, window, cx| {
        // The view may be gone with its window.
        let _ = view.update(cx, |this, cx| {
            this.answer_sheet(number, answer, window, cx);
        });
    }
}

impl AppView {
    pub(in crate::app) fn wanted_of_writing(&self) -> Option<u64> {
        self.front.firestore.writing.sheet().map(Sheet::number)
    }

    fn sheet_of(&self, number: u64) -> Option<&Sheet> {
        let sheet = self.front.firestore.writing.sheet();
        sheet.filter(|sheet| sheet.number() == number)
    }

    fn answer_sheet(
        &mut self,
        number: u64,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let leaves = |this: &Self| match this.sheet_of(number) {
            Some(Sheet::Making(making)) => Some(making.leaving),
            _ => None,
        };
        let before = leaves(self);
        self.write(WriteDeed::Answer(number, answer), window, cx);
        // The buttons of the question whether to drop it are gone: typing goes on.
        if (before, leaves(self)) == (Some(true), Some(false))
            && let Some(id) = self.writing_id()
        {
            id.focus_handle(cx).focus(window, cx);
        }
    }

    /// The title, what is said under it, and the tone.
    pub(in crate::app) fn writing_words(&self, number: u64) -> (String, String, Tone) {
        let Some(sheet) = self.sheet_of(number) else {
            return Default::default();
        };
        match sheet {
            Sheet::Review(review) => (
                tr!("Save {document}?", document = last_of(&review.path)),
                tr!(
                    "This is what is sent: {numbers}.",
                    numbers = in_numbers(&review.diff)
                ),
                Tone::Neutral,
            ),
            Sheet::Question(question) => Self::question_words(question),
            Sheet::Meanwhile { edit, .. } => {
                let edit = self.front.firestore.writing.edit(*edit);
                let name = edit.map_or("", |edit| edit.spot().id());
                let there = edit
                    .and_then(Edit::meanwhile)
                    .is_some_and(|meanwhile| meanwhile.now.is_some());
                if there {
                    (
                        tr!("{document} changed while you edited it", document = name),
                        tr!(
                            "Someone else saved it after it was read. Nothing of yours was sent. \
                             Choose what the document is to be."
                        ),
                        Tone::Warning,
                    )
                } else {
                    (
                        tr!(
                            "{document} was deleted while you edited it",
                            document = name
                        ),
                        tr!(
                            "Nothing of yours was sent. You can create the document again with \
                             your version, or let it go."
                        ),
                        Tone::Warning,
                    )
                }
            }
            Sheet::Differs(differs) => Self::differs_words(differs),
            Sheet::Making(making) => match &making.holds {
                Holds::Typed(_) => (
                    tr!(
                        "Create a document in {collection}",
                        collection = making.at.id()
                    ),
                    String::new(),
                    Tone::Neutral,
                ),
                Holds::CopyOf(of) => (
                    tr!("Duplicate {document}", document = of.id()),
                    tr!(
                        "Its fields are read again and written to a new document beside it. \
                         Collections below it are not copied."
                    ),
                    Tone::Neutral,
                ),
            },
        }
    }

    fn question_words(question: &Question) -> (String, String, Tone) {
        let count = question.paths.len();
        let name = question.paths.first().map_or("", |path| last_of(path));
        let title = match question.what {
            What::Save => tr!("Save {document}?", document = name),
            What::Overwrite => tr!("Overwrite {document}?", document = name),
            What::Create => tr!("Create {document}?", document = name),
            What::Duplicate => tr!("Create the copy {document}?", document = name),
            What::Delete if count == 1 => tr!("Delete {document}?", document = name),
            What::Delete => tr!(
                one: "Delete {count} document?",
                other: "Delete {count} documents?",
                count = count
            ),
            What::Undo => tr!(
                one: "Undo the change of {count} document?",
                other: "Undo the change of {count} documents?",
                count = count
            ),
        };
        let text = match question.what {
            What::Overwrite => {
                tr!("The whole document becomes your version. What others changed in it is lost.")
            }
            _ => String::new(),
        };
        let tone = match question.what {
            What::Delete | What::Overwrite => Tone::Danger,
            What::Save | What::Undo => Tone::Warning,
            What::Create | What::Duplicate => Tone::Neutral,
        };
        (title, text, tone)
    }

    fn differs_words(differs: &Differs) -> (String, String, Tone) {
        let count = differs.all.len();
        if differs.is_fixed() {
            return (
                tr!("This change cannot be undone any more"),
                tr!(
                    "Nothing was undone. A field that the change wrote was inside a map, and \
                     others have put another value in the place of that map. Undoing would remove \
                     what they wrote. Edit the document by hand if you want the old value back."
                ),
                Tone::Warning,
            );
        }
        if differs.undoes.is_some() {
            return (
                tr!("It changed again since"),
                tr!(
                    one: "Nothing was undone: {count} document is not as the change left it. \
                          Undoing it all the same puts back what the change wrote, and loses \
                          what others wrote there since.",
                    other: "Nothing was undone: {count} documents are not as the change left \
                            them. Undoing it all the same puts back what the change wrote, and \
                            loses what others wrote there since.",
                    count = count
                ),
                Tone::Warning,
            );
        }
        if differs.several {
            return (
                tr!("Nothing was deleted"),
                tr!(
                    one: "{count} of the documents changed after it was read. Refresh the \
                          collection, look at it, then delete again.",
                    other: "{count} of the documents changed after they were read. Refresh the \
                            collection, look at them, then delete again.",
                    count = count
                ),
                Tone::Warning,
            );
        }
        (
            tr!("It changed after it was read"),
            tr!(
                "Nothing was deleted: the document is not the one you were looking at any more. \
                 This is what became of it."
            ),
            Tone::Warning,
        )
    }

    /// The controls of the question, what has the focus first, and what is listened to.
    pub(in crate::app) fn writing_inputs(
        &self,
        number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Inputs, Option<FocusHandle>, Vec<Subscription>) {
        let mut inputs = Inputs::default();
        let mut events = Vec::new();
        let mut first = None;
        let Some(sheet) = self.sheet_of(number) else {
            return (inputs, first, events);
        };
        let mut compare = |title: String, names, diff: &RecordDiff, this: &DatabaseName| {
            let (diff, this) = (diff.clone(), this.clone());
            inputs
                .diffs
                .push(cx.new(|_| Differences::new(title, names, diff, this)));
        };
        match sheet {
            Sheet::Review(review) => {
                compare(tr!("What is changed"), mine(), &review.diff, &review.this);
            }
            Sheet::Question(question) => {
                if let Some(diff) = &question.diff {
                    compare(tr!("What is changed"), mine(), diff, &question.this);
                }
                if question.asks == Asks::Project {
                    let label = tr!(
                        "Type the project ID {project} to confirm",
                        project = question.target.project.as_str()
                    );
                    let field = cx.new(|cx| TextField::new(label, window, cx).mono());
                    events.push(cx.subscribe_in(
                        &field,
                        window,
                        move |this, field, event, window, cx| match event {
                            field::Event::Changed => {
                                let text = field.read(cx).value().to_owned();
                                this.front.firestore.writing.type_project(text);
                                this.settle(window, cx);
                            }
                            field::Event::Submitted => {
                                this.answer_sheet(number, Answer::Yes, window, cx);
                            }
                            _ => {}
                        },
                    ));
                    first = Some(field.focus_handle(cx));
                    inputs.project = Some(field);
                }
            }
            Sheet::Meanwhile { edit, .. } => {
                let edit = self.front.firestore.writing.edit(*edit);
                if let Some(edit) = edit
                    && let Some(Meanwhile { now: Some(now), .. }) = edit.meanwhile()
                {
                    let diff = diff_fields(Some(&edit.opened().fields), Some(&now.fields));
                    let title = tr!("What others changed");
                    compare(title, theirs(), &diff, &edit.this());
                }
            }
            Sheet::Differs(differs) => {
                for both in differs.all.iter().take(COMPARED) {
                    let title = if both.is_fixed {
                        tr!("{path}: it cannot be put back", path = both.path.as_str())
                    } else if both.now.is_some() && differs.undoes.is_some() {
                        tr!(
                            "{path}: before the change, and now",
                            path = both.path.as_str()
                        )
                    } else if both.now.is_some() {
                        both.path.clone()
                    } else {
                        tr!(
                            "{path}: it is not there any more",
                            path = both.path.as_str()
                        )
                    };
                    let undoes = differs.undoes.is_some();
                    let names = if undoes { undoing() } else { theirs() };
                    compare(title, names, &between(both), &differs.this);
                }
            }
            Sheet::Making(making) => {
                let field = cx.new(|cx| {
                    TextField::new(tr!("Document ID"), window, cx)
                        .mono()
                        .text(making.id.clone())
                });
                events.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this, field, event, window, cx| match event {
                        field::Event::Changed => {
                            let text = field.read(cx).value().to_owned();
                            if let Some(making) = this.front.firestore.writing.making_mut() {
                                making.set_id(text);
                            }
                            this.settle(window, cx);
                        }
                        field::Event::Submitted => {
                            this.answer_sheet(number, Answer::Yes, window, cx);
                        }
                        _ => {}
                    },
                ));
                first = Some(field.focus_handle(cx));
                inputs.id = Some(field);
                if let Holds::Typed(drafts) = &making.holds {
                    let drafts = drafts.clone();
                    let editor = cx.new(|cx| FieldsEditor::new(drafts, window, cx));
                    events.push(cx.subscribe(&editor, |_, _, event: &fields::Event, cx| {
                        // Following a reference would leave the dialog.
                        if *event == fields::Event::Changed {
                            cx.notify();
                        }
                    }));
                    inputs.fields = Some(editor);
                }
            }
        }
        (inputs, first, events)
    }

    /// Shows in the fields what the state says of them, and lets nothing be typed while it is
    /// sent.
    pub(in crate::app) fn sync_writing_inputs(&self, inputs: &Inputs, cx: &mut Context<Self>) {
        match self.front.firestore.writing.sheet() {
            Some(Sheet::Question(question)) => {
                if let Some(field) = &inputs.project {
                    let wrong = question
                        .wrong
                        .then(|| SharedString::from(tr!("This is not the ID of the project.")));
                    field.update(cx, |field, cx| field.set_error(wrong, cx));
                }
            }
            Some(Sheet::Making(making)) => {
                let closed = (!making.is_open()).then(|| {
                    if making.is_sending() {
                        tr!("Wait until it is created.")
                    } else {
                        tr!("It is not known yet whether it was created.")
                    }
                });
                if let Some(field) = &inputs.id {
                    let (id, wrong) = (making.id.clone(), making.wrong_id.clone());
                    let usable = closed
                        .clone()
                        .map_or(Use::Ready, |reason| Use::Disabled(reason.into()));
                    field.update(cx, |field, cx| {
                        if field.value() != id {
                            field.set(id, cx);
                        }
                        field.set_error(wrong.map(Into::into), cx);
                        field.set_usable(usable, cx);
                    });
                }
                if let Some(fields) = &inputs.fields {
                    fields.update(cx, |fields, cx| fields.sync(closed, cx));
                }
            }
            _ => {}
        }
    }

    // ----- drawing ------------------------------------------------------------------------------

    /// Where a change goes: the connection, its environment, the project and the database.
    fn goes_to(target: &Target, theme: &Theme) -> Div {
        let c = theme.colors;
        let place = tr!(
            "Project {project}, database {database}",
            project = target.project.as_str(),
            database = target.database.as_str()
        );
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.space.s)
            .child(say(&target.name, Type::Button, c.text, theme))
            .child(environment_tag(target.environment))
            .when(target.emulator, |el| {
                el.child(say(
                    &tr!("Emulator"),
                    Type::Caption,
                    c.text_secondary,
                    theme,
                ))
            })
            .child(say(&place, Type::Caption, c.text_secondary, theme))
    }

    /// The documents that a question is about, by their paths.
    fn named_paths(paths: &[String], theme: &Theme) -> Div {
        let c = theme.colors;
        let more = paths.len().saturating_sub(NAMED);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xxs)
            .children(
                paths
                    .iter()
                    .take(NAMED)
                    .map(|path| say(path, Type::MonoSmall, c.text, theme).w_full()),
            )
            .when(more > 0, |el| {
                let said = tr!(one: "and {count} more", other: "and {count} more", count = more);
                el.child(say(&said, Type::Caption, c.text_secondary, theme))
            })
    }

    /// The content of the question, and its buttons: the one that sends is the last.
    pub(in crate::app) fn writing_layer(
        &self,
        number: u64,
        inputs: &Inputs,
        cancel: &FocusHandle,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<AnyElement>) {
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.m);
        let Some(sheet) = self.sheet_of(number) else {
            return (body, Vec::new());
        };
        let view = &cx.entity().downgrade();
        let back = |label: String| {
            Button::new("cancel", label)
                .focus(cancel.clone())
                .on_click(answers(view, number, Answer::No))
        };
        let yes = |label: String| {
            Button::new("confirm", label)
                .kind(Look::Primary)
                .on_click(answers(view, number, Answer::Yes))
        };
        let diffs = inputs.diffs.clone();
        match sheet {
            Sheet::Review(review) => (
                body.child(Self::goes_to(&review.target, theme))
                    .child(Self::named_paths(std::slice::from_ref(&review.path), theme))
                    .children(diffs),
                vec![
                    back(tr!("Go on editing")).into_any_element(),
                    yes(tr!("Save")).into_any_element(),
                ],
            ),
            Sheet::Question(question) => {
                Self::question_layer(question, inputs, body, back(tr!("Cancel")), view, theme)
            }
            Sheet::Meanwhile { edit, target, .. } => {
                let edit = self.front.firestore.writing.edit(*edit);
                let Some((edit, meanwhile)) = edit.and_then(|it| Some((it, it.meanwhile()?)))
                else {
                    return (body, vec![back(tr!("Close")).into_any_element()]);
                };
                let body = body
                    .child(Self::goes_to(target, theme))
                    .child(Self::named_paths(&[edit.path().format()], theme));
                self.meanwhile_layer(number, edit, meanwhile, inputs, body, back, theme, cx)
            }
            Sheet::Differs(differs) => {
                let left = differs.all.len().saturating_sub(COMPARED);
                let body = body
                    .child(Self::goes_to(&differs.target, theme))
                    .children(diffs)
                    .when(left > 0, |el| {
                        let said =
                            tr!(one: "and {count} more", other: "and {count} more", count = left);
                        el.child(say(
                            &said,
                            Type::Caption,
                            theme.colors.text_secondary,
                            theme,
                        ))
                    });
                if differs.several || differs.is_fixed() {
                    return (body, vec![back(tr!("Close")).into_any_element()]);
                }
                let label = if differs.undoes.is_some() {
                    tr!("Undo it all the same")
                } else {
                    tr!("Delete the new version")
                };
                (
                    body,
                    vec![
                        back(tr!("Leave it as it is")).into_any_element(),
                        yes(label).kind(Look::Danger).into_any_element(),
                    ],
                )
            }
            Sheet::Making(making) => self.making_layer(making, inputs, body, cancel, theme, cx),
        }
    }

    fn question_layer(
        question: &Question,
        inputs: &Inputs,
        body: Div,
        back: Button,
        view: &WeakEntity<Self>,
        theme: &Theme,
    ) -> (Div, Vec<AnyElement>) {
        let count = question.paths.len();
        let label = match question.what {
            What::Save => tr!("Save"),
            What::Overwrite => tr!("Overwrite"),
            What::Create | What::Duplicate => tr!("Create"),
            What::Delete if count == 1 => tr!("Delete the document"),
            What::Delete => tr!(
                one: "Delete {count} document",
                other: "Delete {count} documents",
                count = count
            ),
            What::Undo => tr!("Undo the change"),
        };
        let grave = matches!(question.what, What::Delete | What::Overwrite | What::Undo);
        let confirm =
            Button::new("confirm", label).kind(if grave { Look::Danger } else { Look::Primary });
        let untyped = question.asks == Asks::Project && question.typed != question.target.project;
        let confirm = if untyped {
            confirm.disabled(tr!("Type the project ID first."))
        } else {
            confirm.on_click(answers(view, question.number, Answer::Yes))
        };
        let lines = question.lines.iter().enumerate().map(|(at, line)| {
            say(line, Type::Small, theme.colors.text, theme)
                .id(("line", at))
                .w_full()
        });
        let body = body
            .child(Self::goes_to(&question.target, theme))
            .child(Self::named_paths(&question.paths, theme))
            .children(lines)
            .children(inputs.diffs.clone())
            .children(inputs.project.clone());
        (
            body,
            vec![back.into_any_element(), confirm.into_any_element()],
        )
    }

    #[allow(clippy::too_many_arguments, reason = "the parts of one question")]
    fn meanwhile_layer(
        &self,
        number: u64,
        edit: &Edit,
        meanwhile: &Meanwhile,
        inputs: &Inputs,
        body: Div,
        back: impl Fn(String) -> Button,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<AnyElement>) {
        let view = &cx.entity().downgrade();
        let discard = Button::new("discard-mine", tr!("Discard my changes")).on_click(answers(
            view,
            number,
            Answer::Discard,
        ));
        let later = back(tr!("Decide later"));
        if meanwhile.now.is_none() {
            let again = Button::new("confirm", tr!("Create it again"))
                .kind(Look::Primary)
                .on_click(answers(view, number, Answer::Yes));
            let actions = [later, discard, again].map(IntoElement::into_any_element);
            return (body, actions.into());
        }
        let this = edit.this();
        let sides = meanwhile.sides.iter().enumerate();
        let sides: Vec<AnyElement> = sides
            .map(|(at, side)| self.side(number, at, side, &this, theme, cx))
            .collect();
        let overwrite = Button::new("overwrite", tr!("Overwrite with mine"))
            .kind(Look::Danger)
            .on_click(answers(view, number, Answer::Overwrite));
        let both = Button::new("confirm", tr!("Apply my changes to it")).kind(Look::Primary);
        let both = if meanwhile.is_settled() {
            both.on_click(answers(view, number, Answer::Yes))
        } else {
            both.disabled(tr!("Choose a side for each field that both changed."))
        };
        let actions = [later, discard, overwrite, both].map(IntoElement::into_any_element);
        let heading = tr!("What you changed");
        let body = body
            .child(
                div()
                    .id("your-changes")
                    .semantics(Role::Group, heading.clone(), States::default())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .child(say(&heading, Type::Button, theme.colors.text, theme))
                    .children(sides),
            )
            .children(inputs.diffs.clone());
        (body, actions.into())
    }

    /// A field that the user changed, beside what became of it meanwhile.
    fn side(
        &self,
        number: u64,
        at: usize,
        side: &Side,
        this: &DatabaseName,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let path = inert(&side.path.format()).0;
        let mut rows = vec![
            (
                tr!("As it was read"),
                shown_value(side.before.as_ref(), this),
                Type::MonoSmall,
            ),
            (
                tr!("Yours"),
                shown_value(side.mine.as_ref(), this),
                Type::MonoSmall,
            ),
        ];
        if side.both {
            rows.push((
                tr!("Now"),
                shown_value(side.theirs.as_ref(), this),
                Type::MonoSmall,
            ));
        }
        let choice = if side.both {
            let chosen = side.pick.map(|pick| usize::from(pick == Pick::Theirs));
            let items = vec![
                Item::new("mine", tr!("Take yours")),
                Item::new("theirs", tr!("Leave what is there")),
            ];
            let name = tr!("Which {field}", field = path.as_str());
            Choice::radios("side", name, items, chosen)
                .on_choose(
                    cx.processor(move |this: &mut Self, chosen: usize, window, cx| {
                        let pick = if chosen == 0 {
                            Pick::Mine
                        } else {
                            Pick::Theirs
                        };
                        this.answer_sheet(number, Answer::Take(at, pick), window, cx);
                    }),
                )
                .into_any_element()
        } else {
            say(
                &tr!("Only you changed it: yours is taken."),
                Type::Caption,
                c.text_secondary,
                theme,
            )
            .into_any_element()
        };
        let stacked = self.class == LayoutClass::Compact;
        div()
            .id(id_of("side", &at.to_string()))
            .semantics(Role::Group, path.clone(), States::default())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .child(say(&path, Type::Mono, c.text, theme))
            .child(facts(&rows, stacked, theme))
            .child(choice)
            .into_any_element()
    }

    fn making_layer(
        &self,
        making: &Making,
        inputs: &Inputs,
        body: Div,
        cancel: &FocusHandle,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<AnyElement>) {
        let c = theme.colors;
        let view = &cx.entity().downgrade();
        let number = making.number;
        let typed = match &making.holds {
            Holds::Typed(drafts) => Some(drafts.borrow().verdict().clone()),
            Holds::CopyOf(_) => None,
        };
        let fault = typed.as_ref().and_then(|verdict| verdict.fault.clone());
        let label = if typed.is_some() {
            tr!("Create")
        } else {
            tr!("Duplicate")
        };
        let confirm = Button::new("confirm", label).kind(Look::Primary);
        let confirm = if making.is_sending() {
            confirm.usable(Use::Busy)
        } else if making.is_unknown().is_some() {
            confirm.disabled(tr!("It is not known yet whether it was created."))
        } else if making.leaving {
            confirm.disabled(tr!("Answer first whether to drop what you typed."))
        } else if let Some(fault) = &fault {
            confirm.disabled(fault.said.clone())
        } else {
            confirm.on_click(answers(view, number, Answer::Yes))
        };
        let back = Button::new("cancel", tr!("Cancel")).focus(cancel.clone());
        let back = if making.is_sending() {
            back.disabled(tr!("Wait until it is created."))
        } else {
            back.on_click(answers(view, number, Answer::No))
        };
        let small = |id: &'static str, label: String, answer: Answer| {
            Button::new(id, label)
                .height(Height::Compact)
                .on_click(answers(view, number, answer))
        };
        let leaving = making.leaving.then(|| {
            let actions = vec![
                small("go-on", tr!("Go on"), Answer::No).into_any_element(),
                small("drop", tr!("Drop it"), Answer::Discard)
                    .kind(Look::Danger)
                    .into_any_element(),
            ];
            let said = if making.is_unknown().is_some() {
                tr!(
                    "It is not known whether the document was created. Close this all the same? \
                     What you typed is dropped."
                )
            } else {
                tr!("Drop what you typed? No document is created.")
            };
            banner("leaving", Status::Warning, &said, actions, theme)
        });
        let check = match making.is_unknown() {
            Some(false) => {
                vec![small("check", tr!("Read it to find out"), Answer::Check).into_any_element()]
            }
            _ => Vec::new(),
        };
        let problem = making
            .problem
            .as_ref()
            .map(|problem| failure("not-created", problem, check, theme));
        let checking = (making.is_unknown() == Some(true))
            .then(|| loading("checking", &tr!("Reading the document"), theme));
        let exists = making.exists.clone().map(|spot| {
            Button::new("open-existing", tr!("Open the document that has this ID"))
                .icon(Icon::ExternalLink)
                .tip(tr!("It opens in a tab behind this"))
                .height(Height::Compact)
                .on_click(self.on(read(Reading::OpenInNewTab(spot)), cx))
        });
        let at = making.at.path().unwrap_or_default().to_owned();
        let id = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.xs)
            .children(inputs.id.clone())
            .when(making.is_open(), |el| {
                el.child(
                    small("new-id", tr!("Generate another ID"), Answer::NewId)
                        .icon(Icon::RefreshCw)
                        .kind(Look::Quiet),
                )
            })
            .children(exists);
        let fields = inputs.fields.clone().map(|fields| {
            let form = match &making.holds {
                Holds::Typed(drafts) => drafts.borrow().form(),
                Holds::CopyOf(_) => Form::Fields,
            };
            let editor = fields.clone();
            let forms = Choice::segments(
                "edit-as",
                tr!("Edit as"),
                vec![
                    Item::new("fields", tr!("Fields")).icon(Icon::ListTree),
                    Item::new("json", tr!("JSON")).icon(Icon::Braces),
                ],
                usize::from(form == Form::Json),
            )
            .on_choose(cx.processor(move |_: &mut Self, at: usize, window, cx| {
                let form = if at == 0 { Form::Fields } else { Form::Json };
                editor.update(cx, |editor, cx| editor.switch(form, window, cx));
            }));
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .children(making.is_open().then_some(forms))
                .child(
                    div()
                        .w_full()
                        .h(px(theme.widths.list_height))
                        .rounded(theme.radius_control)
                        .border(theme.hairline)
                        .border_color(c.border)
                        .overflow_hidden()
                        .child(fields),
                )
        });
        let fault = fault
            .filter(|_| making.is_open())
            .map(|fault| say(&fault.said, Type::Caption, c.danger, theme));
        let body = body
            .children(leaving)
            .child(Self::goes_to(&making.target, theme))
            .child(say(
                &tr!("In the collection {path}", path = at),
                Type::Small,
                c.text_secondary,
                theme,
            ))
            .children(problem)
            .children(checking)
            .child(id)
            .children(fields)
            .children(fault);
        (
            body,
            vec![back.into_any_element(), confirm.into_any_element()],
        )
    }

    // ----- leaving ------------------------------------------------------------------------------

    pub(in crate::app) fn leaving_words(&self) -> (String, String, Tone) {
        let Some(leaving) = self.front.leaving() else {
            return Default::default();
        };
        if leaving.drops() {
            return (
                tr!("Discard your changes?"),
                tr!("What you typed is not saved, and cannot be brought back."),
                Tone::Danger,
            );
        }
        let title = if leaving.quits() {
            tr!("Close FireCraft with changes that are not saved?")
        } else {
            tr!("Leave changes that are not saved?")
        };
        (title, String::new(), Tone::Warning)
    }

    pub(in crate::app) fn answer_leaving(
        &mut self,
        number: u64,
        answer: Leave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.front.answer_leaving(number, answer);
        self.settle(window, cx);
    }

    pub(in crate::app) fn leaving_layer(
        &self,
        number: u64,
        cancel: &FocusHandle,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Vec<AnyElement>) {
        let c = theme.colors;
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.space.m);
        let Some(leaving) = self.front.leaving() else {
            return (body, Vec::new());
        };
        let answer = |answer: Leave, cx: &Context<Self>| -> Click {
            Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.answer_leaving(number, answer, window, cx);
            }))
        };
        let named = self.front.left_behind().into_iter().map(|named| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(say(&named.path, Type::MonoSmall, c.text, theme))
                .children(
                    named
                        .note
                        .map(|note| say(&note, Type::Caption, c.text_secondary, theme)),
                )
        });
        let named: Vec<Div> = named.collect();
        let new = leaving
            .new
            .then(|| say(&tr!("A new document"), Type::Small, c.text, theme));
        let waits = self.front.only_waits();
        let waiting = (leaving.waits || waits).then(|| {
            loading(
                "waiting",
                &tr!("Waiting until what was sent is answered"),
                theme,
            )
        });
        let body = body.children(named).children(new).children(waiting);
        let stay = Button::new("cancel", tr!("Stay"))
            .focus(cancel.clone())
            .on_click(answer(Leave::Stay, cx));
        let mut actions = vec![stay.into_any_element()];
        if waits {
            if leaving.quits() {
                actions.push(
                    Button::new("discard", tr!("Close without waiting"))
                        .kind(Look::Danger)
                        .on_click(answer(Leave::Discard, cx))
                        .into_any_element(),
                );
            } else if !leaving.waits {
                actions.push(
                    Button::new("confirm", tr!("Go on once it is saved"))
                        .kind(Look::Primary)
                        .on_click(answer(Leave::Save, cx))
                        .into_any_element(),
                );
            }
            return (body, actions);
        }
        actions.push(
            Button::new("discard", tr!("Discard the changes"))
                .kind(Look::Danger)
                .on_click(answer(Leave::Discard, cx))
                .into_any_element(),
        );
        if !leaving.drops() {
            let save = Button::new("confirm", tr!("Save")).kind(Look::Primary);
            actions.push(
                match self.front.why_not_saved() {
                    Some(reason) => save.disabled(reason),
                    None => save.on_click(answer(Leave::Save, cx)),
                }
                .into_any_element(),
            );
        }
        (body, actions)
    }
}
