//! What the equipment sends: event reports, alarms, terminal text, S1F1, stream 9, the
//! unhandled — answered by the GEM layer before the application sees them.

mod common;

use std::time::{Duration, Instant};

use common::*;
use secs_gem::{GemEvent, Id, ReportDefinition, TransportEvent, Unhandled};
use secs2::Item;

async fn host_with_reports(eq: &mut Equipment) -> (secs_gem::GemHost, secs_gem::GemEvents) {
    let (host, mut events) = host_with(eq, |c| {
        c.reports = vec![
            ReportDefinition::new(100u32, [1001u32, 1002]),
            ReportDefinition::new(101u32, [2001u32]),
        ];
    })
    .await;
    eq.accept_communications().await;
    eq.answer("S2F37", "S2F38 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await;
    (host, events)
}

#[tokio::test]
async fn event_report_is_acknowledged_and_named() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with_reports(&mut eq).await;

    // The equipment may send RPTID/VIDs in a narrower format than the host defined them.
    let ack = eq
        .send(r#"S6F11 W <L [3] <U4 5> <U2 3000> <L [2] <L [2] <U2 100> <L [2] <A "LOT-1"> <F4 72.5>>> <L [2] <U4 777> <L [1] <U1 9>>>>>"#)
        .await
        .unwrap();
    assert_eq!(ack.to_string(), "S6F12 <B 0x00> .");

    let event = match expect_event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await {
        GemEvent::Collection(event) => event,
        _ => unreachable!(),
    };
    assert_eq!(
        (event.dataid.clone(), event.ceid.clone()),
        (Id::from(5u8), Id::from(3000u32))
    );
    assert_eq!(event.value(&1001u32.into()), Some(&Item::ascii("LOT-1")));
    assert_eq!(event.value(&1002u32.into()), Some(&Item::f4(72.5)));
    // RPTID 777 was never defined by this host: values kept, not named.
    assert_eq!(event.reports[1].vids, None);
    assert_eq!(event.reports[1].values, vec![Item::u1(9)]);
    host.close().await;
}

#[tokio::test]
async fn acknowledgements_do_not_wait_for_the_application() {
    let mut eq = Equipment::start().await;
    let (host, events) = host_with_reports(&mut eq).await;
    // The application reads nothing while the equipment sends a burst.
    let started = Instant::now();
    for n in 0..50u32 {
        let ack = eq
            .send(&format!("S6F11 W <L [3] <U4 {n}> <U4 3000> <L [0]>>"))
            .await
            .unwrap();
        assert_eq!(ack.function(), 12);
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "acknowledged in {:?}",
        started.elapsed()
    );
    // All fifty are queued for the application, in order.
    let mut events = events;
    for n in 0..50u32 {
        match expect_event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await {
            GemEvent::Collection(e) => assert_eq!(e.dataid, Id::from(n)),
            _ => unreachable!(),
        }
    }
    host.close().await;
}

#[tokio::test]
async fn event_report_without_w_bit_gets_no_reply() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with_reports(&mut eq).await;
    assert_eq!(
        eq.send("S6F11 <L [3] <U4 1> <U4 3000> <L [0]>>").await,
        None
    );
    expect_event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await;
    // No stray S6F12 reaches the equipment.
    eq.quiet(Duration::from_millis(300)).await;
    host.close().await;
}

#[tokio::test]
async fn malformed_event_report_is_refused_with_ackc6_1() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |_| {}).await;
    let ack = eq.send("S6F11 W <L [2] <U4 1> <U4 3000>>").await.unwrap();
    assert_eq!(ack.to_string(), "S6F12 <B 0x01> .");
    match expect_event(&mut events, |e| matches!(e, GemEvent::Malformed { .. })).await {
        GemEvent::Malformed { message, error } => {
            assert_eq!(message.name(), "S6F11");
            assert!(error.contains("event report has 2 elements"), "{error}");
        }
        _ => unreachable!(),
    }
    host.close().await;
}

#[tokio::test]
async fn alarms_are_acknowledged() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |_| {}).await;
    let ack = eq
        .send(r#"S5F1 W <L [3] <B 0x84> <U4 17> <A "T1 HIGH">>"#)
        .await
        .unwrap();
    assert_eq!(ack.to_string(), "S5F2 <B 0x00> .");
    match expect_event(&mut events, |e| matches!(e, GemEvent::Alarm(_))).await {
        GemEvent::Alarm(alarm) => {
            assert!(alarm.is_set());
            assert_eq!(
                (alarm.alid, alarm.text.as_str()),
                (Id::from(17u8), "T1 HIGH")
            );
        }
        _ => unreachable!(),
    }
    let ack = eq.send("S5F1 W <L [1] <B 0>>").await.unwrap();
    assert_eq!(ack.to_string(), "S5F2 <B 0x01> .", "malformed alarm");
    expect_event(&mut events, |e| matches!(e, GemEvent::Malformed { .. })).await;
    host.close().await;
}

