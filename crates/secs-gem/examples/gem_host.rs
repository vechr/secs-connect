//! A GEM host for one tool: initializes it, then prints its events, alarms and terminal
//! text until Ctrl-C.
//!
//! ```text
//! cargo run -p secs-gem --example gem_host -- 192.168.0.10:5000
//! cargo run -p secs-gem --example gem_host -- 192.168.0.10:5000 --report 100:1001,1002 --link 2001:100
//! cargo run -p secs-gem --example gem_host -- 192.168.0.20:4001 --secs1    # SECS-I, terminal server
//! RUST_LOG=secs_gem=debug,hsms=trace cargo run -p secs-gem --example gem_host -- …
//! ```
//!
//! `--secs1` speaks SECS-I to a terminal server at the address instead of HSMS. `--report RPTID:VID,VID…` defines a report, `--link CEID:RPTID,…` links it to an event
//! (both repeatable; IDs as U4). `--device N` sets the device id, `--online` requests
//! on-line, `--alarms` enables every alarm, `--control SVID` reads the control state.

use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};

fn ids(list: &str) -> Vec<Id> {
    list.split(',')
        .filter(|s| !s.is_empty())
        .map(|s| Id::from(s.parse::<u32>().expect("numeric ID")))
        .collect()
}

fn pair(arg: &str) -> (Id, Vec<Id>) {
    let (head, tail) = arg.split_once(':').expect("ID:ID,ID…");
    (
        Id::from(head.parse::<u32>().expect("numeric ID")),
        ids(tail),
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "secs_gem=info,hsms=info,secs1=info".into()),
        )
        .init();

    let mut args = std::env::args().skip(1);
    let address = args
        .next()
        .ok_or("usage: gem_host <address:port> [options]")?;
    let mut device = 0u16;
    let mut secs1 = false;
    let mut config = GemConfig::default();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--device" => device = value()?.parse()?,
            "--secs1" => secs1 = true,
            "--report" => {
                let (rptid, vids) = pair(&value()?);
                config.reports.push(ReportDefinition { rptid, vids });
            }
            "--link" => {
                let (ceid, rptids) = pair(&value()?);
                config.links.push(EventLink { ceid, rptids });
            }
            "--online" => config.init.request_online = true,
            "--alarms" => config.init.enable_alarms = true,
            "--control" => config.control_state_svid = Some(Id::from(value()?.parse::<u32>()?)),
            other => return Err(format!("unknown option {other}").into()),
        }
    }

    let transport: secs_gem::Transport = if secs1 {
        let link = secs1::Link::TcpClient {
            remote: address.parse()?,
        };
        secs1::Config::host(link, device).into()
    } else {
        hsms::Config::active(address.parse()?, device).into()
    };
    let (host, mut events) = GemHost::start(transport, config).await?;

    let printer = tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            match event {
                GemEvent::Initialized(report) => {
                    println!(
                        "== initialized: {} {} (after {} S1F13)",
                        report.online.mdln, report.online.softrev, report.establish_attempts
                    );
                    for step in &report.steps {
                        let outcome = match &step.outcome {
                            Ok(Some(ack)) => ack.to_string(),
                            Ok(None) => "ok".into(),
                            Err(e) => format!("FAILED: {e}"),
                        };
                        println!("   {:<28} {outcome}", step.step);
                    }
                    if let Some(state) = report.control_state {
                        println!("   control state: {state}");
                    }
                }
                GemEvent::Collection(e) => {
                    println!("== event CEID {} (DATAID {})", e.ceid, e.dataid);
                    for report in &e.reports {
                        match &report.vids {
                            Some(vids) => {
                                for (vid, value) in vids.iter().zip(&report.values) {
                                    println!("   RPTID {} VID {vid} = {value}", report.rptid);
                                }
                            }
                            None => println!("   RPTID {} = {:?}", report.rptid, report.values),
                        }
                    }
                }
                GemEvent::Alarm(a) => println!(
                    "== alarm {} {} (category {}): {}",
                    a.alid,
                    if a.is_set() { "SET" } else { "cleared" },
                    a.category(),
                    a.text
                ),
                GemEvent::Terminal(t) => println!("== terminal {}: {}", t.tid, t.text),
                GemEvent::EquipmentError(s9) => println!("== equipment error: {s9}"),
                GemEvent::Unhandled(i) => println!("== unhandled (aborted): {}", i.message),
                GemEvent::Malformed { message, error } => {
                    println!("== malformed {}: {error}", message.name())
                }
                GemEvent::Communicating => println!("== communicating"),
                GemEvent::NotCommunicating => println!("== not communicating"),
                GemEvent::Transport(t) => println!("-- {t:?}"),
                other => println!("-- {other:?}"),
            }
        }
    });

    tokio::signal::ctrl_c().await?;
    host.close().await;
    let _ = printer.await;
    Ok(())
}
