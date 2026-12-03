//! Every host request against a scripted equipment: the exact message sent, the reply
//! parsed, and the error paths.

mod common;

use std::future::Future;

use common::*;
use secs_gem::messages::s7::ProcessProgram;
use secs_gem::{AckKind, ControlState, Error, EventLink, GemHost, Id, ReportDefinition};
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
    (request.message.to_string(), task.await.unwrap())
}

async fn setup() -> (Equipment, GemHost, secs_gem::GemEvents) {
    let mut eq = Equipment::start().await;
    let (host, events) = ready_host(&mut eq, |_| {}).await;
    (eq, host, events)
}

#[tokio::test]
async fn stream_1() {
    let (mut eq, host, _e) = setup().await;

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.are_you_there().await },
        "S1F1",
        r#"S1F2 <L [2] <A "EQ"> <A "2">>"#,
    )
    .await;
    assert_eq!(sent, "S1F1 W .");
    assert_eq!(r.unwrap().softrev, "2");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.status_values(&[1u32.into(), 2u32.into()]).await },
        "S1F3",
        r#"S1F4 <L [2] <U1 5> <A "IDLE">>"#,
    )
    .await;
    assert_eq!(sent, "S1F3 W <L [2] <U4 1> <U4 2>> .");
    assert_eq!(r.unwrap(), vec![Item::u1(5), Item::ascii("IDLE")]);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.status_variable_names(&[]).await },
        "S1F11",
        r#"S1F12 <L [1] <L [3] <U4 1> <A "Clock"> <A "">>>"#,
    )
    .await;
    assert_eq!(sent, "S1F11 W <L [0]> .");
    assert_eq!(r.unwrap()[0].name, "Clock");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.data_variable_names(&[]).await },
        "S1F21",
        r#"S1F22 <L [1] <L [3] <U4 9> <A "Temp"> <A "C">>>"#,
    )
    .await;
    assert_eq!(sent, "S1F21 W <L [0]> .");
    assert_eq!(r.unwrap()[0].units, "C");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.event_names(&[]).await },
        "S1F23",
        r#"S1F24 <L [1] <L [3] <U4 2001> <A "LotStart"> <L [1] <U4 1>>>>"#,
    )
    .await;
    assert_eq!(sent, "S1F23 W <L [0]> .");
    assert_eq!(r.unwrap()[0].vids, vec![Id::from(1u8)]);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_online().await },
        "S1F17",
        "S1F18 <B 1>",
    )
    .await;
    assert_eq!(sent, "S1F17 W .");
    assert_eq!(r.unwrap().to_string(), "ONLACK 1 (online not allowed)");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_offline().await },
        "S1F15",
        "S1F16 <B 0>",
    )
    .await;
    assert_eq!(sent, "S1F15 W .");
    assert!(r.unwrap().is_ok());

    let (_, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.control_state(Some(&7u32.into())).await },
        "S1F3",
        "S1F4 <L [1] <B 4>>",
    )
    .await;
    assert_eq!(r.unwrap(), ControlState::OnlineLocal);
    assert!(matches!(
        host.control_state(None).await,
        Err(Error::NotConfigured(_))
    ));
    host.close().await;
}

