use clock_core::{alarm::*, timer::*};
use serde_json::json;

#[test]
fn week_order_wraps_and_deduplicates() {
    assert_eq!(
        days(" Friday-Mon ,wed,fri ").unwrap(),
        ["mon", "wed", "fri", "sat", "sun"]
    );
    assert_eq!(days("weekend"), days("sat-sun"));
    assert_eq!(days("every-day"), days("mon-sun"));
    assert!(days("once").unwrap().is_empty());
    for s in ["", "fri-mon-wed", "typo", "mon,", "🌞"] {
        assert!(days(s).is_none());
    }
}

#[test]
fn relative_time_uses_the_reported_offset_and_rounds_up_once() {
    assert_eq!(relative("+5", 0, Some(-330)).unwrap(), "18:35");
    assert_eq!(relative("+5", 1, Some(-330)).unwrap(), "18:36");
    assert_eq!(relative("+1", 86_340_000, Some(0)).unwrap(), "00:00");
    assert_eq!(relative("+0", 60_000, Some(345)).unwrap(), "05:46");
    assert!(relative("+10000", 0, None).is_err());
    assert!(relative("+5", 0, Some(i64::MAX)).is_err());
    assert!(relative("+1", i64::MAX, None).is_err());
}

#[test]
fn patches_only_change_explicit_fields_and_reenable_schedule_edits() {
    let parse = |s: &str, edit, adb| {
        fields(
            &s.split_whitespace().map(String::from).collect::<Vec<_>>(),
            edit,
            adb,
        )
        .map(serde_json::Value::Object)
    };
    assert_eq!(
        parse("6:05 once --off", true, false).unwrap(),
        json!({"time":"06:05","days":[],"enabled":false})
    );
    assert_eq!(
        parse("6:05", true, true).unwrap(),
        json!({"time":"6:05","enabled":true})
    );
    assert_eq!(parse("+10", false, true).unwrap(), json!({"time":"+10"}));
    assert_eq!(
        parse("--label test", true, false).unwrap(),
        json!({"label":"test"})
    );
    assert_eq!(
        parse("once", true, false).unwrap(),
        json!({"days":[],"enabled":true})
    );
    for s in [
        "24:00",
        "7:3",
        "12:60",
        "--off",
        "9:30 --label",
        "9:30 --snooze a",
        "9:30 --snooze 61",
    ] {
        assert!(parse(s, false, false).is_err());
    }
}

#[test]
fn live_list_keeps_extra_data_and_prefers_exact_ids() {
    let items = live(vec![
        json!({"id":"ab1","time":"08:00","enabled":true,"days":[],"future":{"value":7}}),
        json!({"id":"ab2","deleted":true}),
        json!({"id":"ab","time":"09:00","enabled":false,"days":[]}),
    ])
    .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["future"]["value"], 7);
    assert_eq!(show(&items[0]).unwrap(), "ab1  08:00  on   once");
    assert_eq!(find_id(&items, "ab").unwrap(), "ab");
    for id in ["a", "", "ab2"] {
        assert!(find_id(&items, id).is_err());
    }
    assert!(live(vec![json!({"id":"../timer","deleted":true})]).is_err());
}

#[test]
fn timer_rounds_up_and_rejects_invalid_or_overflowing_intervals() {
    assert_eq!(duration("90").unwrap(), 90_000);
    assert_eq!(duration("1h30m5s").unwrap(), 5_405_000);
    assert_eq!(display(3_600_001), "1:00:01");
    assert_eq!(display(-1), "0:00");
    for s in [
        "0",
        "0h",
        "2s1m",
        "1h3",
        "ms",
        "-5",
        "5.5",
        "999999999999999999h",
        "1m1m",
    ] {
        assert!(duration(s).is_err(), "{s}");
    }
}

#[test]
fn timer_starts_pauses_extends_resumes_and_cancels() {
    let idle = Timer::default();
    assert!(idle.apply("pause", 1).is_err());
    assert!(idle.apply("resume", 1).is_err());
    assert_eq!(idle.apply("add", 10).unwrap().ends_at, 60010);
    let t = idle.apply("90", 1000).unwrap();
    let paused = t.apply("pause", 2000).unwrap().apply("add", 3000).unwrap();
    assert_eq!(paused.remaining, 149000);
    let resumed = paused.apply("resume", 10_000).unwrap();
    assert_eq!(resumed.ends_at, 159000);
    assert_eq!(resumed.apply("add", 200_000).unwrap().ends_at, 260000);
    assert_eq!(
        resumed.apply("cancel", 5000).unwrap(),
        Timer { at: 5000, ..idle }
    );
    assert!(
        Timer {
            total: i64::MAX,
            ..resumed
        }
        .apply("add", 1)
        .is_err()
    );
    assert!(
        Timer {
            ends_at: 0,
            ..resumed
        }
        .check()
        .is_err()
    );
}
