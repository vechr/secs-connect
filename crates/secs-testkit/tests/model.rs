//! The built-in GEM model, message by message: what a host sends and the exact reply.

mod common;

use std::time::Duration;

use common::*;
use hsms::S9Error;
use secs2::{Format, Item};
use secs_testkit::{ControlState, Delivery, Error, Id};

#[tokio::test]
async fn identity_and_communication() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    assert!(!eq.state().communicating);
    host.check("S1F1 W", r#"S1F2 <L [2] <A "SIM-7"> <A "2.1">>"#)
        .await;
    host.check(
        "S1F13 W <L [0]>",
        r#"S1F14 <L [2] <B 0> <L [2] <A "SIM-7"> <A "2.1">>>"#,
    )
    .await;
    eq.wait_communicating().await.unwrap();
    assert_eq!(eq.expect("S1F1").await.name(), "S1F1");
    assert_eq!(eq.expect("S1F13").await.name(), "S1F13");
    assert_eq!(eq.history().len(), 2);
}

#[tokio::test]
async fn status_variables() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check(
        "S1F3 W <L [2] <U4 1002> <U4 1001>>",
        "S1F4 <L [2] <U2 101> <F4 72.5>>",
    )
    .await;
    // Empty list: every status variable, the control state SV last.
    host.check("S1F3 W <L [0]>", "S1F4 <L [3] <F4 72.5> <U2 101> <U1 5>>")
        .await;
    // An unknown SVID: a zero-length item. IDs of any width; a vector works too.
    host.check(
        "S1F3 W <L [2] <U2 1001> <U4 9>>",
        "S1F4 <L [2] <F4 72.5> <L [0]>>",
    )
    .await;
    host.check("S1F3 W <U4 1001 1099>", "S1F4 <L [2] <F4 72.5> <U1 5>>")
        .await;
    eq.set_value(1001u32, Item::f4(80.0)).unwrap();
    host.check("S1F3 W <L [1] <U4 1001>>", "S1F4 <L [1] <F4 80>>")
        .await;
    assert!(matches!(
        eq.set_value(9u32, Item::u1(1)),
        Err(Error::UnknownId(_))
    ));

    host.check(
        "S1F11 W <L [2] <U4 1001> <U4 9>>",
        r#"S1F12 <L [2] <L [3] <U4 1001> <A "Temp"> <A "C">> <L [3] <U4 9> <A ""> <A "">>>"#,
    )
    .await;
    host.check(
        "S1F11 W <L [0]>",
        r#"S1F12 <L [3] <L [3] <U4 1001> <A "Temp"> <A "C">> <L [3] <U4 1002> <A "Pressure"> <A "kPa">> <L [3] <U4 1099> <A "ControlState"> <A "">>>"#,
    )
    .await;
}

#[tokio::test]
async fn data_variables_and_events() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check(
        "S1F21 W <L [0]>",
        r#"S1F22 <L [2] <L [3] <U4 3001> <A "LotId"> <A "">> <L [3] <U4 3002> <A "Recipe"> <A "">>>"#,
    )
    .await;
    host.check(
        "S1F23 W <L [2] <U4 5001> <U4 9>>",
        r#"S1F24 <L [2] <L [3] <U4 5001> <A "LotStarted"> <L [2] <U4 3001> <U4 1001>>> <L [3] <U4 9> <A ""> <L [0]>>>"#,
    )
    .await;
    let all = host.ask("S1F23 W <L [0]>").await;
    assert_eq!(all.body().unwrap().len(), 3);
}

