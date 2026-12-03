//! The `secs-gem` host against the simulated equipment, end to end: two independent
//! implementations of the two sides of E30.

mod common;

use std::time::Duration;

use common::*;
use secs_gem::messages::s7::ProcessProgram;
use secs_gem::{
    EventLink, GemConfig, GemEvent, GemEvents, GemHost, Id, IdFormat, IdFormats, InitSteps,
    ReportDefinition,
};
use secs2::{Format, Item};
use secs_testkit::{ControlState, Delivery, Equipment, Response};

fn config() -> GemConfig {
    GemConfig {
        reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
        links: vec![
            EventLink::new(5001u32, [100u32]),
            EventLink::new(5002u32, [100u32]),
        ],
        init: InitSteps {
            request_online: true,
            set_time: true,
            define_reports: true,
            enable_alarms: true,
        },
        control_state_svid: Some(Id::from(1099u32)),
        establish_retry: Duration::from_millis(200),
        ..GemConfig::default()
    }
}

async fn host(eq: &Equipment, config: GemConfig) -> (GemHost, GemEvents) {
    let mut transport = hsms::Config::active(eq.addr(), 0);
    transport.timeouts = fast();
    GemHost::start(transport, config).await.unwrap()
}

async fn event(events: &mut GemEvents, wanted: impl Fn(&GemEvent) -> bool) -> GemEvent {
    let deadline = tokio::time::Instant::now() + PROMPT;
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("the expected event within PROMPT")
            .expect("the event stream is open");
        if wanted(&event) {
            return event;
        }
    }
}

