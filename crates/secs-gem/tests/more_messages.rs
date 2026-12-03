//! Traces, annotated and individual reports, spooling, variable limits, enhanced remote
//! commands, multi-block inquire, and what the host answers by itself (S6F1, S6F13, S6F5,
//! S2F17), against a scripted equipment.

mod common;

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use secs_gem::messages::s2::{LimitDefinition, TraceRequest, VariableLimits};
use secs_gem::{AckKind, Error, GemEvent, GemHost, Id};
use secs2::Item;

/// Runs `call` on the host while the equipment answers the request `name` with `reply`;
/// returns the request as sent and the call's result.
async fn exchange<T, F, Fut>(
    eq: &mut Equipment,
    host: &GemHost,
    call: F,
    name: &str,
    reply: &str,
) -> (String, T)
where
    F: FnOnce(GemHost) -> Fut,
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let task = tokio::spawn(call(host.clone()));
    let request = eq.answer(name, reply).await;
    let result = tokio::time::timeout(PROMPT, task).await.unwrap().unwrap();
    (request.message.to_string(), result)
}

#[tokio::test]
async fn traces_are_started_stopped_and_reported() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |_| {}).await;

    let trace = TraceRequest {
        trid: 5u32.into(),
        period: Duration::from_secs(1),
        total_samples: 4,
        group_size: 2,
        svids: vec![1001u32.into(), 1002u32.into()],
    };
    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.start_trace(&trace).await },
        "S2F23",
        "S2F24 <B 0>",
    )
    .await;
    assert_eq!(
        sent,
        r#"S2F23 W <L [5] <U4 5> <A "000001"> <U4 4> <U4 2> <L [2] <U4 1001> <U4 1002>>> ."#
    );
    assert!(r.unwrap().is_ok());

    // Two samples of two SVs in one S6F1, acknowledged before the application sees it.
    let ack = eq
        .send(r#"S6F1 W <L [4] <U4 5> <U4 2> <A "261203101502"> <L [4] <F4 1.5> <U1 1> <F4 1.6> <U1 0>>>"#)
        .await
        .unwrap();
    assert_eq!(ack.to_string(), "S6F2 <B 0x00> .");
    let GemEvent::Trace(data) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Trace(_))).await
    else {
        unreachable!()
    };
    assert_eq!(
        (data.trid, data.sample, data.values.len()),
        (Id::from(5u8), 2, 4)
    );

    let ack = eq.send("S6F1 W <L [2] <U4 5> <U4 3>>").await.unwrap();
    assert_eq!(ack.to_string(), "S6F2 <B 0x01> .", "malformed trace data");
    expect_event(&mut events, |e| matches!(e, GemEvent::Malformed { .. })).await;

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.stop_trace(&5u32.into()).await },
        "S2F23",
        "S2F24 <B 0>",
    )
    .await;
    assert_eq!(
        sent,
        r#"S2F23 W <L [5] <U4 5> <A "000000"> <U4 0> <U4 1> <L [0]>> ."#
    );
    assert!(r.unwrap().is_ok());
    host.close().await;
}

#[tokio::test]
async fn annotated_event_reports_need_no_definition() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |_| {}).await;
    let ack = eq
        .send(r#"S6F13 W <L [3] <U4 1> <U4 2001> <L [1] <L [2] <U4 100> <L [1] <L [2] <U4 1001> <A "LOT-9">>>>>>"#)
        .await
        .unwrap();
    assert_eq!(ack.to_string(), "S6F14 <B 0x00> .");
    let GemEvent::Collection(event) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(event.value(&1001u32.into()), Some(&Item::ascii("LOT-9")));

    let ack = eq.send("S6F13 W <L [2] <U4 1> <U4 2001>>").await.unwrap();
    assert_eq!(ack.to_string(), "S6F14 <B 0x01> .");
    host.close().await;
}

