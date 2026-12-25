//! An ID that is generated on this device (UX-317).

#[cfg(test)]
mod an_id {
    use firecraft_engine::commands::utilities::Kind;
    use firecraft_testkit::covers;

    use super::super::Rig;

    fn value(rig: &mut Rig) -> Option<String> {
        rig.settle();
        rig.front.ids().unwrap().value().map(str::to_owned)
    }

    #[test]
    fn is_generated_without_a_request_and_kept_nowhere() {
        covers!("UX-317", "SEC-091");
        let mut rig = Rig::with_orders();
        rig.forget();
        for (kind, length) in [
            (Kind::UuidV4, 36),
            (Kind::ShortId, 8),
            (Kind::DocumentId, 20),
        ] {
            rig.front.generate_id(kind);
            let first = value(&mut rig).unwrap();
            assert_eq!(first.len(), length, "{kind:?}");
            rig.front.generate_another_id();
            assert_ne!(value(&mut rig).unwrap(), first);
        }
        let last = value(&mut rig).unwrap();
        assert!(!format!("{:?}", rig.front.ids()).contains(&last));
        // Those whose format is not settled say so, and are not chosen.
        for kind in [Kind::UuidV7, Kind::NanoId, Kind::Ksuid, Kind::PushId] {
            let ids = rig.front.ids().unwrap();
            assert!(ids.why_not(kind).is_some(), "{kind:?}");
            rig.front.generate_id(kind);
            assert_eq!(rig.front.ids().unwrap().kind(), Kind::DocumentId);
            assert_eq!(value(&mut rig).as_ref(), Some(&last));
        }
        assert_eq!(rig.sent(), 0);
        rig.front.close_ids();
        assert!(rig.front.ids().is_none());
    }

    #[test]
    fn may_be_a_number_of_a_range_that_is_typed() {
        covers!("UX-317");
        let mut rig = Rig::with_orders();
        rig.front.generate_id(Kind::Integer);
        let of_the_first: i64 = value(&mut rig).unwrap().parse().unwrap();
        assert!((1..=100).contains(&of_the_first));
        // What was drawn before is not of the range that stands there now.
        rig.front.set_id_range(0, String::from("-7"));
        assert_eq!(value(&mut rig), None);
        rig.front.set_id_range(1, String::from(" -7 "));
        rig.front.generate_another_id();
        assert_eq!(value(&mut rig).as_deref(), Some("-7"));
        for (at, typed, why) in [
            (1, "-8", "above the highest"),
            (1, "many", "two whole numbers"),
            (1, "9223372036854775808", "two whole numbers"),
            (0, "", "two whole numbers"),
        ] {
            rig.front.set_id_range(at, String::from(typed));
            assert!(rig.front.ids().unwrap().problem().is_none());
            rig.front.generate_another_id();
            assert_eq!(value(&mut rig), None, "{typed}");
            let problem = rig.front.ids().unwrap().problem().unwrap();
            assert!(problem.contains(why), "{typed}: {problem}");
        }
    }
}
