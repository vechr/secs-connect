//! Every fault the equipment can produce, and what a host sees of it.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use common::*;
use hsms::{DisconnectReason, Event, Hsms, RejectReason, S9Error, SelectStatus};
use secs2::{Item, Message};
use secs_testkit::{Error, Id, Response};

#[tokio::test]
async fn ignore_lets_the_host_time_out_once() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    eq.once(1, 1, Response::Ignore);
    let started = Instant::now();
    let result = host.hsms.send(sml("S1F1 W")).await;
    assert!(
        matches!(
            result,
            Err(hsms::Error::ReplyTimeout {
                stream: 1,
                function: 1
            })
        ),
        "{result:?}"
    );
    assert!(started.elapsed() >= fast().t3);
    // Used up: the next S1F1 is answered.
    assert_eq!(host.ask("S1F1 W").await.function(), 2);
}

#[tokio::test]
async fn queued_responses_are_used_in_order_ahead_of_handlers() {
    let calls = Arc::new(AtomicU32::new(0));
    let counted = calls.clone();
    let eq = start(tool().on(1, 1, move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Response::sml(r#"<L [2] <A "SCRIPTED"> <A "9">>"#)
    }))
    .await;
    let host = Host::connect(&eq).await;
    eq.once(1, 1, Response::sml(r#"<L [2] <A "FIRST"> <A "1">>"#));
    eq.once(1, 1, Response::Abort);
    host.check("S1F1 W", r#"S1F2 <L [2] <A "FIRST"> <A "1">>"#)
        .await;
    assert!(host.ask("S1F1 W").await.is_abort());
    host.check("S1F1 W", r#"S1F2 <L [2] <A "SCRIPTED"> <A "9">>"#)
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_handler_can_fall_back_to_the_model() {
    let eq = start(tool().on(
        2,
        41,
        |m| match m.body().and_then(|b| b.get(0)).and_then(Item::as_str) {
            Some("PAUSE") => Response::sml("<L [2] <B 5> <L [0]>>"),
            _ => Response::Default,
        },
    ))
    .await;
    let host = Host::connect(&eq).await;
    host.check(
        r#"S2F41 W <L [2] <A "PAUSE"> <L [0]>>"#,
        "S2F42 <L [2] <B 5> <L [0]>>",
    )
    .await;
    host.check(
        r#"S2F41 W <L [2] <A "START"> <L [0]>>"#,
        "S2F42 <L [2] <B 0> <L [0]>>",
    )
    .await;
    // Only the model's answer records the command.
    assert_eq!(eq.state().commands.len(), 1);
}

#[tokio::test]
async fn a_delayed_reply_takes_effect_at_once_and_arrives_late() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    eq.once(2, 33, Response::Default.after(Duration::from_millis(400)));
    let started = Instant::now();
    let ask = tokio::spawn({
        let hsms = host.hsms.clone();
        async move {
            hsms.send(sml(
                "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [1] <U4 1001>>>>>",
            ))
            .await
        }
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        eq.state().reports.contains_key(&Id::from(100u32)),
        "defined before the reply"
    );
    let reply = ask.await.unwrap().unwrap().unwrap();
    assert_eq!(reply, sml("S2F34 <B 0>"));
    assert!(started.elapsed() >= Duration::from_millis(400));
}

#[tokio::test]
async fn a_reply_after_t3_reaches_the_host_as_unexpected() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    eq.once(
        1,
        1,
        Response::Default.after(fast().t3 + Duration::from_millis(300)),
    );
    let result = host.hsms.send(sml("S1F1 W")).await;
    assert!(matches!(result, Err(hsms::Error::ReplyTimeout { .. })));
    let late = host
        .transport_event(|e| matches!(e, Event::UnexpectedReply(_)))
        .await;
    let Event::UnexpectedReply(incoming) = late else {
        unreachable!()
    };
    assert_eq!(incoming.message.name(), "S1F2");
}

#[tokio::test]
async fn every_stream_9_refusal() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    for error in [
        S9Error::UnrecognizedDeviceId,
        S9Error::UnrecognizedStream,
        S9Error::UnrecognizedFunction,
        S9Error::IllegalData,
        S9Error::DataTooLong,
    ] {
        eq.once(1, 3, Response::Refuse(error));
        let result = host.hsms.send(sml("S1F3 W <L [0]>")).await;
        assert!(
            matches!(result, Err(hsms::Error::Refused(e)) if e == error),
            "{result:?}"
        );
        let s9 = host.next().await;
        assert_eq!(s9.name(), format!("S9F{}", error.function()));
    }
}

#[tokio::test]
async fn reject_abort_and_a_malformed_body() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    eq.once(1, 1, Response::Reject(RejectReason::EntityNotSelected));
    let result = host.hsms.send(sml("S1F1 W")).await;
    assert!(
        matches!(
            result,
            Err(hsms::Error::Rejected(RejectReason::EntityNotSelected))
        ),
        "{result:?}"
    );
    eq.once(1, 1, Response::Abort);
    assert_eq!(host.ask("S1F1 W").await, sml("S1F0"));
    // A list header promising two items, and nothing after it.
    eq.once(1, 1, Response::RawBody(vec![0x01, 0x02]));
    let result = host.hsms.send(sml("S1F1 W")).await;
    assert!(matches!(result, Err(hsms::Error::Decode(_))), "{result:?}");
    // Scripted replies are not sent to a primary without the W-bit.
    eq.once(10, 3, Response::sml("<B 0>"));
    host.hsms
        .send(sml(r#"S10F3 <L [2] <B 0> <A "x">>"#))
        .await
        .unwrap();
    assert_eq!(host.ask("S1F1 W").await.function(), 2);
}

#[tokio::test]
async fn a_dropped_connection_is_reconnected() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    eq.once(1, 3, Response::Disconnect);
    let result = host.hsms.send(sml("S1F3 W <L [0]>")).await;
    assert!(
        matches!(result, Err(hsms::Error::ConnectionLost)),
        "{result:?}"
    );
    host.transport_event(|e| matches!(e, Event::Disconnected { .. }))
        .await;
    host.transport_event(|e| matches!(e, Event::Selected)).await;
    eq.wait_selected().await.unwrap();
    assert_eq!(host.ask("S1F3 W <L [0]>").await.function(), 4);

    eq.once(1, 3, Response::Separate);
    let result = host.hsms.send(sml("S1F3 W <L [0]>")).await;
    assert!(
        matches!(result, Err(hsms::Error::ConnectionLost)),
        "{result:?}"
    );
    let Event::Disconnected { reason } = host
        .transport_event(|e| matches!(e, Event::Disconnected { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(reason, DisconnectReason::Separated);
    host.transport_event(|e| matches!(e, Event::Selected)).await;

    // A delayed disconnect ends the connection it was scheduled on.
    eq.once(1, 1, Response::Disconnect.after(Duration::from_millis(100)));
    let result = host.hsms.send(sml("S1F1 W")).await;
    assert!(
        matches!(result, Err(hsms::Error::ConnectionLost)),
        "{result:?}"
    );
}

#[tokio::test]
async fn disconnect_and_separate_on_demand() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    eq.disconnect();
    host.transport_event(|e| matches!(e, Event::Disconnected { .. }))
        .await;
    host.transport_event(|e| matches!(e, Event::Selected)).await;
    eq.separate();
    let Event::Disconnected { reason } = host
        .transport_event(|e| matches!(e, Event::Disconnected { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(reason, DisconnectReason::Separated);
    host.transport_event(|e| matches!(e, Event::Selected)).await;
    eq.wait_selected().await.unwrap();
}

/// A host that never answers anything.
async fn silent_host(eq: &secs_testkit::Equipment) -> (Hsms, hsms::Events) {
    let mut config = hsms::Config::active(eq.addr(), 0);
    config.timeouts = fast();
    let (hsms, events) = Hsms::start(config).await.unwrap();
    hsms.wait_selected().await.unwrap();
    eq.wait_selected().await.unwrap();
    (hsms, events)
}

#[tokio::test]
async fn the_equipments_own_transactions_fail_cleanly() {
    let mut timeouts = fast();
    timeouts.t3 = Duration::from_millis(300);
    let eq = start(tool().timeouts(timeouts)).await;
    let (hsms, mut events) = silent_host(&eq).await;

    // T3.
    let started = Instant::now();
    assert!(matches!(
        eq.send_terminal(0, "x").await,
        Err(Error::ReplyTimeout)
    ));
    assert!(started.elapsed() >= Duration::from_millis(300));

    // The host aborts.
    let eq2 = eq.clone();
    let sending = tokio::spawn(async move { eq2.send_terminal(0, "y").await });
    let incoming = loop {
        if let Some(Event::Primary(i)) = events.recv().await {
            if i.message
                .body()
                .and_then(|b| b.get(1))
                .and_then(Item::as_str)
                == Some("y")
            {
                break i;
            }
        }
    };
    hsms.abort(&incoming).await.unwrap();
    assert!(matches!(sending.await.unwrap(), Err(Error::Aborted)));

    // The host replies with the wrong body.
    let eq2 = eq.clone();
    let sending = tokio::spawn(async move { eq2.send_terminal(0, "z").await });
    let incoming = loop {
        if let Some(Event::Primary(i)) = events.recv().await {
            break i;
        }
    };
    hsms.reply(&incoming, Some(Item::ascii("?"))).await.unwrap();
    assert!(matches!(
        sending.await.unwrap(),
        Err(Error::UnexpectedReply(_))
    ));

    // The connection drops while waiting.
    let eq2 = eq.clone();
    let sending =
        tokio::spawn(async move { eq2.send(Message::new(1, 1, true, None).unwrap()).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    eq.disconnect();
    assert!(matches!(sending.await.unwrap(), Err(Error::ConnectionLost)));

    // Nothing connected.
    hsms.close().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(matches!(
        eq.send_terminal(0, "x").await,
        Err(Error::NotSelected)
    ));
}

#[tokio::test]
async fn garbage_on_the_wire_makes_the_host_close() {
    let eq = start(tool()).await;
    let mut host = Host::connect(&eq).await;
    eq.wait_selected().await.unwrap();
    // A length field of 3: shorter than the header.
    eq.send_raw(&[0, 0, 0, 3, 1, 2, 3]).await.unwrap();
    host.transport_event(|e| matches!(e, Event::Disconnected { .. }))
        .await;
    host.transport_event(|e| matches!(e, Event::Selected)).await;
}

#[tokio::test]
async fn a_refused_select_keeps_the_host_out() {
    let eq = start(tool().select_status(SelectStatus::NotReady)).await;
    let mut config = hsms::Config::active(eq.addr(), 0);
    config.timeouts = fast();
    let (hsms, _events) = Hsms::start(config).await.unwrap();
    let selected = tokio::time::timeout(Duration::from_millis(600), hsms.wait_selected()).await;
    assert!(selected.is_err(), "the host must not be selected");
    assert!(!eq.is_selected());
}

#[tokio::test]
async fn an_unanswered_linktest_ends_the_session() {
    let eq = start(tool().answer_linktest(false)).await;
    let mut host = Host::connect(&eq).await;
    assert!(matches!(
        host.hsms.linktest().await,
        Err(hsms::Error::LinktestTimeout)
    ));
    host.transport_event(|e| matches!(e, Event::Disconnected { .. }))
        .await;
    let answered = start(tool()).await;
    let host = Host::connect(&answered).await;
    assert!(host.hsms.linktest().await.is_ok());
}
