//! The model's traces, annotated and individual reports, spooling, variable limits,
//! S2F21/S2F49 remote commands, loopback and multi-block inquire: what a host sends and the
//! exact reply, and the S6F1 a trace produces.

mod common;

use std::time::{Duration, Instant};

use common::*;
use secs2::Item;
use secs_testkit::{ControlState, Delivery, Id};

fn limits_tool() -> secs_testkit::EquipmentBuilder {
    tool().variable_limits(1001u32, "C", Item::f4(0.0), Item::f4(300.0))
}

#[tokio::test]
async fn a_trace_sends_its_samples_in_groups() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    let started = Instant::now();
    // Every 0.1 s, 4 samples of Temp and Pressure, 2 per S6F1.
    host.check(
        r#"S2F23 W <L [5] <U4 7> <A "00000010"> <U4 4> <U4 2> <L [2] <U4 1001> <U4 1002>>>"#,
        "S2F24 <B 0>",
    )
    .await;
    assert_eq!(eq.state().traces[&Id::from(7u8)].group_size, 2);

    let first = host.next().await;
    assert_eq!(first.name(), "S6F1");
    assert!(
        started.elapsed() >= Duration::from_millis(180),
        "two periods"
    );
    let body = first.body().unwrap();
    assert_eq!(body.get(0), Some(&Item::u4(7)));
    assert_eq!(
        body.get(1),
        Some(&Item::u4(2)),
        "SMPLN of the group's last sample"
    );
    assert_eq!(body.get(2).and_then(Item::as_str).map(str::len), Some(16));
    assert_eq!(
        body.get(3),
        Some(&item("<L [4] <F4 72.5> <U2 101> <F4 72.5> <U2 101>>"))
    );

    eq.set_value(1001u32, Item::f4(80.0)).unwrap();
    let second = host.next().await;
    assert_eq!(second.body().unwrap().get(1), Some(&Item::u4(4)));
    assert_eq!(
        second.body().unwrap().get(3).unwrap().get(2),
        Some(&Item::f4(80.0)),
        "values are sampled when due"
    );
    // TOTSMP reached: the trace is over.
    host.quiet(Duration::from_millis(300)).await;
    assert!(eq.state().traces.is_empty());
}

#[tokio::test]
async fn a_trace_can_be_stopped_and_bad_ones_are_refused() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    host.check(
        r#"S2F23 W <L [5] <U4 1> <A "00000010"> <U4 1000> <U4 1> <L [1] <U4 1001>>>"#,
        "S2F24 <B 0>",
    )
    .await;
    assert_eq!(host.next().await.name(), "S6F1");
    host.check(
        r#"S2F23 W <L [5] <U4 1> <A "000000"> <U4 0> <U4 0> <L [0]>>"#,
        "S2F24 <B 0>",
    )
    .await;
    // At most one S6F1 already on its way.
    let _ = tokio::time::timeout(Duration::from_millis(150), host.primaries.recv()).await;
    host.quiet(Duration::from_millis(300)).await;

    let tiaack = |dsper: &str, totsmp: u32, repgsz: u32, svids: &str| {
        format!(r#"S2F23 W <L [5] <U4 2> <A "{dsper}"> <U4 {totsmp}> <U4 {repgsz}> {svids}>"#)
    };
    host.check(&tiaack("000001", 5, 1, "<L [0]>"), "S2F24 <B 1>")
        .await;
    host.check(&tiaack("0001", 5, 1, "<L [1] <U4 1001>>"), "S2F24 <B 3>")
        .await;
    host.check(&tiaack("000000", 5, 1, "<L [1] <U4 1001>>"), "S2F24 <B 3>")
        .await;
    host.check(&tiaack("000001", 5, 1, "<L [1] <U4 9>>"), "S2F24 <B 4>")
        .await;
    host.check(&tiaack("000001", 5, 6, "<L [1] <U4 1001>>"), "S2F24 <B 5>")
        .await;
    assert!(eq.state().traces.is_empty());
}

