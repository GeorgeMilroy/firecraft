//! What a tab keeps of a collection that it went away from, and how it comes back to it.

#[cfg(test)]
pub(super) mod left_and_come_back_to {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::query_history;
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_ports::fakes::block_on;
    use firecraft_testkit::covers;

    use super::super::{Action, DataView, Reading, Rig};
    use crate::app::front::firestore::query::Mode;
    use crate::app::front::firestore::query::form::Operator;
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;

    const EQUAL: Operator = Operator::Compares(FieldOperator::Equal);

    fn text(text: &str) -> Draft {
        Draft::String(text.to_owned())
    }

    fn written(rig: &Rig, tab: TabId) -> Vec<String> {
        let collection = rig.front.firestore.collection(tab).unwrap();
        let conditions = collection.builder.form().conditions();
        conditions.iter().map(|it| it.field.clone()).collect()
    }

    impl Rig {
        pub(in super::super) fn clear_history(&mut self) {
            let engine = self.engine.by(Caller::Interface);
            let params = query_history::ClearParams { connection: None };
            let given = vec![String::from("query_history")];
            let mut running = engine.call_confirming::<query_history::Clear>(params, given);
            self.spawner.run_until_stalled();
            let _ = block_on(running.outcome()).unwrap().unwrap();
            self.settle();
        }
    }

    pub(in super::super) fn runs(rig: &Rig) -> usize {
        rig.call::<query_history::List>(query_history::ListParams::default())
            .total
    }

    #[test]
    fn a_tab_that_goes_back_keeps_what_was_written_and_runs_what_was_run() {
        covers!("UX-023", "FS-055");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.read(Reading::Run(tab));
        rig.collection(tab).looks.view = DataView::Json;
        // A second condition is written, half of it, and not run.
        rig.change(tab, |form| form.add_condition(form.root().id));
        let _ = rig.open("orders/o00");
        rig.forget();
        rig.read(Reading::Back(tab));
        assert!(rig.front.firestore.collection(tab).is_none());
        let orders = rig.root().at("orders");
        let again = rig.front.firestore.runs_again(tab, &orders);
        assert_eq!((again.as_deref(), rig.sent()), (Some("1 condition"), 0));

        // The same run would be the same entry: only an empty history shows whether it is kept.
        rig.clear_history();
        rig.read(Reading::Load(tab));
        assert_eq!((rig.ids(tab).len(), rig.sent()), (10, 1));
        assert_eq!(written(&rig, tab), ["status", ""]);
        assert_eq!(rig.collection(tab).looks.view, DataView::Json);
        assert_eq!(runs(&rig), 1);
    }

    #[test]
    fn a_collection_that_is_opened_again_is_read_whole_with_its_query_still_written() {
        covers!("UX-023");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("paid"));
        rig.read(Reading::Run(tab));
        assert_eq!(rig.open("orders/o00"), tab);
        assert_eq!(rig.open("orders"), tab);
        assert_eq!(rig.ids(tab).len(), 20);
        assert_eq!(written(&rig, tab), ["status"]);
        // Another collection of the same tab has nothing of it.
        let _ = rig.open("users");
        assert_eq!(written(&rig, tab), Vec::<String>::new());
    }

    #[test]
    fn json_that_is_no_query_yet_is_kept_too_and_goes_with_the_tab() {
        covers!("UX-023", "SEC-091");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let edition = rig.front.firestore.edition_in(tab);
        rig.collection(tab).builder.set_mode(Mode::Json, edition);
        rig.collection(tab).builder.set_text("{\"from\": ");
        let _ = rig.open("orders/o00");
        rig.read(Reading::Back(tab));
        // It reads the collection: that text was never run.
        let orders = rig.root().at("orders");
        assert_eq!(rig.front.firestore.runs_again(tab, &orders), None);
        rig.read(Reading::Load(tab));
        assert_eq!(rig.collection(tab).builder.text(), "{\"from\": ");
        let _ = rig.open("orders/o00");
        assert_eq!(rig.front.firestore.kept.len(), 1);
        rig.act(Action::CloseTab(tab));
        assert!(rig.front.firestore.kept.is_empty());
    }

    #[test]
    fn a_tab_keeps_its_query_while_another_is_shown() {
        covers!("UX-023");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.only(tab, "status", EQUAL, text("pai"));
        let users = rig.root().at("users");
        rig.read(Reading::OpenInNewTab(users));
        rig.forget();
        rig.act(Action::ShowTab(tab));
        assert_eq!((written(&rig, tab).len(), rig.sent()), (1, 0));
        assert_eq!(rig.ids(tab).len(), 20);
    }
}

#[cfg(test)]
mod a_setting_that_protects {
    use firecraft_testkit::covers;

    use super::super::Rig;
    use crate::app::preferences::PreferenceStore;
    use crate::app::settings::Setting;

    #[test]
    fn is_changed_only_by_a_press_on_what_is_asked_about() {
        covers!("SEC-131");
        let mut rig = Rig::new();
        let mut wanted = rig.front.settings.shown().clone();
        wanted.production_confirm = 100;
        rig.front.settings.save(&wanted);
        rig.settle();
        let asked = rig.front.settings.asked().unwrap();
        rig.front.confirm_change(&["Other: On to Off".to_owned()]);
        rig.settle();
        assert!(rig.front.settings.asked().is_some());
        rig.front.confirm_change(&asked.lines());
        rig.settle();
        assert!(rig.front.settings.asked().is_none());
        assert!(
            rig.front
                .settings
                .refusal(Setting::ProductionConfirm)
                .is_none()
        );
        assert_eq!(rig.front.settings.shown().production_confirm, 100);
    }
}
