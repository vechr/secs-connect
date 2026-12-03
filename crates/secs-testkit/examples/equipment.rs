//! A simulated reflow oven to point a host at: it listens, answers as a GEM tool, and every
//! few seconds starts a lot (collection event 5001) and toggles an alarm, until Ctrl-C.
//!
//! ```text
//! cargo run -p secs-testkit --example equipment                      # listens on 127.0.0.1:5000
//! cargo run -p secs-testkit --example equipment -- 0.0.0.0:5000 2    # address, seconds per cycle
//! RUST_LOG=secs_testkit=debug cargo run -p secs-testkit --example equipment
//! ```
//!
//! Then, in another terminal:
//!
//! ```text
//! cargo run -p secs-gem --example gem_host -- 127.0.0.1:5000 --report 100:3001,1001 --link 5001:100 --alarms --control 1099
//! ```
//!
//! | Kind | IDs |
//! | ---- | --- |
//! | Status variables | 1001 `Temp` (F4, °C), 1002 `ConveyorSpeed` (U2, mm/s), 1099 ControlState |
//! | Data variables | 3001 `LotId` (A), 3002 `Recipe` (A) |
//! | Equipment constant | 4001 `MaxTemp` (U2, 0–300) |
//! | Collection events | 5001 `LotStarted` (3001, 3002, 1001), 5002 `OverheatSet`, 5003 `OverheatCleared` |
//! | Alarm | 7001 `Overheat` (category 4) |
//! | Remote commands | `START`, `STOP` (HCACK 0); others HCACK 1 |

use std::time::Duration;

use secs2::Item;
use secs_testkit::Equipment;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "secs_testkit=info".into()),
        )
        .init();
    let mut args = std::env::args().skip(1);
    let address = args
        .next()
        .unwrap_or_else(|| "127.0.0.1:5000".into())
        .parse()?;
    let period = Duration::from_secs(args.next().map(|s| s.parse()).transpose()?.unwrap_or(5));

    let equipment = Equipment::builder()
        .identity("REFLOW-SIM", "1.0")
        .status_variable(1001u32, "Temp", "C", Item::f4(235.0))
        .status_variable(1002u32, "ConveyorSpeed", "mm/s", Item::u2(80))
        .control_state_svid(1099u32)
        .data_variable(3001u32, "LotId", "", Item::ascii(""))
        .data_variable(3002u32, "Recipe", "", Item::ascii("PROFILE-A"))
        .equipment_constant(
            4001u32,
            "MaxTemp",
            "C",
            Item::u2(260),
            Item::u2(0),
            Item::u2(300),
        )
        .collection_event(5001u32, "LotStarted", [3001u32, 3002, 1001])
        .collection_event(5002u32, "OverheatSet", [1001u32])
        .collection_event(5003u32, "OverheatCleared", [1001u32])
        .alarm(7001u32, 4, "Overheat")
        .alarm_events(7001u32, 5002u32, 5003u32)
        .remote_command("START", 0)
        .remote_command("STOP", 0)
        .process_program("PROFILE-A", Item::ascii("zone1=180;zone2=220;zone3=245"))
        .listen(address)
        .await?;
    println!(
        "simulated tool listening on {}; Ctrl-C to stop",
        equipment.addr()
    );

    // Print what the host sends.
    let log = equipment.clone();
    tokio::spawn(async move {
        while let Some(message) = log.recv().await {
            println!("<< {message:#}");
        }
    });

    let mut lot = 0u32;
    let mut overheated = false;
    let mut ticker = tokio::time::interval(period);
    ticker.tick().await;
    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = tokio::signal::ctrl_c() => break,
        }
        if !equipment.is_selected() {
            continue;
        }
        lot += 1;
        let temp = 235.0 + (lot % 5) as f32 * 4.0;
        equipment.set_value(1001u32, Item::f4(temp))?;
        equipment.set_value(3001u32, Item::ascii(format!("LOT-{lot:04}")))?;
        match equipment.trigger(5001u32).await {
            Ok(delivery) => println!(">> LotStarted LOT-{lot:04} at {temp} C: {delivery:?}"),
            Err(e) => println!("!! LotStarted: {e}"),
        }
        if lot % 3 == 0 {
            overheated = !overheated;
            let result = if overheated {
                equipment.set_alarm(7001u32).await
            } else {
                equipment.clear_alarm(7001u32).await
            };
            let what = if overheated { "set" } else { "cleared" };
            match result {
                Ok(delivery) => println!(">> Overheat {what}: {delivery:?}"),
                Err(e) => println!("!! Overheat {what}: {e}"),
            }
        }
    }
    equipment.close().await;
    Ok(())
}