#[tokio::test]
async fn the_host_grants_multi_block_and_gives_its_time() {
    let mut eq = Equipment::start().await;
    let clock: secs_gem::Clock = Arc::new(|| "2026120310151200".to_string());
    let (host, _events) = ready_host(&mut eq, |c| c.clock = clock).await;
    let grant = eq.send("S6F5 W <L [2] <U4 1> <U4 9000>>").await.unwrap();
    assert_eq!(grant.to_string(), "S6F6 <B 0x00> .");
    let time = eq.send("S2F17 W").await.unwrap();
    assert_eq!(time.to_string(), r#"S2F18 <A "2026120310151200"> ."#);
    host.close().await;
}

#[tokio::test]
async fn reports_alarms_terminal_and_spooling() {
    let mut eq = Equipment::start().await;
    let (host, _events) = ready_host(&mut eq, |_| {}).await;

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_annotated_event_report(&2001u32.into()).await },
        "S6F17",
        r#"S6F18 <L [3] <U4 0> <U4 2001> <L [1] <L [2] <U4 100> <L [1] <L [2] <U4 1001> <A "L">>>>>>"#,
    )
    .await;
    assert_eq!(sent, "S6F17 W <U4 2001> .");
    assert_eq!(r.unwrap().value(&1001u32.into()), Some(&Item::ascii("L")));

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_report(&100u32.into()).await },
        "S6F19",
        "S6F20 <L [2] <U1 1> <U1 2>>",
    )
    .await;
    assert_eq!(sent, "S6F19 W <U4 100> .");
    assert_eq!(r.unwrap(), [Item::u1(1), Item::u1(2)]);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_annotated_report(&100u32.into()).await },
        "S6F21",
        "S6F22 <L [1] <L [2] <U4 1001> <U1 1>>>",
    )
    .await;
    assert_eq!(sent, "S6F21 W <U4 100> .");
    assert_eq!(r.unwrap(), [(Id::from(1001u32), Item::u1(1))]);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.enabled_alarms().await },
        "S5F7",
        r#"S5F8 <L [1] <L [3] <B 0x84> <U4 7> <A "door open">>>"#,
    )
    .await;
    assert_eq!(sent, "S5F7 W .");
    assert!(r.unwrap()[0].is_set());

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move {
            h.terminal_display_lines(0, &["LOT 7", "check the door"])
                .await
        },
        "S10F5",
        "S10F6 <B 0>",
    )
    .await;
    assert_eq!(
        sent,
        r#"S10F5 W <L [2] <B 0x00> <L [2] <A "LOT 7"> <A "check the door">>> ."#
    );
    assert!(r.unwrap().is_ok());

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.reset_spooling(&[(6, vec![11])]).await },
        "S2F43",
        "S2F44 <L [2] <B 1> <L [1] <L [3] <U1 6> <B 1> <L [1] <U1 11>>>>>",
    )
    .await;
    assert_eq!(sent, "S2F43 W <L [1] <L [2] <U1 6> <L [1] <U1 11>>>> .");
    let r = r.unwrap();
    assert_eq!(r.rspack.meaning(), "spooling setup rejected");
    assert_eq!(
        r.streams[0].strack.meaning(),
        "spooling not allowed for the stream"
    );

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_spooled_data(false).await },
        "S6F23",
        "S6F24 <B 0>",
    )
    .await;
    assert_eq!(sent, "S6F23 W <U1 0> .");
    assert_eq!(r.unwrap().kind, AckKind::Rsda);
    host.close().await;
}

#[tokio::test]
async fn commands_limits_and_loopback() {
    let mut eq = Equipment::start().await;
    let (host, _events) = ready_host(&mut eq, |_| {}).await;

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.remote_command(Item::ascii("STOP")).await },
        "S2F21",
        "S2F22 <B 1>",
    )
    .await;
    assert_eq!(sent, r#"S2F21 W <A "STOP"> ."#);
    assert_eq!(r.unwrap().meaning(), "command does not exist");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move {
            h.enhanced_host_command(
                "",
                Item::ascii("START"),
                &[(
                    Item::ascii("LOTS"),
                    Item::list([Item::ascii("L1"), Item::ascii("L2")]),
                )],
            )
            .await
        },
        "S2F49",
        "S2F50 <L [2] <B 4> <L [0]>>",
    )
    .await;
    assert_eq!(
        sent,
        r#"S2F49 W <L [4] <U4 1> <A ""> <A "START"> <L [1] <L [2] <A "LOTS"> <L [2] <A "L1"> <A "L2">>>>> ."#
    );
    assert!(r.unwrap().hcack.is_accepted());

    let limits = vec![VariableLimits {
        vid: 9u32.into(),
        limits: vec![LimitDefinition {
            limitid: 1,
            deadband: Some((Item::f4(80.0), Item::f4(75.0))),
        }],
    }];
    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.define_variable_limits(&limits).await },
        "S2F45",
        "S2F46 <L [2] <B 0> <L [0]>>",
    )
    .await;
    assert_eq!(
        sent,
        "S2F45 W <L [2] <U4 1> <L [1] <L [2] <U4 9> <L [1] <L [2] <B 0x01> <L [2] <F4 80.0> <F4 75.0>>>>>>> ."
    );
    assert!(r.unwrap().vlaack.is_ok());

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.variable_limits(&[9u32.into()]).await },
        "S2F47",
        r#"S2F48 <L [1] <L [2] <U4 9> <L [4] <A "C"> <F4 0> <F4 300> <L [0]>>>>"#,
    )
    .await;
    assert_eq!(sent, "S2F47 W <L [1] <U4 9>> .");
    assert_eq!(r.unwrap()[0].1.as_ref().unwrap().units, "C");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.loopback(&[1, 2, 3]).await },
        "S2F25",
        "S2F26 <B 1 2 3>",
    )
    .await;
    assert_eq!(sent, "S2F25 W <B 0x01 0x02 0x03> .");
    assert_eq!(r.unwrap(), [1, 2, 3]);
    host.close().await;
}