#[tokio::test]
async fn annotated_and_individual_reports() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    subscribe_lot_started(&host).await;
    host.check(
        "S6F17 W <U4 5001>",
        r#"S6F18 <L [3] <U4 1> <U4 5001> <L [1] <L [2] <U4 100> <L [2] <L [2] <U4 3001> <A "LOT-1">> <L [2] <U4 1001> <F4 72.5>>>>>>"#,
    )
    .await;
    host.check(
        "S6F21 W <U4 100>",
        r#"S6F22 <L [2] <L [2] <U4 3001> <A "LOT-1">> <L [2] <U4 1001> <F4 72.5>>>"#,
    )
    .await;
    host.check("S6F21 W <U4 9>", "S6F22 <L [0]>").await;

    assert_eq!(
        eq.trigger_annotated(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    let s6f13 = host.next().await;
    assert_eq!(
        s6f13.to_string(),
        r#"S6F13 W <L [3] <U4 2> <U4 5001> <L [1] <L [2] <U4 100> <L [2] <L [2] <U4 3001> <A "LOT-1">> <L [2] <U4 1001> <F4 72.5>>>>>> ."#
    );
    assert_eq!(
        eq.trigger_annotated(5002u32).await.unwrap(),
        Delivery::NotEnabled
    );
    assert!(eq.trigger_annotated(9u32).await.is_err());
}

#[tokio::test]
async fn spooling_setup() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check(
        "S2F43 W <L [2] <L [2] <U1 5> <L [0]>> <L [2] <U1 6> <L [1] <U1 11>>>>",
        "S2F44 <L [2] <B 0> <L [0]>>",
    )
    .await;
    assert_eq!(
        eq.state().spooling.into_iter().collect::<Vec<_>>(),
        [(5, vec![]), (6, vec![11])]
    );
    // Stream 1 is never spooled, nor a secondary function; nothing changes.
    host.check(
        "S2F43 W <L [2] <L [2] <U1 1> <L [0]>> <L [2] <U1 6> <L [1] <U1 12>>>>",
        "S2F44 <L [2] <B 1> <L [2] <L [3] <U1 1> <B 1> <L [0]>> <L [3] <U1 6> <B 4> <L [1] <U1 12>>>>>",
    )
    .await;
    assert_eq!(eq.state().spooling.len(), 2);
    host.check("S2F43 W <L [0]>", "S2F44 <L [2] <B 0> <L [0]>>")
        .await;
    assert!(eq.state().spooling.is_empty());
    host.check("S6F23 W <U1 0>", "S6F24 <B 2>").await;
}

#[tokio::test]
async fn variable_limits() {
    let eq = start(limits_tool()).await;
    let host = Host::connect(&eq).await;
    host.check(
        "S2F45 W <L [2] <U4 1> <L [1] <L [2] <U4 1001> <L [2] <L [2] <B 1> <L [2] <F4 250> <F4 240>>> <L [2] <B 2> <L [2] <F4 20> <F4 10>>>>>>>",
        "S2F46 <L [2] <B 0> <L [0]>>",
    )
    .await;
    assert_eq!(eq.state().limits[&Id::from(1001u32)].len(), 2);
    host.check(
        "S2F47 W <L [1] <U4 1001>>",
        r#"S2F48 <L [1] <L [2] <U4 1001> <L [4] <A "C"> <F4 0> <F4 300> <L [2] <L [3] <B 1> <F4 250> <F4 240>> <L [3] <B 2> <F4 20> <F4 10>>>>>>"#,
    )
    .await;
    // Every objection, and nothing changed.
    host.check(
        "S2F45 W <L [2] <U4 1> <L [4] <L [2] <U4 9> <L [0]>> <L [2] <U4 1002> <L [0]>> <L [2] <U4 1001> <L [1] <L [2] <B 3> <L [2] <F4 301> <F4 0>>>>> <L [2] <U4 1001> <L [1] <L [2] <B 3> <L [2] <F4 10> <F4 20>>>>>>>",
        "S2F46 <L [2] <B 1> <L [4] <L [3] <U4 9> <B 1> <L [0]>> <L [3] <U4 1002> <B 2> <L [0]>> <L [3] <U4 1001> <B 4> <L [2] <B 3> <B 3>>> <L [3] <U4 1001> <B 4> <L [2] <B 3> <B 5>>>>>",
    )
    .await;
    assert_eq!(eq.state().limits[&Id::from(1001u32)].len(), 2);
    // Delete limit 2, then all of them.
    host.check(
        "S2F45 W <L [2] <U4 1> <L [1] <L [2] <U4 1001> <L [1] <L [2] <B 2> <L [0]>>>>>>",
        "S2F46 <L [2] <B 0> <L [0]>>",
    )
    .await;
    assert_eq!(eq.state().limits[&Id::from(1001u32)].len(), 1);
    host.check(
        "S2F45 W <L [2] <U4 1> <L [1] <L [2] <U4 1001> <L [0]>>>>",
        "S2F46 <L [2] <B 0> <L [0]>>",
    )
    .await;
    assert!(eq.state().limits.is_empty());
    // Every variable with limits; one without has none.
    host.check(
        "S2F47 W <L [0]>",
        r#"S2F48 <L [1] <L [2] <U4 1001> <L [4] <A "C"> <F4 0> <F4 300> <L [0]>>>>"#,
    )
    .await;
    host.check(
        "S2F47 W <L [1] <U4 1002>>",
        "S2F48 <L [1] <L [2] <U4 1002> <L [0]>>>",
    )
    .await;
}

