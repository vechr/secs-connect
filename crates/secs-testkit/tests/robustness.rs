//! Arbitrary primaries from a host: the equipment answers every one that asks for an answer
//! (a reply, an abort or a stream 9 refusal), never stalls, and stays selected.

mod common;

use common::*;
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;
use secs2::{Item, Message};

fn leaf() -> impl Strategy<Value = Item> {
    prop_oneof![
        vec(any::<u8>(), 0..4).prop_map(Item::Binary),
        vec(any::<bool>(), 0..3).prop_map(Item::Boolean),
        "[ -~]{0,8}".prop_map(Item::ascii),
        vec(any::<u8>(), 0..3).prop_map(Item::U1),
        vec(0u16..5, 0..3).prop_map(Item::U2),
        prop_oneof![
            Just(1001u32),
            Just(3001),
            Just(4001),
            Just(5001),
            Just(7001),
            Just(100),
            any::<u32>()
        ]
        .prop_map(Item::u4),
        vec(any::<i64>(), 0..2).prop_map(Item::I8),
        vec(any::<f32>(), 0..2).prop_map(Item::F4),
    ]
}

fn item() -> impl Strategy<Value = Item> {
    leaf().prop_recursive(4, 32, 5, |inner| vec(inner, 0..5).prop_map(Item::List))
}

fn primary() -> impl Strategy<Value = Message> {
    let stream = prop_oneof![
        Just(1u8),
        Just(2),
        Just(5),
        Just(6),
        Just(7),
        Just(10),
        0u8..128
    ];
    let function = prop_oneof![
        prop::sample::select(vec![1u8, 3, 11, 13, 15, 17, 21, 23]),
        prop::sample::select(vec![13u8, 15, 17, 29, 31, 33, 35, 37, 41]),
        prop::sample::select(vec![3u8, 5, 7, 15, 19]),
        (0u8..128).prop_map(|f| f * 2 + 1),
    ];
    (stream, function, proptest::option::of(item()))
        .prop_map(|(s, f, body)| Message::new(s, f, true, body).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn every_primary_gets_an_answer() {
    let eq = start(tool()).await;
    let host = Host::connect(&eq).await;
    let mut runner = TestRunner::deterministic();
    let strategy = primary();
    let mut answered = [0usize; 3];
    for _ in 0..3_000 {
        let message = strategy.new_tree(&mut runner).unwrap().current();
        // S1F15 takes the tool off-line; keep it on-line so the model keeps being exercised.
        let offline = (message.stream(), message.function()) == (1, 15);
        match host.hsms.send(message.clone()).await {
            Ok(Some(reply)) if reply.is_abort() => answered[1] += 1,
            Ok(Some(reply)) => {
                assert_eq!(
                    (reply.stream(), Some(reply.function())),
                    (message.stream(), message.reply_function()),
                    "{message} -> {reply}"
                );
                answered[0] += 1;
            }
            Err(hsms::Error::Refused(_)) => answered[2] += 1,
            other => panic!("{message} -> {other:?}"),
        }
        if offline {
            eq.set_control_state(secs_testkit::ControlState::OnlineRemote);
        }
    }
    eprintln!(
        "replies {}, aborts {}, refusals {}",
        answered[0], answered[1], answered[2]
    );
    // (Aborts come only while off-line, which this loop undoes at once.)
    assert!(answered[0] > 100 && answered[2] > 100, "{answered:?}");
    assert!(eq.is_selected());
    assert_eq!(eq.history().len(), 3_000);
}