#[tokio::test]
async fn stream_2() {
    let (mut eq, host, _e) = setup().await;

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.equipment_constants(&[10u32.into()]).await },
        "S2F13",
        "S2F14 <L [1] <U2 30>>",
    )
    .await;
    assert_eq!(sent, "S2F13 W <L [1] <U4 10>> .");
    assert_eq!(r.unwrap(), vec![Item::u2(30)]);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move {
            h.set_equipment_constants(&[(10u32.into(), Item::u2(45))])
                .await
        },
        "S2F15",
        "S2F16 <B 3>",
    )
    .await;
    assert_eq!(sent, "S2F15 W <L [1] <L [2] <U4 10> <U2 45>>> .");
    assert_eq!(r.unwrap().code, 3);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.equipment_constant_names(&[]).await },
        "S2F29",
        r#"S2F30 <L [1] <L [6] <U4 10> <A "T"> <U2 1> <U2 60> <U2 30> <A "s">>>"#,
    )
    .await;
    assert_eq!(sent, "S2F29 W <L [0]> .");
    assert_eq!(r.unwrap()[0].default, Item::u2(30));

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.date_time().await },
        "S2F17",
        r#"S2F18 <A "2026120310300000">"#,
    )
    .await;
    assert_eq!(sent, "S2F17 W .");
    assert_eq!(r.unwrap(), "2026120310300000");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.set_date_time("261203103000").await },
        "S2F31",
        "S2F32 <B 0>",
    )
    .await;
    assert_eq!(sent, r#"S2F31 W <A "261203103000"> ."#);
    assert!(r.unwrap().is_ok());

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move {
            h.define_reports(&[ReportDefinition::new(5u32, [6u32])])
                .await
        },
        "S2F33",
        "S2F34 <B 0>",
    )
    .await;
    assert_eq!(
        sent,
        "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 5> <L [1] <U4 6>>>>> ."
    );
    assert!(r.unwrap().is_ok());
    assert!(
        host.reports().get(&5u32.into()).is_some(),
        "recorded on DRACK 0"
    );

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.delete_all_reports().await },
        "S2F33",
        "S2F34 <B 0>",
    )
    .await;
    assert_eq!(sent, "S2F33 W <L [2] <U4 1> <L [0]>> .");
    assert!(r.unwrap().is_ok());
    assert!(
        host.reports().get(&5u32.into()).is_none(),
        "forgotten on delete"
    );

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move {
            h.link_events(&[EventLink::new(9u32, Vec::<u32>::new())])
                .await
        },
        "S2F35",
        "S2F36 <B 0>",
    )
    .await;
    assert_eq!(
        sent, "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 9> <L [0]>>>> .",
        "an empty link unlinks"
    );
    assert_eq!(r.unwrap().kind, AckKind::Lrack);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.enable_events(true, &[]).await },
        "S2F37",
        "S2F38 <B 0>",
    )
    .await;
    assert_eq!(sent, "S2F37 W <L [2] <BOOLEAN TRUE> <L [0]>> .");
    assert!(r.unwrap().is_ok());

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move {
            h.host_command(
                "START",
                &[
                    (Item::ascii("LOT"), Item::ascii("L1")),
                    (Item::ascii("QTY"), Item::u4(25)),
                ],
            )
            .await
        },
        "S2F41",
        r#"S2F42 <L [2] <B 4> <L [0]>>"#,
    )
    .await;
    assert_eq!(
        sent,
        r#"S2F41 W <L [2] <A "START"> <L [2] <L [2] <A "LOT"> <A "L1">> <L [2] <A "QTY"> <U4 25>>>> ."#
    );
    let reply = r.unwrap();
    assert!(
        !reply.hcack.is_ok() && reply.hcack.is_accepted(),
        "HCACK 4: will be performed later"
    );
    host.close().await;
}

