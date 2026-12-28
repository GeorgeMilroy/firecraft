//! The questions about changes of documents: what a save changes, the confirmation of a change,
//! two versions of a document side by side, a new document, and leaving what is not saved
//! (FS-080, FS-088, FS-090, FS-091, FS-161, SEC-052, UX-114, UX-365).
//!
//! A question has a number, and every answer names it: a press on what was drawn before another
//! question took its place answers nothing.

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Map};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::drafts::Form;
use firecraft_ui_core::app::front::firestore::edit::{Edit, Meanwhile};
use firecraft_ui_core::app::front::firestore::many::{Doing, are_apart, below_document};
use firecraft_ui_core::app::front::firestore::versions::{Both, Pick, Side};
use firecraft_ui_core::app::front::firestore::way::Way;
use firecraft_ui_core::app::front::firestore::writing::{
    Answer, Asks, Differs, Done, Holds, Making, Named, Passing, Question, Sheet, Target, What,
    WriteDeed, in_numbers,
};
use firecraft_ui_core::app::front::leaving::Leave;
use firecraft_ui_core::data_views::compared::Compared;
use firecraft_ui_core::data_views::diff::{RecordDiff, apply, diff_fields};
use firecraft_ui_core::data_views::value;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable as _, Role,
    SharedString, Subscription, WeakEntity, Window, div, px,
};

use super::super::super::AppView;
use super::super::super::parts::{
    banner, environment_tag, failure, id_of, loading, say, short, whole, whole_of,
};
use super::super::tab::read;
use super::Click;
use crate::components::Use;
use crate::components::button::{Button, Height, Kind as Look};
use crate::components::choice::{Choice, Item};
use crate::components::compared::Versions;
use crate::components::diff::Differences;
use crate::components::field::{self, Breaks, TextField};
use crate::components::fields::{self, FieldsEditor};
use crate::components::paths::Paths;
use crate::components::tag::Tone;
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// How many documents a question names one below the other. More are in a list that scrolls.
pub(super) const NAMED: usize = 10;
/// How many changes are named that are passed over for an earlier one.
const PASSED: usize = 20;

/// What the open question keeps while it is open.
#[derive(Default)]
pub(in crate::app) struct Inputs {
    /// The project's ID, typed to confirm.
    project: Option<Entity<TextField>>,
    /// The ID of a new document.
    id: Option<Entity<TextField>>,
    /// The name of the collection that begins with the document.
    collection: Option<Entity<TextField>>,
    fields: Option<Entity<FieldsEditor>>,
    diffs: Vec<Entity<Differences>>,
    /// The versions of each field that the user changed in a document that others changed.
    sides: Vec<Entity<Versions>>,
    /// The lists of the documents that a question is about, where they are many: one, or one for
    /// each change that it names.
    named: Vec<Option<Entity<Paths>>>,
    /// Those of a change of a field in several documents.
    many: Option<super::many::Inputs>,
}

impl Inputs {
    pub(in crate::app) fn id(&self) -> Option<Entity<TextField>> {
        self.id.clone()
    }
}

/// The names of the two versions: the one that a change is made on, and the user's.
fn mine(over: bool) -> [SharedString; 2] {
    let before = if over {
        tr!("As it is now")
    } else {
        tr!("As it was read")
    };
    [before.into(), tr!("Your version").into()]
}

fn theirs() -> [SharedString; 2] {
    [tr!("Before").into(), tr!("Now").into()]
}

/// The list of the documents at `paths`, when they are more than are drawn one below the other.
pub(super) fn listed(paths: &[String], cx: &mut App) -> Option<Entity<Paths>> {
    let count = paths.len();
    (count > NAMED).then(|| {
        let name = tr!(one: "{count} document", other: "All {count} documents", count = count);
        cx.new(|cx| Paths::new(name, paths, cx))
    })
}

/// Whether something of the document is gone after `diff`.
fn removes(diff: &RecordDiff) -> bool {
    diff.changes.counts().removed > 0
}

/// How two versions of a document differ.
fn between(both: &Both) -> (RecordDiff, [Option<Map>; 2]) {
    let fields = |version: &Option<_>| {
        version.as_ref().map(
            |it: &firecraft_ui_core::app::front::firestore::versions::Version| it.fields.clone(),
        )
    };
    let (before, now) = (fields(&both.before), fields(&both.now));
    (diff_fields(before.as_ref(), now.as_ref()), [before, now])
}

