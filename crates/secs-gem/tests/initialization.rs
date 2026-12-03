//! The initialization sequence, step by step, against a scripted equipment.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use secs_gem::{CommState, ControlState, EventLink, GemEvent, Id, ReportDefinition};

#[tokio::test]
async fn minimal_initialization_establishes_communications() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |_| {}).await;
    let s1f13 = eq.accept_communications().await;
    assert_eq!(s1f13.message.to_string(), "S1F13 W <L [0]> .");

    assert_eq!(
        expect_event(&mut events, |e| matches!(e, GemEvent::Communicating)).await,
        GemEvent::Communicating
    );
    let report = match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => report,
        _ => unreachable!(),
    };
    assert_eq!(
        (report.online.mdln.as_str(), report.online.softrev.as_str()),
        ("SIM-EQ", "1.0")
    );
    assert_eq!(report.establish_attempts, 1);
    assert!(
        report.steps.is_empty(),
        "nothing configured, no optional step"
    );
    assert!(report.succeeded());
    assert_eq!(host.comm_state(), CommState::Communicating);
    // No report steps without reports or links.
    eq.quiet(Duration::from_millis(300)).await;
    host.close().await;
}

#[tokio::test]
async fn s1f13_is_repeated_until_accepted() {
    let mut eq = Equipment::start().await;
    let (host, mut events) =
        host_with(&eq, |c| c.establish_retry = Duration::from_millis(150)).await;
    eq.answer("S1F13", "S1F14 <L [2] <B 1> <L [0]>>").await; // denied, try again
    let started = std::time::Instant::now();
    eq.answer("S1F13", "S1F0").await; // aborted
    assert!(
        started.elapsed() >= Duration::from_millis(120),
        "retry before establish_retry"
    );
    eq.accept_communications().await;
    match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => assert_eq!(report.establish_attempts, 3),
        _ => unreachable!(),
    }
    host.close().await;
}

#[tokio::test]
async fn equipment_initiated_s1f13_is_accepted() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| c.establish_retry = Duration::from_secs(30)).await;
    // Leave the host's S1F13 unanswered; the equipment sends its own.
    let _pending = eq.expect("S1F13").await;
    eq.hsms.wait_selected().await.unwrap();
    let reply = eq
        .send("S1F13 W <L [2] <A \"SIM-EQ\"> <A \"1.0\">>")
        .await
        .unwrap();
    assert_eq!(reply.to_string(), "S1F14 <L [2] <B 0x00> <L [0]>> .");
    expect_event(&mut events, |e| matches!(e, GemEvent::Communicating)).await;
    assert_eq!(host.comm_state(), CommState::Communicating);
    host.close().await;
}

#[tokio::test]
async fn full_initialization_in_order() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| {
        c.init.request_online = true;
        c.init.set_time = true;
        c.init.enable_alarms = true;
        c.clock = Arc::new(|| "2026120310300000".to_string());
        c.reports = vec![ReportDefinition::new(100u32, [1001u32, 1002])];
        c.links = vec![
            EventLink::new(2001u32, [100u32]),
            EventLink::new(2002u32, [100u32]),
        ];
        c.control_state_svid = Some(Id::from(1002u32));
    })
    .await;

    eq.accept_communications().await;
    eq.answer("S1F17", "S1F18 <B 2>").await; // already on-line: accepted
    let s2f31 = eq.answer("S2F31", "S2F32 <B 0>").await;
    assert_eq!(
        s2f31.message.to_string(),
        r#"S2F31 W <A "2026120310300000"> ."#
    );
    let disable = eq.answer("S2F37", "S2F38 <B 0>").await;
    assert_eq!(
        disable.message.to_string(),
        "S2F37 W <L [2] <BOOLEAN FALSE> <L [0]>> ."
    );
    let delete = eq.answer("S2F33", "S2F34 <B 0>").await;
    assert_eq!(
        delete.message.to_string(),
        "S2F33 W <L [2] <U4 1> <L [0]>> ."
    );
    let define = eq.answer("S2F33", "S2F34 <B 0>").await;
    assert_eq!(
        define.message.to_string(),
        "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [2] <U4 1001> <U4 1002>>>>> ."
    );
    let link = eq.answer("S2F35", "S2F36 <B 0>").await;
    assert_eq!(
        link.message.to_string(),
        "S2F35 W <L [2] <U4 1> <L [2] <L [2] <U4 2001> <L [1] <U4 100>>> <L [2] <U4 2002> <L [1] <U4 100>>>>> ."
    );
    let enable = eq.answer("S2F37", "S2F38 <B 0>").await;
    assert_eq!(
        enable.message.to_string(),
        "S2F37 W <L [2] <BOOLEAN TRUE> <L [2] <U4 2001> <U4 2002>>> ."
    );
    let alarms = eq.answer("S5F3", "S5F4 <B 0>").await;
    assert_eq!(alarms.message.to_string(), "S5F3 W <L [2] <B 0x80> <U4>> .");
    let control = eq.answer("S1F3", "S1F4 <L [1] <U1 5>>").await;
    assert_eq!(control.message.to_string(), "S1F3 W <L [1] <U4 1002>> .");

    let report = match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => report,
        _ => unreachable!(),
    };
    let names: Vec<_> = report.steps.iter().map(|s| s.step).collect();
    assert_eq!(
        names,
        [
            "S1F17 request on-line",
            "S2F31 set date and time",
            "S2F37 disable all events",
            "S2F33 delete all reports",
            "S2F33 define reports",
            "S2F35 link events",
            "S2F37 enable linked events",
            "S5F3 enable all alarms",
        ]
    );
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(report.control_state, Some(ControlState::OnlineRemote));
    assert_eq!(host.last_control_state(), Some(ControlState::OnlineRemote));
    assert_eq!(host.reports().get(&100u32.into()).map(<[Id]>::len), Some(2));
    host.close().await;
}

