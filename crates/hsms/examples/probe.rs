//! Connects to a piece of equipment and shows what it says: the first thing to run on site.
//!
//! ```text
//! cargo run -p hsms --example probe -- 192.168.0.10:5000            # active, device id 0
//! cargo run -p hsms --example probe -- 192.168.0.10:5000 1          # device id 1
//! cargo run -p hsms --example probe -- 0.0.0.0:5000 0 --passive     # wait for the equipment
//! RUST_LOG=hsms=trace cargo run -p hsms --example probe -- …         # every frame
//! ```
//!
//! It selects, establishes communications (S1F13), asks who the equipment is (S1F1), reads
//! the status variable, data variable and collection event namelists (S1F11, S1F21, S1F23)
//! and the current status values (S1F3), printing every reply as SML. Then it stays
//! connected and prints whatever the equipment sends, answering S1F1/S1F13 and aborting the
//! rest, until Ctrl-C.

use std::time::Duration;

use hsms::{Config, Event, Hsms};
use secs2::{Item, Message};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "hsms=info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(address) = args.first() else {
        eprintln!("usage: probe <address:port> [device id] [--passive]");
        std::process::exit(2);
    };
    let address = address.parse()?;
    let device_id = args.get(1).map(|d| d.parse()).transpose()?.unwrap_or(0);
    let mut config = if args.iter().any(|a| a == "--passive") {
        Config::passive(address, device_id)
    } else {
        Config::active(address, device_id)
    };
    config.timeouts.t3 = Duration::from_secs(10);

    println!("{:?} mode, device id {device_id}", config.mode);
    let (hsms, mut events) = Hsms::start(config).await?;

    // Report connection events and answer the equipment in the background.
    let responder = tokio::spawn({
        let hsms = hsms.clone();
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
                                let _ = hsms.abort(&incoming).await;
                                continue;
                            }
                            _ => continue,
                        };
                        if m.w_bit() {
                            let _ = hsms.reply(&incoming, body).await;
                        }
                    }
                    Event::Connected { peer } => println!("-- connected to {peer}"),
                    Event::Selected => println!("-- selected"),
                    Event::Disconnected { reason } => println!("-- disconnected: {reason}"),
                    other => println!("-- {other:?}"),
                }
            }
        }
    });

    hsms.wait_selected().await?;
    for sml in [
        "S1F13 W <L [0]>",
        "S1F1 W",
        "S1F11 W <L [0]>",
        "S1F21 W <L [0]>",
        "S1F23 W <L [0]>",
        "S1F3 W <L [0]>",
    ] {
        println!(">> {sml}");
        match hsms.send(Message::from_sml(sml)?).await {
            Ok(Some(reply)) => println!("<< {reply:#}"),
            Ok(None) => {}
            Err(e) => println!("!! {e}"),
        }
    }
    match hsms.linktest().await {
        Ok(rtt) => println!("-- linktest round trip {rtt:?}"),
        Err(e) => println!("!! linktest: {e}"),
    }

    println!("-- listening; Ctrl-C to stop");
    tokio::signal::ctrl_c().await?;
    hsms.close().await;
    let _ = responder.await;
    Ok(())
}