/// The versions `both` in the question about `differs`, of which they are the one at `at`.
fn compare((at, both): (usize, &Both), differs: &Differs) -> Differences {
    let path = value::inert(&both.path).0;
    let way = differs.undoes.as_ref().map(Done::way);
    let title = match way {
        Some(way) if both.fixed.is_some() => way.compares_fixed(&path),
        _ if both.now.is_none() => tr!("{path}: it is not there any more", path = path),
        Some(way) => way.compares(&path),
        None => path,
    };
    let names = way.map_or_else(theirs, |way| way.versions().map(Into::into));
    let (diff, [before, now]) = between(both);
    let shown = Differences::new(title, names, diff, differs.this.clone());
    if differs.all.len() == 1 {
        return shown.whole(before, now);
    }
    // Among several the first one holds the choice for all of them.
    shown.follows(at > 0)
}

/// What became of a field that the user changed.
fn versions_of(side: &Side, this: &DatabaseName) -> Versions {
    let mut names = vec![tr!("As it was read").into(), tr!("Yours").into()];
    let mut values = vec![side.before.as_ref(), side.mine.as_ref()];
    if side.both {
        names.push(tr!("Now").into());
        values.push(side.theirs.as_ref());
    }
    Versions::new(names, Compared::new(&values, this))
}

/// The changes that `passing` names, in the order they are drawn.
fn passing_named(passing: &Passing) -> impl Iterator<Item = &Named> {
    let skipped = passing.skipped.iter().take(PASSED);
    skipped.map(|(named, _)| named).chain(&passing.next)
}