#[tokio::test]
async fn remote_commands_loopback_and_inquire() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check(r#"S2F21 W <A "START">"#, "S2F22 <B 0>").await;
    host.check(r#"S2F21 W <A "JUMP">"#, "S2F22 <B 1>").await;
    host.check(
        r#"S2F49 W <L [4] <U4 1> <A "PM1"> <A "STOP"> <L [1] <L [2] <A "MODE"> <A "SOFT">>>>"#,
        "S2F50 <L [2] <B 4> <L [0]>>",
    )
    .await;
    let commands = eq.state().commands;
    assert_eq!(commands[0], ("START".to_string(), vec![]));
    assert_eq!(
        commands[2],
        (
            "STOP".to_string(),
            vec![("MODE".to_string(), Item::ascii("SOFT"))]
        )
    );
    eq.set_control_state(ControlState::OnlineLocal);
    host.check(r#"S2F21 W <A "START">"#, "S2F22 <B 2>").await;
    eq.set_control_state(ControlState::OnlineRemote);

    host.check("S2F25 W <B 1 2 255>", "S2F26 <B 1 2 255>").await;
    host.check("S2F39 W <L [2] <U4 1> <U4 5000>>", "S2F40 <B 0>")
        .await;
}

#[tokio::test]
async fn messages_are_spooled_while_the_host_is_away() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    host.check(
        "S1F13 W <L [0]>",
        r#"S1F14 <L [2] <B 0> <L [2] <A "SIM-7"> <A "2.1">>>"#,
    )
    .await;
    subscribe_lot_started(&host).await;
    host.check("S5F3 W <L [2] <B 0x80> <U4 7001>>", "S5F4 <B 0>")
        .await;
    host.check(
        "S2F43 W <L [2] <L [2] <U1 6> <L [1] <U1 11>>> <L [2] <U1 5> <L [0]>>>",
        "S2F44 <L [2] <B 0> <L [0]>>",
    )
    .await;

    // The host goes away: events and alarms of spooled streams are kept.
    host.hsms.close().await;
    tokio::time::timeout(PROMPT, async {
        while eq.is_selected() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::Spooled);
    eq.set_value(1001u32, Item::f4(99.0)).unwrap();
    // S5F1 spooled; its set event (5002) is not enabled.
    assert_eq!(eq.set_alarm(7001u32).await.unwrap(), Delivery::Spooled);
    // S10F1 is not a spooled stream: it fails as before.
    assert!(eq.send_terminal(0, "hello").await.is_err());

    // Back, but not communicating yet: still spooled.
    let mut host = Host::connect(&eq).await;
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::Spooled);
    assert_eq!(eq.state().spool.len(), 3);
    host.check(
        "S1F13 W <L [0]>",
        r#"S1F14 <L [2] <B 0> <L [2] <A "SIM-7"> <A "2.1">>>"#,
    )
    .await;

    // RSDC 0: S6F24 first, then the spool in order, with the values of their time.
    host.check("S6F23 W <U1 0>", "S6F24 <B 0>").await;
    let first = host.next().await;
    assert_eq!(first.name(), "S6F11");
    assert_eq!(
        first
            .body()
            .unwrap()
            .get(2)
            .unwrap()
            .get(0)
            .unwrap()
            .get(1)
            .unwrap()
            .get(1),
        Some(&Item::f4(72.5)),
        "the value when the event happened"
    );
    assert_eq!(host.next().await.name(), "S5F1");
    assert_eq!(host.next().await.name(), "S6F11");
    host.quiet(Duration::from_millis(200)).await;
    assert!(eq.state().spool.is_empty());
    host.check("S6F23 W <U1 0>", "S6F24 <B 2>").await;

    // Now communicating: sent at once.
    assert_eq!(
        eq.trigger(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(host.next().await.name(), "S6F11");
}

#[tokio::test]
async fn the_spool_can_be_purged() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    subscribe_lot_started(&host).await;
    host.check(
        "S2F43 W <L [1] <L [2] <U1 6> <L [0]>>>",
        "S2F44 <L [2] <B 0> <L [0]>>",
    )
    .await;
    // Connected but not communicating (no S1F13 yet).
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::Spooled);
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::Spooled);
    host.check("S6F23 W <U1 1>", "S6F24 <B 0>").await;
    host.quiet(Duration::from_millis(200)).await;
    assert!(eq.state().spool.is_empty());
    host.check("S6F23 W <U1 1>", "S6F24 <B 2>").await;
}