#[tokio::test]
async fn equipment_constants() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check("S2F13 W <L [0]>", r#"S2F14 <L [2] <U2 250> <A "AUTO">>"#)
        .await;
    host.check(
        "S2F13 W <L [2] <U4 4001> <U4 9>>",
        "S2F14 <L [2] <U2 250> <L [0]>>",
    )
    .await;
    host.check(
        "S2F29 W <L [1] <U4 4001>>",
        r#"S2F30 <L [1] <L [6] <U4 4001> <A "MaxTemp"> <U2 0> <U2 300> <U2 250> <A "C">>>"#,
    )
    .await;
    // Out of range (3) and unknown (1) change nothing, not even the valid entry.
    host.check(
        "S2F15 W <L [2] <L [2] <U4 4002> <A \"MANUAL\">> <L [2] <U4 4001> <U2 301>>>",
        "S2F16 <B 3>",
    )
    .await;
    host.check(
        "S2F15 W <L [2] <L [2] <U4 4002> <A \"MANUAL\">> <L [2] <U4 9> <U2 1>>>",
        "S2F16 <B 1>",
    )
    .await;
    // A status variable is not a constant.
    host.check("S2F15 W <L [1] <L [2] <U4 1001> <F4 1>>>", "S2F16 <B 1>")
        .await;
    host.check("S2F13 W <L [0]>", r#"S2F14 <L [2] <U2 250> <A "AUTO">>"#)
        .await;
    host.check(
        "S2F15 W <L [2] <L [2] <U4 4002> <A \"MANUAL\">> <L [2] <U4 4001> <U2 300>>>",
        "S2F16 <B 0>",
    )
    .await;
    host.check("S2F13 W <L [0]>", r#"S2F14 <L [2] <U2 300> <A "MANUAL">>"#)
        .await;
    assert_eq!(eq.value(4001u32), Some(Item::u2(300)));
}

#[tokio::test]
async fn clock() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    let now = host.ask("S2F17 W").await;
    let now = now.body().unwrap().as_str().unwrap().to_string();
    assert_eq!(now.len(), 16);
    assert!(now.starts_with("20"), "{now}");
    host.check(r#"S2F31 W <A "2612031015">"#, "S2F32 <B 1>")
        .await;
    host.check(r#"S2F31 W <A "26120310150X">"#, "S2F32 <B 1>")
        .await;
    host.check(r#"S2F31 W <A "261203101500">"#, "S2F32 <B 0>")
        .await;
    host.check("S2F17 W", r#"S2F18 <A "261203101500">"#).await;
    host.check(r#"S2F31 W <A "2026120310150099">"#, "S2F32 <B 0>")
        .await;
    assert_eq!(eq.state().clock.as_deref(), Some("2026120310150099"));
}

#[tokio::test]
async fn reports_links_and_events() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;

    // Not defined, linked or enabled: nothing is sent.
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::NotEnabled);
    assert!(matches!(eq.trigger(9u32).await, Err(Error::UnknownId(_))));

    subscribe_lot_started(&host).await;
    let state = eq.state();
    assert_eq!(
        state.reports[&Id::from(100u32)],
        vec![Id::from(3001u32), Id::from(1001u32)]
    );
    assert_eq!(state.links[&Id::from(5001u32)], vec![Id::from(100u32)]);
    assert!(state.enabled_events.contains(&Id::from(5001u32)));

    // DRACK 3: already defined; 4: unknown VID; a message with both a good and a bad
    // report changes nothing.
    host.check(
        "S2F33 W <L [2] <U4 2> <L [1] <L [2] <U4 100> <L [1] <U4 1001>>>>>",
        "S2F34 <B 3>",
    )
    .await;
    host.check(
        "S2F33 W <L [2] <U4 2> <L [2] <L [2] <U4 101> <L [1] <U4 1001>>> <L [2] <U4 102> <L [1] <U4 9>>>>>",
        "S2F34 <B 4>",
    )
    .await;
    host.check(
        "S2F33 W <L [2] <U4 2> <L [2] <L [2] <U4 101> <L [1] <U4 1001>>> <L [2] <U4 101> <L [1] <U4 1002>>>>>",
        "S2F34 <B 3>",
    )
    .await;
    assert!(!eq.state().reports.contains_key(&Id::from(101u32)));

    // LRACK 4: unknown CEID; 5: unknown RPTID; 3: already linked.
    host.check(
        "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 9> <L [1] <U4 100>>>>>",
        "S2F36 <B 4>",
    )
    .await;
    host.check(
        "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 5002> <L [1] <U4 9>>>>>",
        "S2F36 <B 5>",
    )
    .await;
    host.check(
        "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 5001> <L [1] <U4 100>>>>>",
        "S2F36 <B 3>",
    )
    .await;
    // ERACK 1: unknown CEID.
    host.check(
        "S2F37 W <L [2] <BOOLEAN TRUE> <L [1] <U4 9>>>",
        "S2F38 <B 1>",
    )
    .await;

    // The event carries the reports linked to it, with current values.
    eq.set_value(3001u32, Item::ascii("LOT-42")).unwrap();
    assert_eq!(
        eq.trigger(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        host.next().await,
        sml(
            r#"S6F11 W <L [3] <U4 1> <U4 5001> <L [1] <L [2] <U4 100> <L [2] <A "LOT-42"> <F4 72.5>>>>>"#
        )
    );
    assert_eq!(
        eq.trigger(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    let second = host.next().await;
    assert_eq!(
        second.body().unwrap().get(0),
        Some(&Item::u4(2)),
        "DATAID counts up"
    );

    // S6F15 and S6F19 ask for the same data.
    host.check(
        "S6F15 W <U4 5001>",
        r#"S6F16 <L [3] <U4 3> <U4 5001> <L [1] <L [2] <U4 100> <L [2] <A "LOT-42"> <F4 72.5>>>>>"#,
    )
    .await;
    host.check(
        "S6F19 W <U4 100>",
        r#"S6F20 <L [2] <A "LOT-42"> <F4 72.5>>"#,
    )
    .await;
    host.check("S6F19 W <U4 9>", "S6F20 <L [0]>").await;

    // Disabling stops the event; unlinking leaves it with no reports.
    host.check("S2F37 W <L [2] <BOOLEAN FALSE> <L [0]>>", "S2F38 <B 0>")
        .await;
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::NotEnabled);
    host.check("S2F37 W <L [2] <BOOLEAN TRUE> <L [0]>>", "S2F38 <B 0>")
        .await;
    assert_eq!(eq.state().enabled_events.len(), 3);
    host.check(
        "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 5001> <L [0]>>>>",
        "S2F36 <B 0>",
    )
    .await;
    eq.trigger(5001u32).await.unwrap();
    assert_eq!(
        host.next().await,
        sml("S6F11 W <L [3] <U4 4> <U4 5001> <L [0]>>")
    );

    // Deleting a report removes its links; an empty list deletes everything.
    host.check(
        "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 5001> <L [1] <U4 100>>>>>",
        "S2F36 <B 0>",
    )
    .await;
    host.check(
        "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [0]>>>>",
        "S2F34 <B 0>",
    )
    .await;
    assert!(eq.state().reports.is_empty());
    assert!(eq.state().links.is_empty());
    subscribe_lot_started(&host).await;
    host.check("S2F33 W <L [2] <U4 1> <L [0]>>", "S2F34 <B 0>")
        .await;
    assert!(eq.state().reports.is_empty() && eq.state().links.is_empty());
}

#[tokio::test]
async fn remote_commands() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check(
        r#"S2F41 W <L [2] <A "START"> <L [1] <L [2] <A "LOT"> <A "L1">>>>"#,
        "S2F42 <L [2] <B 0> <L [0]>>",
    )
    .await;
    host.check(
        r#"S2F41 W <L [2] <A "STOP"> <L [0]>>"#,
        "S2F42 <L [2] <B 4> <L [0]>>",
    )
    .await;
    host.check(
        r#"S2F41 W <L [2] <A "JUMP"> <L [0]>>"#,
        "S2F42 <L [2] <B 1> <L [0]>>",
    )
    .await;
    eq.set_control_state(ControlState::OnlineLocal);
    host.check(
        r#"S2F41 W <L [2] <A "START"> <L [0]>>"#,
        "S2F42 <L [2] <B 2> <L [0]>>",
    )
    .await;
    let commands = eq.state().commands;
    assert_eq!(commands.len(), 4);
    assert_eq!(
        commands[0],
        ("START".into(), vec![("LOT".into(), Item::ascii("L1"))])
    );
}

#[tokio::test]
async fn alarms() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    host.check(
        "S5F5 W <U4 [0]>",
        r#"S5F6 <L [2] <L [3] <B 4> <U4 7001> <A "Overheat">> <L [3] <B 2> <U4 7002> <A "DoorOpen">>>"#,
    )
    .await;
    // A list of IDs works as well as a vector; an unknown alarm has zero-length ALCD/ALTX.
    host.check(
        "S5F5 W <L [2] <U4 7002> <U4 9>>",
        r#"S5F6 <L [2] <L [3] <B 2> <U4 7002> <A "DoorOpen">> <L [3] <B> <U4 9> <A "">>>"#,
    )
    .await;
    host.check("S5F7 W", "S5F8 <L [0]>").await;

    // Disabled: the state changes, nothing is sent.
    assert_eq!(eq.set_alarm(7002u32).await.unwrap(), Delivery::NotEnabled);
    assert!(eq.state().active_alarms.contains(&Id::from(7002u32)));
    host.check(
        "S5F5 W <U4 7002>",
        r#"S5F6 <L [1] <L [3] <B 130> <U4 7002> <A "DoorOpen">>>"#,
    )
    .await;
    assert!(matches!(eq.set_alarm(9u32).await, Err(Error::UnknownId(_))));

    host.check("S5F3 W <L [2] <B 128> <U4 9>>", "S5F4 <B 1>")
        .await;
    host.check("S5F3 W <L [2] <B 128> <U4 7001>>", "S5F4 <B 0>")
        .await;
    host.check(
        "S5F7 W",
        r#"S5F8 <L [1] <L [3] <B 4> <U4 7001> <A "Overheat">>>"#,
    )
    .await;

    // Set: S5F1 with bit 8, then the alarm's set event (when enabled).
    host.check(
        "S2F37 W <L [2] <BOOLEAN TRUE> <L [1] <U4 5002>>>",
        "S2F38 <B 0>",
    )
    .await;
    assert_eq!(
        eq.set_alarm(7001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        host.next().await,
        sml(r#"S5F1 W <L [3] <B 132> <U4 7001> <A "Overheat">>"#)
    );
    assert_eq!(
        host.next().await,
        sml("S6F11 W <L [3] <U4 1> <U4 5002> <L [0]>>")
    );
    // Clear: bit 8 off; the clear event is not enabled.
    assert_eq!(
        eq.clear_alarm(7001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        host.next().await,
        sml(r#"S5F1 W <L [3] <B 4> <U4 7001> <A "Overheat">>"#)
    );
    host.quiet(Duration::from_millis(200)).await;

    // A zero-length ALID enables or disables every alarm.
    host.check("S5F3 W <L [2] <B 128> <U4 [0]>>", "S5F4 <B 0>")
        .await;
    assert_eq!(eq.state().enabled_alarms.len(), 2);
    host.check("S5F3 W <L [2] <B 0> <U4 [0]>>", "S5F4 <B 0>")
        .await;
    assert!(eq.state().enabled_alarms.is_empty());
}

#[tokio::test]
async fn process_programs() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check(r#"S7F19 W"#, r#"S7F20 <L [1] <A "RECIPE-A">>"#)
        .await;
    host.check(r#"S7F1 W <L [2] <A "RECIPE-B"> <U4 6>>"#, "S7F2 <B 0>")
        .await;
    host.check(r#"S7F3 W <L [2] <A "RECIPE-B"> <B 1 2 3>>"#, "S7F4 <B 0>")
        .await;
    host.check(
        r#"S7F5 W <A "RECIPE-B">"#,
        r#"S7F6 <L [2] <A "RECIPE-B"> <B 1 2 3>>"#,
    )
    .await;
    host.check(r#"S7F5 W <A "NONE">"#, "S7F6 <L [0]>").await;
    host.check(
        r#"S7F19 W"#,
        r#"S7F20 <L [2] <A "RECIPE-A"> <A "RECIPE-B">>"#,
    )
    .await;
    // ACKC7 4: a PPID that does not exist; nothing is deleted.
    host.check(
        r#"S7F17 W <L [2] <A "RECIPE-A"> <A "NONE">>"#,
        "S7F18 <B 4>",
    )
    .await;
    host.check(r#"S7F17 W <L [1] <A "RECIPE-A">>"#, "S7F18 <B 0>")
        .await;
    host.check(r#"S7F19 W"#, r#"S7F20 <L [1] <A "RECIPE-B">>"#)
        .await;
    host.check(r#"S7F17 W <L [0]>"#, "S7F18 <B 0>").await;
    assert!(eq.state().process_programs.is_empty());
}

#[tokio::test]
async fn terminal() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    host.check(r#"S10F3 W <L [2] <B 0> <A "hello">>"#, "S10F4 <B 0>")
        .await;
    host.check(
        r#"S10F5 W <L [2] <B 1> <L [2] <A "a"> <A "b">>>"#,
        "S10F6 <B 0>",
    )
    .await;
    assert_eq!(
        eq.state().terminal,
        vec![
            (0, vec!["hello".to_string()]),
            (1, vec!["a".into(), "b".into()])
        ]
    );
    assert_eq!(
        eq.send_terminal(0, "operator here").await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        host.next().await,
        sml(r#"S10F1 W <L [2] <B 0> <A "operator here">>"#)
    );
}

#[tokio::test]
async fn control_state() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    subscribe_lot_started(&host).await;
    host.check("S1F17 W", "S1F18 <B 2>").await;
    host.check("S1F15 W", "S1F16 <B 0>").await;
    assert_eq!(eq.state().control_state, ControlState::HostOffline);
    // Off-line: only S1F13 and S1F17 are answered, and the equipment sends nothing.
    assert!(host.ask("S1F3 W <L [0]>").await.is_abort());
    assert!(host.ask("S1F1 W").await.is_abort());
    assert!(host.ask("S1F13 W <L [0]>").await.function() == 14);
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::Offline);
    assert_eq!(eq.send_terminal(0, "x").await.unwrap(), Delivery::Offline);
    host.quiet(Duration::from_millis(100)).await;
    // S1F17 returns to the on-line state it left.
    host.check("S1F17 W", "S1F18 <B 0>").await;
    assert_eq!(eq.state().control_state, ControlState::OnlineRemote);
    host.check("S1F3 W <L [1] <U4 1099>>", "S1F4 <L [1] <U1 5>>")
        .await;
    eq.set_control_state(ControlState::OnlineLocal);
    host.check("S1F15 W", "S1F16 <B 0>").await;
    host.check("S1F17 W", "S1F18 <B 0>").await;
    host.check("S1F3 W <L [1] <U4 1099>>", "S1F4 <L [1] <U1 4>>")
        .await;
    // Taken off-line at the tool: S1F17 is refused.
    eq.set_control_state(ControlState::EquipmentOffline);
    host.check("S1F17 W", "S1F18 <B 1>").await;
}

#[tokio::test]
async fn unknown_and_illegal_messages_are_refused_with_stream_9() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    let refused = |r: Result<Option<secs2::Message>, hsms::Error>| match r {
        Err(hsms::Error::Refused(s9)) => s9,
        other => panic!("expected a refusal, got {other:?}"),
    };
    assert_eq!(
        refused(host.hsms.send(sml("S1F99 W")).await),
        S9Error::UnrecognizedFunction
    );
    assert_eq!(
        refused(host.hsms.send(sml("S64F1 W")).await),
        S9Error::UnrecognizedStream
    );
    assert_eq!(
        refused(host.hsms.send(sml("S2F33 W <A \"nonsense\">")).await),
        S9Error::IllegalData
    );
    assert_eq!(
        refused(host.hsms.send(sml("S2F41 W <L [0]>")).await),
        S9Error::IllegalData
    );
    // The S9 messages themselves reach the host, with the refused header as MHEAD.
    let s9 = host.next().await;
    assert_eq!((s9.stream(), s9.function(), s9.w_bit()), (9, 5, false));
    assert_eq!(s9.body().unwrap().as_bytes().unwrap().len(), 10);
}

#[tokio::test]
async fn strict_communication() {
    let eq = start(tool().strict_communication(true)).await;
    let host = Host::connect(&eq).await;
    assert!(host.ask("S1F3 W <L [0]>").await.is_abort());
    assert_eq!(
        eq.send_terminal(0, "x").await.unwrap(),
        Delivery::NotCommunicating
    );
    host.ask("S1F13 W <L [0]>").await;
    assert_eq!(host.ask("S1F3 W <L [0]>").await.function(), 4);
    assert_eq!(
        eq.send_terminal(0, "x").await.unwrap(),
        Delivery::Acknowledged(0)
    );
}

#[tokio::test]
async fn equipment_ids_in_another_format() {
    let eq = start(tool().id_format(Format::U2)).await;
    let mut host = Host::connect(&eq).await;
    // The host defines with I4: matched by value, sent back as U2.
    host.check(
        "S2F33 W <L [2] <I4 1> <L [1] <L [2] <I4 100> <L [1] <I4 1001>>>>>",
        "S2F34 <B 0>",
    )
    .await;
    host.check(
        "S2F35 W <L [2] <I4 1> <L [1] <L [2] <I4 5001> <L [1] <I4 100>>>>>",
        "S2F36 <B 0>",
    )
    .await;
    host.check(
        "S2F37 W <L [2] <BOOLEAN TRUE> <L [1] <I4 5001>>>",
        "S2F38 <B 0>",
    )
    .await;
    eq.trigger(5001u32).await.unwrap();
    assert_eq!(
        host.next().await,
        sml("S6F11 W <L [3] <U2 1> <U2 5001> <L [1] <L [2] <U2 100> <L [1] <F4 72.5>>>>>")
    );
    let text = start(tool().id_format(Format::Ascii)).await;
    let host = Host::connect(&text).await;
    host.check(
        "S1F23 W <L [1] <U4 5002>>",
        r#"S1F24 <L [1] <L [3] <A "5002"> <A "OverheatSet"> <L [1] <A "1001">>>>"#,
    )
    .await;
}

#[tokio::test]
async fn invalid_configurations_are_refused() {
    let at = "127.0.0.1:0".parse().unwrap();
    let invalid = |r: Result<secs_testkit::Equipment, Error>| matches!(r, Err(Error::InvalidConfig(_)));
    assert!(invalid(tool().id_format(Format::F4).listen(at).await));
    assert!(invalid(tool().device_id(0x8000).listen(at).await));
    assert!(invalid(
        tool()
            .collection_event(9u32, "Bad", [42u32])
            .listen(at)
            .await
    ));
    assert!(invalid(
        tool()
            .alarm(9u32, 1, "x")
            .alarm_events(9u32, 5001u32, 42u32)
            .listen(at)
            .await
    ));
}