/// A press that gives `answer` to the question `number`.
pub(super) fn answers(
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
            // The second of two quick presses on "Go on" is not one that creates it.
            if let Some(shown) = &self.dialog {
                shown.dialog.update(cx, |dialog, cx| dialog.wait_again(cx));
            }
        }
    }

    /// The title, what is said under it, and the tone.
    pub(in crate::app) fn writing_words(&self, number: u64) -> (String, String, Tone) {
        let Some(sheet) = self.sheet_of(number) else {
            return Default::default();
        };
        match sheet {
            Sheet::Review(review) => (
                tr!("Save {document}?", document = short(&review.path)),
                tr!(
                    "This is what is sent: {numbers}.",
                    numbers = in_numbers(&review.diff)
                ),
                Tone::Neutral,
            ),
            Sheet::Question(question) => Self::question_words(question),
            Sheet::Meanwhile { edit, .. } => {
                let edit = self.front.firestore.writing.edit(*edit);
                let name = edit.map_or_else(String::new, |edit| short(edit.spot().id()));
                let Some(meanwhile) = edit.and_then(Edit::meanwhile) else {
                    return Default::default();
                };
                let title = if meanwhile.now.is_some() {
                    tr!("{document} changed while you edited it", document = name)
                } else {
                    tr!(
                        "{document} was deleted while you edited it",
                        document = name
                    )
                };
                (title, meanwhile.question(), Tone::Warning)
            }
            Sheet::Differs(differs) => Self::differs_words(differs),
            Sheet::Many(many) => super::many::words(many),
            Sheet::Passing(passing) => Self::passing_words(passing),
            Sheet::Replacing(replacing) => self.replacing_words(replacing),
            Sheet::Making(making) if making.collection.is_some() => (
                tr!("Add a collection"),
                tr!(
                    "A collection exists only while it holds a document, so it begins with its \
                     first one."
                ),
                Tone::Neutral,
            ),
            Sheet::Making(making) => match &making.holds {
                Holds::Typed(_) => (
                    tr!(
                        "Create a document in {collection}",
                        collection = short(making.at.id())
                    ),
                    String::new(),
                    Tone::Neutral,
                ),
                Holds::CopyOf(of) => (
                    tr!("Duplicate {document}", document = short(of.id())),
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
        let name = question
            .paths
            .first()
            .map_or_else(String::new, |path| short(path));
        let title = match question.what {
            _ if question.asks == Asks::Read => tr!(
                one: "Make {count} read first?",
                other: "Make {count} reads first?",
                count = question.reads.unwrap_or_default()
            ),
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
            What::Field(doing) => super::many::question_words(doing, count),
            What::Back(way) => way.question(count),
        };
        let text = match question.what {
            What::Overwrite => {
                tr!("The whole document becomes your version. What others changed in it is lost.")
            }
            What::Delete | What::Field(_) if are_apart(&question.paths) => tr!(
                one: "It applies to the {count} selected path.",
                other: "It applies to each of the {count} selected paths, which are of different \
                        collections.",
                count = count
            ),
            What::Delete | What::Field(_) if count > 1 => below_document(&question.paths)
                .map_or_else(String::new, |place| super::many::all_of(&place)),
            _ => String::new(),
        };
        let tone = match question.what {
            _ if question.asks == Asks::Read => Tone::Warning,
            What::Field(Doing::Add) => Tone::Neutral,
            What::Delete | What::Overwrite | What::Field(_) => Tone::Danger,
            What::Save | What::Back(_) => Tone::Warning,
            What::Create | What::Duplicate => Tone::Neutral,
        };
        (title, text, tone)
    }

    fn differs_words(differs: &Differs) -> (String, String, Tone) {
        let count = differs.all.len();
        if let Some(way) = differs.undoes.as_ref().map(Done::way) {
            let (title, text) = if differs.is_fixed() {
                {
                    let why = differs.all.iter().find_map(|both| both.fixed);
                    way.fixed(why, differs.unsure)
                }
            } else if differs.retries() {
                let (title, text) = way.raced();
                let unsure = differs.unsure.then(|| way.unsure());
                (unsure.unwrap_or(title), text)
            } else if differs.unsure {
                let count = count.saturating_add(differs.kept());
                (way.unsure(), way.differs_unsure(count))
            } else {
                // Those that were decided about before are other ones now too.
                let count = count.saturating_add(differs.kept());
                (tr!("It changed again since"), way.differs(count))
            };
            return (title, text, Tone::Warning);
        }
        if differs.unsure {
            return Self::unsure_words(differs, count);
        }
        if differs.field.is_some() {
            return (
                tr!("Nothing was changed"),
                tr!(
                    one: "{count} of the documents changed after it was read. Refresh the \
                          collection, look at it, then begin again.",
                    other: "{count} of the documents changed after they were read. Refresh the \
                            collection, look at them, then begin again.",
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

    /// The same when no answer came, and the documents do not tell whether it was done.
    fn unsure_words(differs: &Differs, count: usize) -> (String, String, Tone) {
        if differs.field.is_some() {
            return (
                tr!("It is not known whether anything was changed"),
                tr!(
                    one: "No answer came, and {count} of the documents is not as the change would \
                          have left it. Refresh the collection, look at it, then begin again.",
                    other: "No answer came, and {count} of the documents are not as the change \
                            would have left them. Refresh the collection, look at them, then \
                            begin again.",
                    count = count
                ),
                Tone::Warning,
            );
        }
        let text = if differs.several {
            tr!(
                one: "No answer came, and {count} of the documents is there now. Refresh the \
                      collection, look at it, then delete again.",
                other: "No answer came, and {count} of the documents are there now. Refresh the \
                        collection, look at them, then delete again.",
                count = count
            )
        } else {
            tr!(
                "No answer came, and the document that is there is not the one you were looking \
                 at any more. This is what became of it."
            )
        };
        (
            tr!("It is not known whether anything was deleted"),
            text,
            Tone::Warning,
        )
    }

    fn passing_words(passing: &Passing) -> (String, String, Tone) {
        let last = passing.skipped.first().map(|(last, _)| &last.done);
        let title = match (last, &passing.next) {
            (Some(last), _) if last.is_unanswered() => {
                tr!("It is not known what became of the last change")
            }
            (Some(last), _) if last.is_under_way() => tr!("The last change is still under way"),
            (Some(_), _) => tr!("The last change cannot be undone"),
            (None, Some(next)) => next.done.way().can_now(),
            (None, None) => tr!("There is no change to undo any more"),
        };
        let text = if passing.again {
            // An earlier one may have been undone from its notice meanwhile.
            tr!(
                "Something changed while this was open: this is how it is now. Nothing was undone \
                 from here."
            )
        } else {
            tr!("Nothing was undone. No earlier change is undone in its place by itself.")
        };
        (title, text, Tone::Warning)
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
        let mut differ =
            |title: String, names, diff: &RecordDiff, from: Option<&Map>, this: &DatabaseName| {
                let after = from.and_then(|from| apply(Some(from), diff));
                let shown = Differences::new(title, names, diff.clone(), this.clone());
                let shown = if after.is_some() {
                    shown.whole(from.cloned(), after)
                } else {
                    shown
                };
                inputs.diffs.push(cx.new(|_| shown));
            };
        match sheet {
            Sheet::Review(review) => {
                let names = mine(review.merges);
                let edit = self.front.firestore.writing.edit(review.edit);
                let from = edit.and_then(|edit| {
                    if review.merges {
                        Some(&edit.meanwhile()?.now.as_ref()?.fields)
                    } else {
                        Some(&edit.opened().fields)
                    }
                });
                let title = tr!("What is changed");
                differ(title, names, &review.diff, from, &review.this);
            }
            Sheet::Question(question) => {
                if let Some(diff) = &question.diff {
                    let names = mine(question.what == What::Overwrite);
                    let title = tr!("What is changed");
                    differ(title, names, diff, None, &question.this);
                }
                inputs.named = vec![listed(&question.paths, cx)];
                if question.asks == Asks::Project {
                    let label = tr!(
                        "Type the project ID {project} to confirm",
                        project = question.target.project.as_str()
                    );
                    let field =
                        cx.new(|cx| TextField::new(label, Breaks::of_path(), window, cx).mono());
                    events.push(cx.subscribe_in(
                        &field,
                        window,
                        move |this, field, event, window, cx| match event {
                            field::Event::Changed => {
                                let text = field.read(cx).value().to_owned();
                                this.front.firestore.writing.type_project(number, text);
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
                    && let Some(Meanwhile {
                        now: Some(now),
                        sides,
                        saved,
                        ..
                    }) = edit.meanwhile()
                {
                    let diff = diff_fields(Some(&edit.opened().fields), Some(&now.fields));
                    // What was saved, or may have been, is a part of it.
                    let title = if *saved == Some(false) {
                        tr!("What others changed")
                    } else {
                        tr!("What changed since it was read")
                    };
                    let from = Some(&edit.opened().fields);
                    differ(title, theirs(), &diff, from, &edit.this());
                    let sides = sides.iter().map(|side| versions_of(side, &edit.this()));
                    let sides: Vec<Versions> = sides.collect();
                    let sides = sides.into_iter().map(|versions| cx.new(|_| versions));
                    inputs.sides = sides.collect();
                }
            }
            Sheet::Differs(differs) => {
                let shown = differs.all.iter().enumerate().take(differs.shown);
                let shown = shown.map(|both| compare(both, differs));
                let shown: Vec<Differences> = shown.collect();
                let shown = shown.into_iter().map(|differences| cx.new(|_| differences));
                inputs.diffs = shown.collect();
            }
            Sheet::Replacing(_) => {}
            Sheet::Passing(passing) => {
                let named = passing_named(passing);
                inputs.named = named.map(|it| listed(&it.done.paths, cx)).collect();
            }
            Sheet::Many(many) => {
                let (many, focus, more) = self.many_inputs(many, window, cx);
                first = focus;
                events.extend(more);
                inputs.many = Some(many);
            }
            Sheet::Making(making) => {
                let field = cx.new(|cx| {
                    TextField::new(tr!("Document ID"), Breaks::of_path(), window, cx)
                        .mono()
                        .text(making.id.clone())
                });
                events.push(cx.subscribe_in(
                    &field,
                    window,
                    move |this, field, event, window, cx| match event {
                        field::Event::Changed => {
                            let text = field.read(cx).value().to_owned();
                            let writing = &mut this.front.firestore.writing;
                            if let Some(making) = writing.making_mut(number) {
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
                if let Some(name) = &making.collection {
                    let field = cx.new(|cx| {
                        TextField::new(tr!("Collection ID"), Breaks::of_path(), window, cx)
                            .mono()
                            .text(name.clone())
                    });
                    events.push(cx.subscribe_in(
                        &field,
                        window,
                        move |this, field, event, window, cx| match event {
                            field::Event::Changed => {
                                let text = field.read(cx).value().to_owned();
                                let writing = &mut this.front.firestore.writing;
                                if let Some(making) = writing.making_mut(number) {
                                    making.set_collection(text);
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
                    inputs.collection = Some(field);
                }
                if let Holds::Typed(drafts) = &making.holds {
                    let drafts = drafts.clone();
                    let editor = cx.new(|cx| FieldsEditor::new(drafts, window, cx).without_links());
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
    pub(in crate::app) fn sync_writing_inputs(
        &self,
        inputs: &mut Inputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.front.firestore.writing.sheet() {
            Some(Sheet::Differs(differs)) => {
                let shown = differs.all.iter().enumerate().take(differs.shown);
                for both in shown.skip(inputs.diffs.len()) {
                    let differences = compare(both, differs);
                    inputs.diffs.push(cx.new(|_| differences));
                }
            }
            Some(Sheet::Many(many)) => {
                if let Some(inputs) = &mut inputs.many {
                    Self::sync_many_inputs(many, inputs, window, cx);
                }
            }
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
                let usable = || {
                    let closed = closed.clone();
                    closed.map_or(Use::Ready, |reason| Use::Disabled(reason.into()))
                };
                if let Some(field) = &inputs.collection {
                    let (wrong, usable) = (making.wrong_collection.clone(), usable());
                    field.update(cx, |field, cx| {
                        field.set_error(wrong.map(Into::into), cx);
                        field.set_usable(usable, cx);
                    });
                }
                if let Some(field) = &inputs.id {
                    let (id, wrong) = (making.id.clone(), making.wrong_id.clone());
                    let usable = usable();
                    field.update(cx, |field, cx| {
                        if field.value() != id {
                            field.set(id, cx);
                        }
                        field.set_error(wrong.map(Into::into), cx);
                        field.set_usable(usable, cx);
                    });
                }
                if let Some(fields) = &inputs.fields {
                    let show = self.shows_values();
                    fields.update(cx, |fields, cx| fields.sync(closed, &show, cx));
                }
            }
            _ => {}
        }
    }

    // ----- drawing ------------------------------------------------------------------------------

    /// Where a change goes: the connection, its environment, the project and the database.
    pub(super) fn goes_to(target: &Target, theme: &Theme) -> Div {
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

    /// The documents that a question is about, by their paths: all of them, in the `list` that was
    /// [made](listed) of them where they are many.
    pub(super) fn named_paths(
        paths: &[String],
        list: Option<&Entity<Paths>>,
        theme: &Theme,
    ) -> Div {
        let c = theme.colors;
        let named = div().w_full().flex().flex_col().gap(theme.space.xxs);
        if let Some(list) = list {
            return named.child(list.clone());
        }
        if paths.is_empty() {
            return named;
        }
        let paths = paths.iter().map(String::as_str);
        named.child(whole_of(paths, Type::MonoSmall, c.text))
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
                    .child(Self::named_paths(
                        std::slice::from_ref(&review.path),
                        None,
                        theme,
                    ))
                    .children(review.lasts.as_ref().map(|reason| {
                        let said = tr!(
                            "This cannot be undone: {reason}. The values that are replaced or \
                             removed are lost.",
                            reason = reason.as_str()
                        );
                        banner("lasts", Status::Warning, &said, Vec::new(), theme)
                    }))
                    .children(diffs),
                vec![
                    back(if review.merges {
                        tr!("Decide later")
                    } else {
                        tr!("Go on editing")
                    })
                    .into_any_element(),
                    yes(tr!("Save"))
                        .destroys(review.lasts.is_some() || removes(&review.diff))
                        .into_any_element(),
                ],
            ),
            Sheet::Question(question) => {
                // What the table hides is deleted with the rest.
                let hidden = self.front.firestore.hidden_note(question);
                let back = back(tr!("Cancel"));
                Self::question_layer(question, hidden, inputs, body, back, view, theme)
            }
            Sheet::Meanwhile { edit, target, .. } => {
                let edit = self.front.firestore.writing.edit(*edit);
                let Some((edit, meanwhile)) = edit.and_then(|it| Some((it, it.meanwhile()?)))
                else {
                    return (body, vec![back(tr!("Close")).into_any_element()]);
                };
                let body = body
                    .child(Self::goes_to(target, theme))
                    .child(Self::named_paths(&[edit.path().format()], None, theme));
                Self::meanwhile_layer(number, meanwhile, inputs, body, back, theme, cx)
            }
            Sheet::Differs(differs) => {
                let writing = &self.front.firestore.writing;
                let passes = writing.can_pass(differs);
                let last = differs
                    .undoes
                    .as_ref()
                    .is_some_and(|it| writing.is_last(it));
                Self::differs_layer(differs, (last, passes), inputs, body, &back, view, theme)
            }
            Sheet::Passing(passing) => {
                let asks = self.front.firestore.writing.asks_log(passing.number);
                Self::passing_layer((passing, asks), inputs, body, &back, view, theme)
            }
            Sheet::Replacing(_) => (
                body,
                vec![
                    back(tr!("Keep what is typed")).into_any_element(),
                    yes(tr!("Replace it")).destroys(true).into_any_element(),
                ],
            ),
            Sheet::Many(many) => match &inputs.many {
                Some(inputs) => Self::many_layer(many, inputs, body, cancel, theme, cx),
                None => (body, vec![back(tr!("Close")).into_any_element()]),
            },
            Sheet::Making(making) => self.making_layer(making, inputs, body, cancel, theme, cx),
        }
    }

    /// The changes that are left as they are, why, and the one that can be undone before them,
    /// which `asks` the log first.
    fn passing_layer(
        (passing, asks): (&Passing, bool),
        inputs: &Inputs,
        body: Div,
        back: &impl Fn(String) -> Button,
        view: &WeakEntity<Self>,
        theme: &Theme,
    ) -> (Div, Vec<AnyElement>) {
        let c = theme.colors;
        // As they are gone through where the lists are made.
        let mut lists = inputs.named.iter();
        let mut named = |id: (&'static str, usize), named: &Named, why: Option<&str>| {
            let list = lists.next().and_then(Option::as_ref);
            let place = named.target.as_ref().map_or_else(
                || {
                    let gone = if named.unread {
                        tr!("A connection that cannot be read, or was removed")
                    } else {
                        tr!("A connection that is not saved any more")
                    };
                    div().child(say(&gone, Type::Small, c.text, theme))
                },
                |target| Self::goes_to(target, theme),
            );
            div()
                .id(id)
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xxs)
                .child(say(&named.done.what(), Type::Button, c.text, theme).w_full())
                .child(place)
                .child(Self::named_paths(&named.done.paths, list, theme))
                .children(why.map(|why| say(why, Type::Small, c.text, theme).w_full()))
        };
        let heading = |text: String| say(&text, Type::Caption, c.text_secondary, theme).w_full();
        let skipped = passing.skipped.iter().enumerate().take(PASSED);
        let skipped = skipped.map(|(at, (it, why))| named(("skipped", at), it, Some(why)));
        let skipped: Vec<_> = skipped.collect();
        let more = passing.skipped.len().saturating_sub(PASSED);
        let more = (more > 0).then(|| {
            let said = tr!(
                one: "and {count} more change that cannot be undone. Activity lists them all.",
                other: "and {count} more changes that cannot be undone. Activity lists them all.",
                count = more
            );
            say(&said, Type::Small, c.text, theme).w_full()
        });
        let passes = !passing.skipped.is_empty();
        let mut body = body
            .children(passes.then(|| heading(tr!("Stays as it is"))))
            .children(skipped)
            .children(more);
        let mut actions = vec![back(tr!("Close")).into_any_element()];
        let number = passing.number;
        let view_of = view.clone();
        // The question is answered with no, and the log is shown.
        let log =
            Button::new("open-activity", tr!("Open Activity")).on_click(move |_, window, cx| {
                // The view may be gone with its window.
                let _ = view_of.update(cx, |this, cx| {
                    if this.sheet_of(number).is_some() {
                        this.answer_sheet(number, Answer::No, window, cx);
                        this.perform(Action::OpenActivity, window, cx);
                    }
                });
            });
        actions.push(log.into_any_element());
        if passing.looks_up {
            let look = Button::new("look-up", tr!("Look it up")).on_click(answers(
                view,
                passing.number,
                Answer::Check,
            ));
            actions.push(look.into_any_element());
        }
        if let Some(next) = &passing.next {
            let (said, label) = if passes {
                (
                    tr!("Can be undone, and is an earlier change"),
                    next.done.way().earlier(),
                )
            } else {
                (tr!("Can be undone"), next.done.way().button())
            };
            body = body
                .child(heading(said))
                .child(named(("next", 0), next, None));
            let undo = Button::new("confirm", label).kind(Look::Danger);
            let undo = if passing.waits() {
                undo.disabled(tr!("Wait until the last change has ended."))
            } else if asks {
                undo.usable(Use::Busy)
            } else {
                undo.on_click(answers(view, passing.number, Answer::Yes))
            };
            actions.push(undo.into_any_element());
        } else {
            let none = tr!(
                "There is no earlier change that can be undone from here. Activity lists every \
                 change that the log keeps."
            );
            body = body.child(heading(none));
        }
        let problem = passing.problem.as_ref();
        let problem = problem.map(|it| failure("not-undone", it, Vec::new(), theme));
        (body.children(problem), actions)
    }

    /// The documents that are other ones now, each with what the user decides about it.
    fn differs_layer(
        differs: &Differs,
        (last, passes): (bool, bool),
        inputs: &Inputs,
        body: Div,
        back: &impl Fn(String) -> Button,
        view: &WeakEntity<Self>,
        theme: &Theme,
    ) -> (Div, Vec<AnyElement>) {
        let c = theme.colors;
        let number = differs.number;
        let way = differs.undoes.as_ref().map_or(Way::Undo, Done::way);
        let decides = differs.undoes.is_some() && !differs.is_fixed();
        let each = decides && differs.all.len() > 1;
        let shown = inputs.diffs.iter().enumerate().map(|(at, differences)| {
            let decision = (each && differs.asks(at)).then(|| {
                let path = differs.all.get(at).map_or("", |both| both.path.as_str());
                let label = way.put(&short(path));
                let view = view.clone();
                Toggle::checkbox(("restore", at), label, differs.restores(at)).on_change(
                    move |on, window, cx| {
                        // The view may be gone with its window.
                        let _ = view.update(cx, |this, cx| {
                            this.answer_sheet(number, Answer::Restore(at, on), window, cx);
                        });
                    },
                )
            });
            let stale = differs.is_stale(at).then(|| {
                let said = tr!("It changed again after you decided. Decide once more.");
                say(&said, Type::Caption, c.warning, theme)
            });
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.space.xs)
                .child(differences.clone())
                .children(stale)
                .children(decision)
        });
        let left = differs.all.len().saturating_sub(differs.shown);
        let small = |id: &'static str, label: String, answer: Answer| {
            Button::new(id, label)
                .height(Height::Compact)
                .on_click(answers(view, number, answer))
        };
        let more = (left > 0).then(|| {
            let label = tr!(
                one: "Show the {count} document that is left",
                other: "Show more of the {count} documents that are left",
                count = left
            );
            small("more", label, Answer::More)
        });
        let undecided = differs.undecided();
        let all = (each && undecided > left)
            .then(|| small("restore-shown", way.put_shown(), Answer::RestoreShown));
        let line = |said: String| say(&said, Type::Small, c.text, theme).w_full();
        let waits = (each && undecided > 0).then(|| line(way.waits(undecided)));
        let kept = differs.kept();
        let kept = (decides && kept > 0).then(|| line(way.decided(kept)));
        let buttons = (more.is_some() || all.is_some()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(theme.space.s)
                .children(more)
                .children(all)
        });
        let body = body
            .child(Self::goes_to(&differs.target, theme))
            .children(kept)
            .children(shown)
            .children(buttons)
            .children(waits);
        if differs.is_fixed() {
            // It stays the last change, so that it would stand before the earlier ones for good.
            let stays = last.then(|| line(tr!(
                "It stays the last change of this session, so that “Undo last change” leads here \
                 again until you change something else."
            )));
            let mut actions = vec![back(tr!("Close")).into_any_element()];
            if passes {
                let earlier = Button::new("earlier", tr!("Go to an earlier change…"))
                    .on_click(answers(view, number, Answer::Earlier));
                actions.push(earlier.into_any_element());
            }
            return (body.children(stays), actions);
        }
        if differs.several {
            return (body, vec![back(tr!("Close")).into_any_element()]);
        }
        let label = if differs.retries() {
            tr!("Try again")
        } else if differs.undoes.is_some() {
            way.anyway()
        } else {
            tr!("Delete the new version")
        };
        let confirm = Button::new("confirm", label).kind(Look::Danger);
        let confirm = if each && undecided > 0 {
            confirm.disabled(tr!("Decide about every document first."))
        } else {
            confirm.on_click(answers(view, number, Answer::Yes))
        };
        let actions = vec![
            back(tr!("Leave it as it is")).into_any_element(),
            confirm.into_any_element(),
        ];
        (body, actions)
    }

    fn question_layer(
        question: &Question,
        hidden: Option<String>,
        inputs: &Inputs,
        body: Div,
        back: Button,
        view: &WeakEntity<Self>,
        theme: &Theme,
    ) -> (Div, Vec<AnyElement>) {
        let count = question.paths.len();
        let label = match question.what {
            _ if question.asks == Asks::Read => tr!("Go on"),
            What::Save => tr!("Save"),
            What::Overwrite => tr!("Overwrite"),
            What::Create | What::Duplicate => tr!("Create"),
            What::Delete if count == 1 => tr!("Delete the document"),
            What::Delete => tr!(
                one: "Delete {count} document",
                other: "Delete {count} documents",
                count = count
            ),
            What::Field(doing) => super::many::button_words(doing, count),
            What::Back(way) => way.button(),
        };
        let grave = question.asks != Asks::Read
            && matches!(
                question.what,
                What::Delete
                    | What::Overwrite
                    | What::Back(_)
                    | What::Field(Doing::Rename | Doing::Remove | Doing::Paste)
            );
        let confirm =
            Button::new("confirm", label).kind(if grave { Look::Danger } else { Look::Primary });
        // A save is asked about when it removes something or cannot be undone.
        let confirm = confirm.destroys(question.what == What::Save && question.asks != Asks::Read);
        let untyped = question.asks == Asks::Project && question.typed != question.target.project;
        let confirm = if untyped {
            confirm.disabled(tr!("Type the project ID first."))
        } else {
            confirm.on_click(answers(view, question.number, Answer::Yes))
        };
        let lines = hidden
            .iter()
            .chain(&question.lines)
            .enumerate()
            .map(|(at, line)| {
                say(line, Type::Small, theme.colors.text, theme)
                    .id(("line", at))
                    .w_full()
            });
        let body = body
            .child(Self::goes_to(&question.target, theme))
            .child(Self::named_paths(
                &question.paths,
                inputs.named.first().and_then(Option::as_ref),
                theme,
            ))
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
        number: u64,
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
        let sides = meanwhile.sides.iter().enumerate();
        let sides: Vec<AnyElement> = sides
            .map(|(at, side)| Self::side(number, at, side, inputs.sides.get(at), theme, cx))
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
        number: u64,
        at: usize,
        side: &Side,
        versions: Option<&Entity<Versions>>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let path = value::inert(&side.path.format()).0;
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
        div()
            .id(id_of("side", &at.to_string()))
            .semantics(Role::Group, path.clone(), States::default())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .child(say(&path, Type::Mono, c.text, theme))
            .children(versions.cloned())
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
            Holds::Typed(drafts) => {
                let drafts = drafts.borrow();
                Some((drafts.seen(), drafts.is_stale()))
            }
            Holds::CopyOf(_) => None,
        };
        // A large text that was typed since it was judged is judged when the button is pressed.
        let judged = typed.as_ref().filter(|(_, stale)| !stale);
        let fault = judged.and_then(|(verdict, _)| verdict.fault.clone());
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
            } else if making.was_sent() {
                tr!("Drop what you typed? Nothing more is sent.")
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
        let at = making.at.path().map(|path| value::inert(path).0);
        let within = match (at, making.collection.is_some()) {
            (Some(path), true) => Some(tr!("Below the document {path}", path = path)),
            (Some(path), false) => Some(tr!("In the collection {path}", path = path)),
            // The line above names the database.
            (None, _) => None,
        };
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
            .children(within.map(|within| say(&within, Type::Small, c.text_secondary, theme)))
            .children(problem)
            .children(checking)
            .children(inputs.collection.clone())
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
                self.front.what_drops(),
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
                .child(whole(&named.path, Type::MonoSmall, c.text))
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