#[tokio::test]
async fn a_refused_step_is_recorded_and_the_rest_continues() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| {
        c.init.enable_alarms = true;
        c.reports = vec![ReportDefinition::new(100u32, [9999u32])];
        c.links = vec![EventLink::new(2001u32, [100u32])];
    })
    .await;
    eq.accept_communications().await;
    eq.answer("S2F37", "S2F38 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 4>").await; // a VID does not exist
    eq.answer("S2F35", "S2F36 <B 5>").await; // so the RPTID does not exist
    // Linking failed: no enable step; alarms still enabled.
    eq.answer("S5F3", "S5F4 <B 0>").await;

    let report = match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => report,
        _ => unreachable!(),
    };
    assert!(!report.succeeded());
    let failed: Vec<_> = report
        .steps
        .iter()
        .filter(|s| !s.succeeded())
        .map(|s| s.step)
        .collect();
    assert_eq!(failed, ["S2F33 define reports", "S2F35 link events"]);
    let drack = report.steps[2].outcome.as_ref().unwrap().unwrap();
    assert_eq!(
        drack.to_string(),
        "DRACK 4 (denied: at least one VID does not exist)"
    );
    // A refused definition is not recorded.
    assert_eq!(host.reports().get(&100u32.into()), None);
    host.close().await;
}

#[tokio::test]
async fn an_aborted_step_is_recorded_as_an_error() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| c.init.request_online = true).await;
    eq.accept_communications().await;
    eq.answer("S1F17", "S1F0").await;
    match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => {
            assert!(!report.succeeded());
            assert!(
                report.steps[0]
                    .outcome
                    .as_ref()
                    .unwrap_err()
                    .contains("S1F0")
            );
        }
        _ => unreachable!(),
    }
    host.close().await;
}