/// Eleven reports of twenty VIDs: an S2F33 body well over one SECS-I block.
fn many_reports() -> Vec<secs_gem::ReportDefinition> {
    (0..11u32)
        .map(|r| secs_gem::ReportDefinition::new(r, (0..20u32).map(|v| r * 100 + v)))
        .collect()
}

#[tokio::test]
async fn multi_block_inquire_comes_first_when_configured() {
    let mut eq = Equipment::start().await;
    let (host, _events) = ready_host(&mut eq, |c| c.multi_block_inquire = true).await;

    // A short message goes straight out.
    let call = tokio::spawn({
        let host = host.clone();
        async move {
            host.define_reports(&[secs_gem::ReportDefinition::new(1u32, [1u32])])
                .await
        }
    });
    eq.answer("S2F33", "S2F34 <B 0>").await;
    assert!(call.await.unwrap().unwrap().is_ok());

    // A long one is announced, then sent.
    let call = tokio::spawn({
        let host = host.clone();
        async move { host.define_reports(&many_reports()).await }
    });
    let inquire = eq.answer("S2F39", "S2F40 <B 0>").await;
    let length = inquire
        .message
        .body()
        .unwrap()
        .get(1)
        .unwrap()
        .to_u64()
        .unwrap();
    let s2f33 = eq.answer("S2F33", "S2F34 <B 0>").await;
    assert_eq!(length as usize, s2f33.message.encode_body().unwrap().len());
    assert!(call.await.unwrap().unwrap().is_ok());

    // Not granted: not sent.
    let call = tokio::spawn({
        let host = host.clone();
        async move { host.define_reports(&many_reports()).await }
    });
    eq.answer("S2F39", "S2F40 <B 2>").await;
    let r = call.await.unwrap();
    assert!(
        matches!(&r, Err(Error::NotGranted(grant)) if grant.meaning() == "no space available"),
        "{r:?}"
    );
    eq.quiet(Duration::from_millis(300)).await;
    host.close().await;
}

#[tokio::test]
async fn without_the_setting_no_inquire_is_sent() {
    let mut eq = Equipment::start().await;
    let (host, _events) = ready_host(&mut eq, |_| {}).await;
    let call = tokio::spawn({
        let host = host.clone();
        async move { host.define_reports(&many_reports()).await }
    });
    eq.answer("S2F33", "S2F34 <B 0>").await;
    assert!(call.await.unwrap().unwrap().is_ok());
    host.close().await;
}

#[tokio::test]
async fn built_in_reports_are_decoded_without_s2f33() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = ready_host(&mut eq, |c| {
        c.predefined_reports = vec![secs_gem::ReportDefinition::new(1u32, [10u32, 11])];
        // The equipment numbers its reports per event: RPTID 1 of event 500 is another one.
        c.predefined_event_reports =
            vec![(500u32.into(), secs_gem::ReportDefinition::new(1u32, [20u32]))];
    })
    .await;
    // Nothing is defined at initialization: the reports are already there.
    eq.quiet(Duration::from_millis(200)).await;

    eq.send("S6F11 W <L [3] <U4 1> <U4 400> <L [1] <L [2] <U4 1> <L [2] <U1 1> <U1 2>>>>>")
        .await;
    let GemEvent::Collection(e) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(e.value(&11u32.into()), Some(&Item::u1(2)));

    eq.send("S6F11 W <L [3] <U4 2> <U4 500> <L [1] <L [2] <U4 1> <L [1] <U1 9>>>>>")
        .await;
    let GemEvent::Collection(e) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(e.value(&20u32.into()), Some(&Item::u1(9)));

    // Deleting the host's reports leaves the built-in ones.
    let call = tokio::spawn({
        let host = host.clone();
        async move { host.delete_all_reports().await }
    });
    eq.answer("S2F33", "S2F34 <B 0>").await;
    call.await.unwrap().unwrap();
    assert!(host.reports().get(&1u32.into()).is_some());
    host.close().await;
}

#[tokio::test]
async fn communications_can_be_established_with_s1f1() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| c.establish = secs_gem::Establish::S1f1).await;
    eq.answer("S1F1", "S1F0").await; // not yet
    eq.answer("S1F1", r#"S1F2 <L [2] <A "OLD-TOOL"> <A "0.9">>"#)
        .await;
    let GemEvent::Initialized(report) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await
    else {
        unreachable!()
    };
    assert_eq!(
        (report.online.mdln.as_str(), report.establish_attempts),
        ("OLD-TOOL", 2)
    );
    assert_eq!(host.comm_state(), secs_gem::CommState::Communicating);
    host.close().await;
}