#[tokio::test]
async fn trace_samples_are_spooled_too() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    host.check(
        "S2F43 W <L [1] <L [2] <U1 6> <L [1] <U1 1>>>>",
        "S2F44 <L [2] <B 0> <L [0]>>",
    )
    .await;
    // Not communicating: the samples go to the spool.
    host.check(
        r#"S2F23 W <L [5] <U4 3> <A "00000005"> <U4 3> <U4 1> <L [1] <U4 1001>>>"#,
        "S2F24 <B 0>",
    )
    .await;
    host.quiet(Duration::from_millis(250)).await;
    assert_eq!(eq.state().spool.len(), 3);
    host.check(
        "S1F13 W <L [0]>",
        r#"S1F14 <L [2] <B 0> <L [2] <A "SIM-7"> <A "2.1">>>"#,
    )
    .await;
    host.check("S6F23 W <U1 0>", "S6F24 <B 0>").await;
    for _ in 0..3 {
        assert_eq!(host.next().await.name(), "S6F1");
    }
}

#[tokio::test]
async fn strict_communication_spools_only_spooled_streams() {
    let eq = start(tool().strict_communication(true)).await;
    let host = Host::connect(&eq).await;
    // Before S1F13 every primary but S1F13 is aborted, S2F43 too: set spooling up first.
    host.check(
        "S1F13 W <L [0]>",
        r#"S1F14 <L [2] <B 0> <L [2] <A "SIM-7"> <A "2.1">>>"#,
    )
    .await;
    subscribe_lot_started(&host).await;
    host.check(
        "S2F43 W <L [1] <L [2] <U1 6> <L [0]>>>",
        "S2F44 <L [2] <B 0> <L [0]>>",
    )
    .await;
    host.hsms.close().await;
    let _host = Host::connect(&eq).await;
    // Not communicating on the new connection: stream 6 is spooled, stream 10 is not sent.
    assert_eq!(eq.trigger(5001u32).await.unwrap(), Delivery::Spooled);
    assert_eq!(
        eq.send_terminal(0, "hello").await.unwrap(),
        Delivery::NotCommunicating
    );
}