#[tokio::test]
async fn streams_5_6_7_10() {
    let mut eq = Equipment::start().await;
    let (host, _e) = ready_host(&mut eq, |c| c.ids.alid = secs_gem::IdFormat::U2).await;

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.enable_alarms(false, Some(&3u32.into())).await },
        "S5F3",
        "S5F4 <B 0>",
    )
    .await;
    assert_eq!(sent, "S5F3 W <L [2] <B 0x00> <U2 3>> .");
    assert!(r.unwrap().is_ok());

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.list_alarms(&[]).await },
        "S5F5",
        r#"S5F6 <L [1] <L [3] <B 0x81> <U2 3> <A "Vacuum">>>"#,
    )
    .await;
    assert_eq!(sent, "S5F5 W <U2> .");
    let alarms = r.unwrap();
    assert!(alarms[0].is_set() && alarms[0].category() == 1);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_event_report(&2001u32.into()).await },
        "S6F15",
        r#"S6F16 <L [3] <U4 1> <U4 2001> <L [1] <L [2] <U4 100> <L [1] <A "L1">>>>>"#,
    )
    .await;
    assert_eq!(sent, "S6F15 W <U4 2001> .");
    let event = r.unwrap();
    assert_eq!(event.reports[0].values, vec![Item::ascii("L1")]);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.process_program_inquire("R1", 5).await },
        "S7F1",
        "S7F2 <B 0>",
    )
    .await;
    assert_eq!(sent, r#"S7F1 W <L [2] <A "R1"> <U4 5>> ."#);
    assert!(r.unwrap().is_ok());

    let program = ProcessProgram {
        ppid: "R1".into(),
        body: Item::binary(vec![1, 2, 3, 4, 5]),
    };
    let (sent, r) = exchange(
        &mut eq,
        &host,
        move |h| async move { h.send_process_program(&program).await },
        "S7F3",
        "S7F4 <B 0>",
    )
    .await;
    assert_eq!(
        sent,
        r#"S7F3 W <L [2] <A "R1"> <B 0x01 0x02 0x03 0x04 0x05>> ."#
    );
    assert!(r.unwrap().is_ok());

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_process_program("R1").await },
        "S7F5",
        r#"S7F6 <L [2] <A "R1"> <B 0x09>>"#,
    )
    .await;
    assert_eq!(sent, r#"S7F5 W <A "R1"> ."#);
    assert_eq!(r.unwrap().unwrap().body, Item::binary(vec![9]));

    let (_, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.request_process_program("NOPE").await },
        "S7F5",
        "S7F6 <L [0]>",
    )
    .await;
    assert_eq!(r.unwrap(), None);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.delete_process_programs(&["R1"]).await },
        "S7F17",
        "S7F18 <B 4>",
    )
    .await;
    assert_eq!(sent, r#"S7F17 W <L [1] <A "R1">> ."#);
    assert_eq!(r.unwrap().meaning(), "PPID not found");

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.process_program_list().await },
        "S7F19",
        r#"S7F20 <L [2] <A "R1"> <A "R2">>"#,
    )
    .await;
    assert_eq!(sent, "S7F19 W .");
    assert_eq!(r.unwrap(), vec!["R1", "R2"]);

    let (sent, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.terminal_display(0, "Lot L1 done").await },
        "S10F3",
        "S10F4 <B 0>",
    )
    .await;
    assert_eq!(sent, r#"S10F3 W <L [2] <B 0x00> <A "Lot L1 done">> ."#);
    assert!(r.unwrap().is_ok());
    host.close().await;
}

#[tokio::test]
async fn error_paths() {
    let (mut eq, host, _e) = setup().await;

    // Aborted.
    let (_, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.date_time().await },
        "S2F17",
        "S2F0",
    )
    .await;
    assert!(matches!(r, Err(Error::Aborted { stream: 2 })), "{r:?}");

    // A reply of the right S/F but the wrong shape.
    let (_, r) = exchange(
        &mut eq,
        &host,
        |h| async move { h.are_you_there().await },
        "S1F1",
        "S1F2 <U4 1>",
    )
    .await;
    match r {
        Err(Error::Format { message, detail }) => {
            assert_eq!(message, "S1F2");
            assert!(detail.contains("not a list"), "{detail}");
        }
        other => panic!("{other:?}"),
    }

    // No reply within T3.
    let task = tokio::spawn({
        let host = host.clone();
        async move { host.date_time().await }
    });
    eq.expect("S2F17").await;
    assert!(matches!(
        task.await.unwrap(),
        Err(Error::Hsms(hsms::Error::ReplyTimeout {
            stream: 2,
            function: 17
        }))
    ));

    // An ID that does not fit: nothing is sent.
    let r = host.status_values(&[Id::from(-5i32)]).await;
    assert!(matches!(r, Err(Error::IdFormat { .. })), "{r:?}");
    eq.quiet(std::time::Duration::from_millis(200)).await;

    // After close.
    host.close().await;
    let r = host.are_you_there().await;
    assert!(matches!(r, Err(Error::Hsms(hsms::Error::Closed))), "{r:?}");
    assert!(matches!(
        host.wait_communicating().await,
        Err(Error::Hsms(hsms::Error::Closed))
    ));
}