async fn initialized(events: &mut GemEvents) -> secs_gem::InitReport {
    match event(events, |e| matches!(e, GemEvent::Initialized(_))).await {
        GemEvent::Initialized(report) => report,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn initialization_sets_up_the_equipment() {
    let eq = start(tool().control_state(ControlState::HostOffline)).await;
    let (_host, mut events) = host(&eq, config()).await;
    let report = initialized(&mut events).await;
    assert!(report.succeeded(), "{report:#?}");
    assert_eq!(report.online.mdln, "SIM-7");
    assert_eq!(report.establish_attempts, 1);
    assert_eq!(report.control_state, Some(secs_gem::ControlState::OnlineRemote));

    let state = eq.state();
    assert!(state.communicating);
    assert_eq!(
        state.control_state,
        ControlState::OnlineRemote,
        "S1F17 brought it on-line"
    );
    assert!(state.clock.is_some(), "S2F31 set the clock");
    assert_eq!(state.reports.len(), 1);
    assert_eq!(state.links.len(), 2);
    assert_eq!(state.enabled_events.len(), 2);
    assert_eq!(state.enabled_alarms.len(), 2);
    let sent: Vec<String> = eq.history().iter().map(|m| m.name()).collect();
    assert_eq!(
        sent,
        [
            "S1F13", "S1F17", "S2F31", "S2F37", "S2F33", "S2F33", "S2F35", "S2F37", "S5F3", "S1F3"
        ]
    );
}

#[tokio::test]
async fn events_alarms_and_terminal_text_reach_the_application() {
    let eq = start(tool()).await;
    let (_host, mut events) = host(&eq, config()).await;
    initialized(&mut events).await;

    eq.set_value(3001u32, Item::ascii("LOT-42")).unwrap();
    assert_eq!(
        eq.trigger(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    let GemEvent::Collection(e) =
        event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(e.ceid, Id::from(5001u32));
    assert_eq!(e.value(&Id::from(3001u32)), Some(&Item::ascii("LOT-42")));
    assert_eq!(e.value(&Id::from(1001u32)), Some(&Item::f4(72.5)));

    assert_eq!(
        eq.set_alarm(7001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    let GemEvent::Alarm(a) = event(&mut events, |e| matches!(e, GemEvent::Alarm(_))).await else {
        unreachable!()
    };
    assert!(a.is_set());
    assert_eq!(
        (a.alid.clone(), a.category(), a.text.as_str()),
        (Id::from(7001u32), 4, "Overheat")
    );
    // The alarm's set event (5002) is linked and enabled.
    let GemEvent::Collection(e) =
        event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(e.ceid, Id::from(5002u32));

    eq.clear_alarm(7001u32).await.unwrap();
    let GemEvent::Alarm(a) = event(&mut events, |e| matches!(e, GemEvent::Alarm(_))).await else {
        unreachable!()
    };
    assert!(!a.is_set());

    eq.send_terminal(0, "check nozzle").await.unwrap();
    let GemEvent::Terminal(t) = event(&mut events, |e| matches!(e, GemEvent::Terminal(_))).await
    else {
        unreachable!()
    };
    assert_eq!(t.text, "check nozzle");
}

#[tokio::test]
async fn every_host_request() {
    let eq = start(tool()).await;
    let (host, mut events) = host(&eq, GemConfig::default()).await;
    initialized(&mut events).await;
    let id = |n: u32| Id::from(n);

    assert_eq!(host.are_you_there().await.unwrap().softrev, "2.1");
    assert_eq!(
        host.status_values(&[id(1001), id(1002)]).await.unwrap(),
        [Item::f4(72.5), Item::u2(101)]
    );
    assert_eq!(
        host.status_variable_names(&[id(1002)]).await.unwrap()[0].name,
        "Pressure"
    );
    assert_eq!(host.data_variable_names(&[]).await.unwrap().len(), 2);
    assert_eq!(
        host.event_names(&[id(5001)]).await.unwrap()[0].vids,
        [id(3001), id(1001)]
    );
    assert_eq!(
        host.control_state(Some(&id(1099))).await.unwrap(),
        secs_gem::ControlState::OnlineRemote
    );

    assert_eq!(
        host.equipment_constants(&[id(4001)]).await.unwrap(),
        [Item::u2(250)]
    );
    assert_eq!(
        host.set_equipment_constants(&[(id(4001), Item::u2(301))])
            .await
            .unwrap()
            .code,
        3
    );
    assert!(
        host.set_equipment_constants(&[(id(4001), Item::u2(200))])
            .await
            .unwrap()
            .is_ok()
    );
    assert_eq!(eq.value(4001u32), Some(Item::u2(200)));
    assert_eq!(
        host.equipment_constant_names(&[id(4001)]).await.unwrap()[0].units,
        "C"
    );

    assert!(
        host.set_date_time("2026120310150099")
            .await
            .unwrap()
            .is_ok()
    );
    assert_eq!(host.date_time().await.unwrap(), "2026120310150099");

    let reply = host.host_command("START", &[]).await.unwrap();
    assert!(reply.hcack.is_ok());
    assert_eq!(host.host_command("STOP", &[]).await.unwrap().hcack.code, 4);

    assert_eq!(host.list_alarms(&[]).await.unwrap().len(), 2);
    assert!(
        host.enable_alarms(true, Some(&id(7002)))
            .await
            .unwrap()
            .is_ok()
    );
    assert_eq!(
        host.enable_alarms(true, Some(&id(9))).await.unwrap().code,
        1
    );

    assert!(
        host.define_reports(&[ReportDefinition::new(200u32, [1002u32])])
            .await
            .unwrap()
            .is_ok()
    );
    assert_eq!(
        host.define_reports(&[ReportDefinition::new(201u32, [9u32])])
            .await
            .unwrap()
            .code,
        4
    );
    assert!(
        host.link_events(&[EventLink::new(5003u32, [200u32])])
            .await
            .unwrap()
            .is_ok()
    );
    let report = host.request_event_report(&id(5003)).await.unwrap();
    assert_eq!(report.value(&id(1002)), Some(&Item::u2(101)));

    let program = ProcessProgram {
        ppid: "RECIPE-B".into(),
        body: Item::binary(vec![1, 2, 3]),
    };
    assert!(
        host.process_program_inquire("RECIPE-B", 3)
            .await
            .unwrap()
            .is_ok()
    );
    assert!(host.send_process_program(&program).await.unwrap().is_ok());
    assert_eq!(
        host.request_process_program("RECIPE-B").await.unwrap(),
        Some(program)
    );
    assert_eq!(
        host.process_program_list().await.unwrap(),
        ["RECIPE-A", "RECIPE-B"]
    );
    assert_eq!(
        host.delete_process_programs(&["NONE"]).await.unwrap().code,
        4
    );
    assert!(
        host.delete_process_programs(&["RECIPE-A"])
            .await
            .unwrap()
            .is_ok()
    );

    assert!(host.terminal_display(0, "hello").await.unwrap().is_ok());
    assert_eq!(eq.state().terminal, [(0, vec!["hello".to_string()])]);

    assert!(host.request_offline().await.unwrap().is_ok());
    assert_eq!(host.request_online().await.unwrap().code, 0);
    assert_eq!(host.request_online().await.unwrap().code, 2);
}

#[tokio::test]
async fn refusals_and_faults_show_in_the_init_report() {
    let eq = start(tool()).await;
    // COMMACK 1 first; S2F31 never answered; S2F33 refused; the S5F3 for "all" aborted.
    eq.once(1, 13, Response::sml(r#"<L [2] <B 1> <L [0]>>"#));
    eq.once(2, 31, Response::Ignore);
    eq.once(2, 33, Response::Default);
    eq.once(2, 33, Response::sml("<B 4>"));
    eq.once(5, 3, Response::Abort);
    let (_host, mut events) = host(&eq, config()).await;
    let report = initialized(&mut events).await;
    assert_eq!(report.establish_attempts, 2);
    let outcome = |name: &str| {
        report
            .steps
            .iter()
            .find(|s| s.step.contains(name))
            .unwrap_or_else(|| panic!("no step {name} in {report:#?}"))
            .outcome
            .clone()
    };
    assert!(outcome("S2F31").is_err(), "{report:#?}");
    assert_eq!(outcome("S2F33 define").unwrap().map(|a| a.code), Some(4));
    // The alarms were enabled one by one after the abort.
    assert!(outcome("S5F3").is_ok(), "{report:#?}");
    assert_eq!(eq.state().enabled_alarms.len(), 2);
    assert!(!report.succeeded());
}

#[tokio::test]
async fn the_equipment_may_establish_communication_itself() {
    let eq = start(tool().initiate_communication(Duration::from_millis(200))).await;
    let config = GemConfig {
        init: InitSteps {
            define_reports: false,
            ..InitSteps::default()
        },
        ..GemConfig::default()
    };
    let (host, mut events) = host(&eq, config).await;
    event(&mut events, |e| matches!(e, GemEvent::Communicating)).await;
    eq.wait_communicating().await.unwrap();
    host.wait_communicating().await.unwrap();
}

#[tokio::test]
async fn reconnection_rebuilds_the_setup() {
    let eq = start(tool()).await;
    let (_host, mut events) = host(&eq, config()).await;
    initialized(&mut events).await;
    // The tool forgets everything (as a power cycle would) and drops the line.
    let forget = eq.clone();
    forget.once(1, 13, Response::Default);
    eq.disconnect();
    event(&mut events, |e| matches!(e, GemEvent::NotCommunicating)).await;
    let report = initialized(&mut events).await;
    assert!(report.succeeded(), "{report:#?}");
    eq.trigger(5001u32).await.unwrap();
    event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await;
}

#[tokio::test]
async fn ids_in_other_formats_on_both_sides() {
    let eq = start(tool().id_format(Format::U2)).await;
    let config = GemConfig {
        ids: IdFormats::all(IdFormat::I4),
        ..config()
    };
    let (_host, mut events) = host(&eq, config).await;
    assert!(initialized(&mut events).await.succeeded());
    eq.trigger(5001u32).await.unwrap();
    let GemEvent::Collection(e) =
        event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(e.value(&Id::from(1001u32)), Some(&Item::f4(72.5)));
}

#[tokio::test]
async fn an_unhandled_equipment_primary_is_aborted_by_the_host() {
    let eq = start(tool()).await;
    let (_host, mut events) = host(&eq, GemConfig::default()).await;
    initialized(&mut events).await;
    let result = eq
        .send(secs2::Message::new(64, 1, true, None).unwrap())
        .await;
    assert!(matches!(result, Err(secs_testkit::Error::Aborted)), "{result:?}");
    event(&mut events, |e| matches!(e, GemEvent::Unhandled(_))).await;
}

#[tokio::test]
async fn traces_annotated_reports_limits_and_the_host_clock() {
    let eq = start(tool().variable_limits(1001u32, "C", Item::f4(0.0), Item::f4(300.0))).await;
    let clock: secs_gem::Clock = std::sync::Arc::new(|| "2026120311000000".to_string());
    let (host, mut events) = host(
        &eq,
        GemConfig {
            clock,
            multi_block_inquire: true,
            ..config()
        },
    )
    .await;
    initialized(&mut events).await;

    // A trace of 4 samples, 2 per S6F1, arrives as two Trace events.
    let trace = secs_gem::messages::s2::TraceRequest {
        trid: 9u32.into(),
        period: Duration::from_millis(50),
        total_samples: 4,
        group_size: 2,
        svids: vec![1001u32.into(), 1002u32.into()],
    };
    assert!(host.start_trace(&trace).await.unwrap().is_ok());
    for sample in [2, 4] {
        let GemEvent::Trace(data) = event(&mut events, |e| matches!(e, GemEvent::Trace(_))).await
        else {
            unreachable!()
        };
        assert_eq!((data.trid, data.sample), (Id::from(9u8), sample));
        assert_eq!(data.values.len(), 4);
    }

    // An annotated event report is named by its own VIDs.
    assert_eq!(
        eq.trigger_annotated(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    let GemEvent::Collection(e) =
        event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(e.value(&3001u32.into()), Some(&Item::ascii("LOT-1")));
    let annotated = host
        .request_annotated_event_report(&5001u32.into())
        .await
        .unwrap();
    assert_eq!(annotated.value(&1001u32.into()), Some(&Item::f4(72.5)));
    let pairs = host.request_annotated_report(&100u32.into()).await.unwrap();
    assert_eq!(pairs.len(), 2);

    // The equipment takes the host's time.
    assert_eq!(eq.request_time().await.unwrap(), "2026120311000000");

    // Variable limits, and a remote command with parameters by S2F49.
    let limits = vec![secs_gem::messages::s2::VariableLimits {
        vid: 1001u32.into(),
        limits: vec![secs_gem::messages::s2::LimitDefinition {
            limitid: 1,
            deadband: Some((Item::f4(260.0), Item::f4(250.0))),
        }],
    }];
    assert!(
        host.define_variable_limits(&limits)
            .await
            .unwrap()
            .vlaack
            .is_ok()
    );
    let attributes = host.variable_limits(&[]).await.unwrap();
    assert_eq!(attributes[0].1.as_ref().unwrap().limits.len(), 1);
    let reply = host
        .enhanced_host_command("", "START", &[(Item::ascii("LOT"), Item::ascii("L7"))])
        .await
        .unwrap();
    assert!(reply.hcack.is_ok());
    assert_eq!(host.loopback(&[7, 8]).await.unwrap(), [7, 8]);
    assert!(
        host.reset_spooling(&[(6, vec![])])
            .await
            .unwrap()
            .rspack
            .is_ok()
    );
    host.close().await;
}