#[tokio::test]
async fn terminal_text_is_acknowledged() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |_| {}).await;
    let ack = eq
        .send(r#"S10F1 W <L [2] <B 0> <A "Door open">>"#)
        .await
        .unwrap();
    assert_eq!(ack.to_string(), "S10F2 <B 0x00> .");
    match expect_event(&mut events, |e| matches!(e, GemEvent::Terminal(_))).await {
        GemEvent::Terminal(t) => assert_eq!((t.tid, t.text.as_str()), (0, "Door open")),
        _ => unreachable!(),
    }
    host.close().await;
}

#[tokio::test]
async fn are_you_there_from_the_equipment() {
    let mut eq = Equipment::start().await;
    let (host, _events) = ready_host(&mut eq, |_| {}).await;
    let reply = eq.send("S1F1 W").await.unwrap();
    assert_eq!(reply.to_string(), "S1F2 <L [0]> .");
    host.close().await;
}

#[tokio::test]
async fn unhandled_primary_is_aborted_by_default() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |_| {}).await;
    let reply = eq.send(r#"S7F1 W <L [2] <A "R1"> <U4 10>>"#).await.unwrap();
    assert_eq!(reply.to_string(), "S7F0 .");
    match expect_event(&mut events, |e| matches!(e, GemEvent::Unhandled(_))).await {
        GemEvent::Unhandled(incoming) => assert_eq!(incoming.message.name(), "S7F1"),
        _ => unreachable!(),
    }
    host.close().await;
}

#[tokio::test]
async fn unhandled_primary_is_forwarded_for_the_application_to_answer() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |c| c.unhandled = Unhandled::Forward).await;
    let request = tokio::spawn({
        let eq_hsms = eq.hsms.clone();
        async move {
            eq_hsms
                .send(sml(r#"S7F1 W <L [2] <A "R1"> <U4 10>>"#))
                .await
        }
    });
    let incoming = match expect_event(&mut events, |e| matches!(e, GemEvent::Unhandled(_))).await {
        GemEvent::Unhandled(incoming) => incoming,
        _ => unreachable!(),
    };
    host.reply(&incoming, Some(Item::binary_byte(0)))
        .await
        .unwrap(); // PPGNT 0
    assert_eq!(
        request.await.unwrap().unwrap().unwrap().to_string(),
        "S7F2 <B 0x00> ."
    );
    host.close().await;
}

#[tokio::test]
async fn s9_fails_the_named_request_at_once() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |_| {}).await;
    let call = tokio::spawn({
        let host = host.clone();
        async move { host.data_variable_names(&[]).await }
    });
    let s1f21 = eq.expect("S1F21").await;
    let mhead = Item::binary(s1f21.header.to_bytes().to_vec());
    eq.hsms
        .send(secs2::Message::new(9, 5, false, Some(mhead)).unwrap())
        .await
        .unwrap();
    let result = tokio::time::timeout(PROMPT, call).await.unwrap().unwrap();
    assert!(
        matches!(
            result,
            Err(secs_gem::Error::Hsms(hsms::Error::Refused(
                hsms::S9Error::UnrecognizedFunction
            )))
        ),
        "{result:?}"
    );
    match expect_event(&mut events, |e| matches!(e, GemEvent::EquipmentError(_))).await {
        GemEvent::EquipmentError(s9) => assert!(
            s9.to_string()
                .starts_with("S9F5 unrecognized function: S1F21 W")
        ),
        _ => unreachable!(),
    }
    host.close().await;
}

#[tokio::test]
async fn transport_events_are_passed_on() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |_| {}).await;
    expect_event(&mut events, |e| {
        matches!(
            e,
            GemEvent::Transport(TransportEvent::Hsms(hsms::Event::Connected { .. }))
        )
    })
    .await;
    expect_event(&mut events, |e| {
        matches!(
            e,
            GemEvent::Transport(TransportEvent::Hsms(hsms::Event::Selected))
        )
    })
    .await;
    eq.accept_communications().await;
    host.close().await;
    expect_event(&mut events, |e| {
        matches!(
            e,
            GemEvent::Transport(TransportEvent::Hsms(hsms::Event::Disconnected {
                reason: hsms::DisconnectReason::Shutdown
            }))
        )
    })
    .await;
    // And then the stream ends.
    let end = tokio::time::timeout(PROMPT, async { while events.recv().await.is_some() {} }).await;
    assert!(end.is_ok(), "the event stream ends after close");
}

#[tokio::test]
async fn dropping_the_host_closes_the_connection() {
    let mut eq = Equipment::start().await;
    let (host, events) = ready_host(&mut eq, |_| {}).await;
    drop(host);
    drop(events);
    let deadline = Instant::now() + PROMPT;
    loop {
        match tokio::time::timeout(Duration::from_millis(100), eq.events.recv()).await {
            Ok(Some(hsms::Event::Disconnected { .. })) => break,
            _ if Instant::now() > deadline => panic!("the host stayed connected"),
            _ => {}
        }
    }
}