#[tokio::test]
async fn initialization_runs_again_after_a_reconnection() {
    let mut eq = Equipment::start().await;
    let addr = eq.addr;
    let (host, mut events) = host_with(&eq, |c| {
        c.reports = vec![ReportDefinition::new(1u32, [2u32])];
    })
    .await;
    eq.accept_communications().await;
    eq.answer("S2F37", "S2F38 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await;

    // The equipment goes away and comes back on the same address.
    eq.hsms.close().await;
    expect_event(&mut events, |e| matches!(e, GemEvent::NotCommunicating)).await;
    assert_eq!(host.comm_state(), CommState::NotCommunicating);
    let mut eq = Equipment::start_on(addr).await;
    eq.accept_communications().await;
    eq.answer("S2F37", "S2F38 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await;
    assert_eq!(host.comm_state(), CommState::Communicating);
    host.close().await;
}

#[tokio::test]
async fn disconnect_during_initialization_stops_it() {
    let mut eq = Equipment::start().await;
    let addr = eq.addr;
    let (host, mut events) = host_with(&eq, |c| c.init.request_online = true).await;
    eq.accept_communications().await;
    eq.expect("S1F17").await; // never answered
    eq.hsms.close().await;
    expect_event(&mut events, |e| matches!(e, GemEvent::NotCommunicating)).await;
    // The new connection starts over with S1F13, not with the abandoned step.
    let mut eq = Equipment::start_on(addr).await;
    eq.accept_communications().await;
    eq.answer("S1F17", "S1F18 <B 0>").await;
    match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => assert!(report.succeeded()),
        _ => unreachable!(),
    }
    host.close().await;
}

#[tokio::test]
async fn id_formats_are_used_for_every_id_kind() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| {
        c.ids = secs_gem::IdFormats {
            dataid: secs_gem::IdFormat::U2,
            ceid: secs_gem::IdFormat::A,
            rptid: secs_gem::IdFormat::U1,
            vid: secs_gem::IdFormat::I4,
            ..secs_gem::IdFormats::default()
        };
        c.reports = vec![ReportDefinition::new(7u32, [-1i32, 5])];
        c.links = vec![EventLink::new("LOT_START", [7u32])];
    })
    .await;
    eq.accept_communications().await;
    eq.answer("S2F37", "S2F38 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    let define = eq.answer("S2F33", "S2F34 <B 0>").await;
    assert_eq!(
        define.message.to_string(),
        "S2F33 W <L [2] <U2 1> <L [1] <L [2] <U1 7> <L [2] <I4 -1> <I4 5>>>>> ."
    );
    let link = eq.answer("S2F35", "S2F36 <B 0>").await;
    assert_eq!(
        link.message.to_string(),
        r#"S2F35 W <L [2] <U2 1> <L [1] <L [2] <A "LOT_START"> <L [1] <U1 7>>>>> ."#
    );
    let enable = eq.answer("S2F37", "S2F38 <B 0>").await;
    assert_eq!(
        enable.message.to_string(),
        r#"S2F37 W <L [2] <BOOLEAN TRUE> <L [1] <A "LOT_START">>> ."#
    );
    expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await;
    host.close().await;
}

#[tokio::test]
async fn an_id_that_does_not_fit_fails_the_step_without_sending() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| {
        c.ids.rptid = secs_gem::IdFormat::U1;
        c.reports = vec![ReportDefinition::new(300u32, [1u32])];
    })
    .await;
    eq.accept_communications().await;
    eq.answer("S2F37", "S2F38 <B 0>").await;
    eq.answer("S2F33", "S2F34 <B 0>").await;
    match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => {
            let define = report
                .steps
                .iter()
                .find(|s| s.step == "S2F33 define reports")
                .unwrap();
            assert!(
                define
                    .outcome
                    .as_ref()
                    .unwrap_err()
                    .contains("does not fit"),
                "{define:?}"
            );
        }
        _ => unreachable!(),
    }
    eq.quiet(Duration::from_millis(300)).await;
    host.close().await;
}

#[tokio::test]
async fn alarms_are_enabled_one_by_one_when_all_at_once_is_not_supported() {
    let mut eq = Equipment::start().await;
    let (host, mut events) = host_with(&eq, |c| c.init.enable_alarms = true).await;
    eq.accept_communications().await;
    let all = eq.answer("S5F3", "S5F0").await; // "all alarms" not supported
    assert_eq!(all.message.to_string(), "S5F3 W <L [2] <B 0x80> <U4>> .");
    eq.answer(
        "S5F5",
        r#"S5F6 <L [2] <L [3] <B 0> <U4 7> <A "a">> <L [3] <B 0> <U4 8> <A "b">>>"#,
    )
    .await;
    let first = eq.answer("S5F3", "S5F4 <B 0>").await;
    assert_eq!(
        first.message.to_string(),
        "S5F3 W <L [2] <B 0x80> <U4 7>> ."
    );
    let second = eq.answer("S5F3", "S5F4 <B 1>").await;
    assert_eq!(
        second.message.to_string(),
        "S5F3 W <L [2] <B 0x80> <U4 8>> ."
    );
    match expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => {
            let ack = report.steps[0].outcome.as_ref().unwrap().unwrap();
            assert_eq!(ack.code, 1, "the refusal of alarm 8 is reported");
        }
        _ => unreachable!(),
    }
    host.close().await;
}
