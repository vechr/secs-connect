//! Hostile input: arbitrary bytes into the frame reader, and garbage from a connected peer.

mod common;

use std::time::Duration;

use common::*;
use hsms::{Frame, FrameError, Header, SType, State, read_frame};
use proptest::collection::vec;
use proptest::prelude::*;

fn header() -> impl Strategy<Value = Header> {
    (
        any::<u16>(),
        any::<u8>(),
        any::<u8>(),
        any::<u8>(),
        any::<u8>(),
        any::<u32>(),
    )
        .prop_map(
            |(session_id, byte2, byte3, ptype, stype, system_bytes)| Header {
                session_id,
                byte2,
                byte3,
                ptype,
                stype: SType::from_code(stype),
                system_bytes,
            },
        )
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(future)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 3_000, ..ProptestConfig::default() })]

    #[test]
    fn header_bytes_round_trip(h in header()) {
        prop_assert_eq!(Header::from_bytes(h.to_bytes()), h);
    }

    #[test]
    fn frames_round_trip(h in header(), body in vec(any::<u8>(), 0..64)) {
        let frame = Frame { header: h, body };
        let bytes = frame.to_bytes();
        let read = block_on(async {
            let mut reader = &bytes[..];
            read_frame(&mut reader, 1_000, Duration::from_millis(50)).await
        });
        prop_assert_eq!(read.unwrap(), Some(frame));
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_reader(bytes in vec(any::<u8>(), 0..64)) {
        block_on(async {
            let mut reader = &bytes[..];
            // Read frames until the input runs out or is refused.
            loop {
                match read_frame(&mut reader, 40, Duration::from_millis(50)).await {
                    Ok(Some(frame)) => assert!(frame.message_length() <= 40),
                    Ok(None) | Err(FrameError::Truncated | FrameError::TooShort(_) | FrameError::TooLong { .. }) => break,
                    Err(e) => panic!("unexpected {e}"),
                }
            }
        });
    }

    #[test]
    fn every_strict_prefix_is_truncated(h in header(), body in vec(any::<u8>(), 0..32)) {
        let bytes = Frame { header: h, body }.to_bytes();
        for cut in 1..bytes.len() {
            let result = block_on(async {
                let mut reader = &bytes[..cut];
                read_frame(&mut reader, 1_000, Duration::from_millis(50)).await
            });
            prop_assert!(matches!(result, Err(FrameError::Truncated)), "cut {}: {:?}", cut, result);
        }
    }
}

/// xorshift64*, so a failing stream can be replayed from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

/// A peer that sends garbage after selecting: the host must never panic, and must either
/// stay SELECTED or close the connection and come back.
#[tokio::test]
async fn garbage_from_a_selected_peer() {
    let (hsms, mut events, peer, listener) =
        selected_host_with(|c| c.max_message_length = 4096).await;
    let mut peer = Some(peer);
    let mut rng = Rng(0x5EC5_2026_1202_0101);
    for _ in 0..40 {
        let current = match peer.as_mut() {
            Some(p) => p,
            None => {
                let mut fresh = accept(&listener).await;
                fresh.answer_select(hsms::SelectStatus::Ok).await;
                selected(&hsms).await;
                peer.insert(fresh)
            }
        };
        // Mostly well-formed frames with random headers and bodies, some raw noise.
        let mut bytes = Vec::new();
        for _ in 0..1 + rng.next() % 4 {
            if rng.next() % 4 == 0 {
                bytes.extend((0..rng.next() % 24).map(|_| rng.next() as u8));
            } else {
                let r = rng.next();
                let header = Header {
                    session_id: (r >> 48) as u16,
                    byte2: (r >> 40) as u8,
                    byte3: (r >> 32) as u8,
                    ptype: if r & 0x10 == 0 { 0 } else { (r >> 24) as u8 },
                    stype: SType::from_code(if r & 1 == 0 {
                        0
                    } else {
                        ((r >> 16) % 12) as u8
                    }),
                    system_bytes: r as u32,
                };
                let body = (0..rng.next() % 16).map(|_| rng.next() as u8).collect();
                bytes.extend(Frame { header, body }.to_bytes());
            }
        }
        current.send_raw(&bytes).await;
        // Let the host react, then see where it stands.
        tokio::time::sleep(Duration::from_millis(30)).await;
        while let Some(event) = events.try_recv() {
            if let hsms::Event::Disconnected { .. } = event {
                peer = None;
            }
        }
        if peer.is_some() && hsms.state() != State::Selected {
            // Closing in progress: wait for its event.
            expect_event(&mut events, |e| {
                matches!(e, hsms::Event::Disconnected { .. })
            })
            .await;
            peer = None;
        }
    }
    assert_ne!(hsms.state(), State::Closed);
    hsms.close().await;
}
