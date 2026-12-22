//! The values of a query that are asked for when it runs (FS-057, FS-208): how the parts declare
//! them. What is asked for by one name is declared once.

use firecraft_model::firestore::query::{Operand, Parameter, WhenEmpty, is_parameter_name};
use firecraft_model::firestore::{DatabaseName, Kind};

use super::form::{Compared, ConditionForm, Form, PartId};
use crate::data_views::editors::{Draft, blank};
use crate::tokens::query::NAME_CHARACTERS;
use crate::wire;

/// The type that a value of `condition` is asked for as.
fn kind_for(condition: &ConditionForm, now: Kind) -> Kind {
    if condition.operator.takes_list() {
        Kind::Array
    } else if condition.is_on_id() {
        Kind::Reference
    } else if now == Kind::Array {
        Kind::String
    } else {
        now
    }
}

fn answer(kind: Kind, this: &DatabaseName) -> Draft {
    blank(kind, this).unwrap_or(Draft::String(String::new()))
}

impl Form {
    /// How the value named `name` is asked for.
    #[must_use]
    pub fn declared(&self, name: &str) -> Option<&Parameter> {
        self.parameters.iter().find(|it| it.name == name)
    }

    /// Whether a condition or a cursor asks for `name`.
    fn uses(&self, name: &str) -> bool {
        let cursors = [&self.start_at, &self.end_at].into_iter().flatten();
        let mut values = cursors.flat_map(|cursor| &cursor.values);
        values.any(|value| matches!(value, Operand::Parameter(it) if it == name))
            || self
                .conditions()
                .iter()
                .any(|it| matches!(&it.compared, Compared::Asked { name: it, .. } if it == name))
    }

    /// Has the value of the condition `id` asked for when the query runs, under a name that its
    /// field suggests and as the type that it has now.
    pub fn ask_for(&mut self, id: PartId) {
        let conditions = self.conditions();
        let Some(condition) = conditions.into_iter().find(|it| it.id == id) else {
            return;
        };
        let Compared::Value(draft) = &condition.compared else {
            return;
        };
        let kind = kind_for(condition, draft.kind());
        let last = condition.field.rsplit('.').next().unwrap_or_default();
        let plain: String = last
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(NAME_CHARACTERS)
            .collect();
        let plain = plain.trim_matches('_');
        let first = if is_parameter_name(plain) {
            plain.to_owned()
        } else {
            wire!("value").to_owned()
        };
        let mut name = first.clone();
        let mut number = 1_usize;
        while self.uses(&name) {
            number = number.saturating_add(1);
            name = format!("{first}{number}");
        }
        self.parameters.retain(|it| it.name != name);
        self.parameters.push(Parameter {
            name: name.clone(),
            kind,
            when_empty: WhenEmpty::Error,
        });
        if let Some(condition) = self.condition_mut(id) {
            condition.compared = Compared::Asked { name };
        }
    }

    /// Has the condition `id` compare with a value that is written in it again.
    pub fn write_value(&mut self, id: PartId, this: &DatabaseName) {
        let conditions = self.conditions();
        let Some(condition) = conditions.into_iter().find(|it| it.id == id) else {
            return;
        };
        let Compared::Asked { name, .. } = &condition.compared else {
            return;
        };
        let kind = self.declared(name).map_or(Kind::String, |it| it.kind);
        let kind = match kind_for(condition, kind) {
            // The document's ID is typed as it is (FS-305).
            Kind::Reference if condition.is_on_id() => Kind::String,
            kind => kind,
        };
        if let Some(condition) = self.condition_mut(id) {
            condition.compared = Compared::Value(answer(kind, this));
        }
        self.forget_unused();
    }

    /// Asks for the value of the condition `id` as `name`: together with the others of that
    /// name, or apart from those it was asked with before.
    pub fn name_value(&mut self, id: PartId, name: &str) {
        let conditions = self.conditions();
        let old = conditions.iter().find(|it| it.id == id);
        let Some(Compared::Asked { name: old, .. }) = old.map(|it| &it.compared) else {
            return;
        };
        let old = old.clone();
        if old == name {
            return;
        }
        if self.declared(name).is_none()
            && let Some(at) = self.parameters.iter().position(|it| it.name == old)
        {
            let renamed = self.parameters.get(at).cloned().map(|it| Parameter {
                name: name.to_owned(),
                ..it
            });
            let at = at.saturating_add(1);
            self.parameters.splice(at..at, renamed);
        }
        if let Some(condition) = self.condition_mut(id)
            && let Compared::Asked { name: held, .. } = &mut condition.compared
        {
            name.clone_into(held);
        }
        self.forget_unused();
    }

    /// Asks for `name` as a value of the type `kind`.
    pub fn set_asked_kind(&mut self, name: &str, kind: Kind) {
        if let Some(declared) = self.parameters.iter_mut().find(|it| it.name == name) {
            declared.kind = kind;
        }
    }

    /// What an empty answer to `name` does: it leaves the conditions out, or is refused.
    pub fn set_when_empty(&mut self, name: &str, when_empty: WhenEmpty) {
        if let Some(declared) = self.parameters.iter_mut().find(|it| it.name == name) {
            declared.when_empty = when_empty;
        }
    }

    /// The condition `id` has another field or operator: its value is asked for as that takes it.
    pub(super) fn suit_asked(&mut self, id: PartId) {
        let conditions = self.conditions();
        let Some(condition) = conditions.into_iter().find(|it| it.id == id) else {
            return;
        };
        if let Compared::Asked { name, .. } = &condition.compared
            && condition.operator.takes_value()
            && let Some(declared) = self.declared(name)
        {
            let (name, kind) = (name.clone(), kind_for(condition, declared.kind));
            self.set_asked_kind(&name, kind);
        }
    }

    fn forget_unused(&mut self) {
        let used: Vec<bool> = self
            .parameters
            .iter()
            .map(|it| self.uses(&it.name))
            .collect();
        let mut used = used.into_iter();
        self.parameters.retain(|_| used.next().unwrap_or(true));
    }
}
