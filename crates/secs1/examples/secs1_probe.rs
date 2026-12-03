//! Opens a SECS-I line to a piece of equipment and shows what it says: the first thing to
//! run on site.
//!
//! ```text
//! cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001             # terminal server, device id 0
//! cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 1           # device id 1
//! cargo run -p secs1 --example secs1_probe -- 0.0.0.0:4001 0 --server       # wait for the terminal server
//! cargo run -p secs1 --features serial --example secs1_probe -- COM1 0 --baud 9600
//! RUST_LOG=secs1=trace cargo run -p secs1 --example secs1_probe -- …         # every block
//! ```
//!
//! It establishes communications (S1F13), asks who the equipment is (S1F1), reads the status
//! variable, data variable and collection event namelists (S1F11, S1F21, S1F23) and the
//! current status values (S1F3), printing every reply as SML. Then it keeps the line open and
//! prints whatever the equipment sends, answering S1F1/S1F13 and aborting the rest, until
//! Ctrl-C.

use std::time::Duration;

use secs1::{Config, Event, Link, Secs1};
use secs2::{Item, Message};

const USAGE: &str = "usage: probe <address:port | serial port> [device id] [--server] [--baud N]";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "secs1=info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(target) = args.first() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let device_id = args
        .get(1)
        .filter(|a| !a.starts_with("--"))
        .map(|d| d.parse())
        .transpose()?
        .unwrap_or(0);
    let flag = |name: &str| args.iter().position(|a| a == name);
    let link = match target.parse() {
        Ok(addr) if flag("--server").is_some() => Link::TcpServer { local: addr },
        Ok(addr) => Link::TcpClient { remote: addr },
        Err(_) => serial(target, flag("--baud").and_then(|i| args.get(i + 1)))?,
    };
    let mut config = Config::host(link, device_id);
    config.timeouts.t3 = Duration::from_secs(10);
    config.reconnect = Duration::from_secs(2);

    println!("{}, device id {device_id}", config.link);
    let (secs1, mut events) = Secs1::start(config).await?;

    // Report line events and answer the equipment in the background.
    let responder = tokio::spawn({
        let secs1 = secs1.clone();
        async move {
            while let Some(event) = events.recv().await {
                match event {
                    Event::Primary(incoming) => {
                        println!("<< {:#}", incoming.message);
                        let m = &incoming.message;
                        let body = match (m.stream(), m.function()) {
                            (1, 13) => Some(Item::list([Item::binary_byte(0), Item::empty_list()])),
                            (1, 1) => Some(Item::empty_list()),
                            _ if m.w_bit() => {
                                let _ = secs1.abort(&incoming).await;
                                continue;
                            }
                            _ => continue,
                        };
                        if m.w_bit() {
                            let _ = secs1.reply(&incoming, body).await;
                        }
                    }
                    Event::Connected { peer } => println!("-- line open: {peer}"),
                    Event::Disconnected { reason } => println!("-- line closed: {reason}"),
                    other => println!("-- {other:?}"),
                }
            }
        }
    });

    secs1.wait_connected().await?;
    for sml in [
        "S1F13 W <L [0]>",
        "S1F1 W",
        "S1F11 W <L [0]>",
        "S1F21 W <L [0]>",
        "S1F23 W <L [0]>",
        "S1F3 W <L [0]>",
    ] {
        println!(">> {sml}");
        match secs1.send(Message::from_sml(sml)?).await {
            Ok(Some(reply)) => println!("<< {reply:#}"),
            Ok(None) => {}
            Err(e) => println!("!! {e}"),
        }
    }

    println!("-- listening; Ctrl-C to stop");
    tokio::signal::ctrl_c().await?;
    secs1.close().await;
    let _ = responder.await;
    Ok(())
}

#[cfg(feature = "serial")]
fn serial(port: &str, baud: Option<&String>) -> Result<Link, Box<dyn std::error::Error>> {
    let baud = baud.map(|b| b.parse()).transpose()?.unwrap_or(9600);
    Ok(Link::Serial {
        port: port.to_string(),
        baud,
    })
}

#[cfg(not(feature = "serial"))]
fn serial(port: &str, _baud: Option<&String>) -> Result<Link, Box<dyn std::error::Error>> {
    Err(format!(
        "{port:?} is not an address:port; for a serial port build with --features serial\n{USAGE}"
    )
    .into())
}
