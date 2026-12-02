//! Hostile and corrupt input: the decoder and the SML parser must never panic, and whatever
//! they accept must be well-formed.
//!
//! The proptest cases run on every `cargo test`. `soak_*` run millions of inputs and are
//! `#[ignore]`d; run them with `cargo test --release -- --ignored`.

use proptest::collection::vec;
use proptest::prelude::*;
use secs2::{DecodeLimits, Item, Message};

/// What any accepted input must satisfy: it re-encodes, and the re-encoding decodes to the
/// same item (the canonical form is a fixed point).
fn check_accepted(item: &Item) {
    let bytes = item
        .to_bytes()
        .expect("a decoded item always fits the length limit");
    assert_eq!(&Item::decode_with(&bytes, unlimited()).unwrap(), item);
}

fn unlimited() -> DecodeLimits {
    DecodeLimits {
        max_depth: usize::MAX,
        max_items: usize::MAX,
    }
}

/// Decodes with tight and default limits; neither may panic.
fn decode_any(bytes: &[u8]) {
    for limits in [
        DecodeLimits::DEFAULT,
        DecodeLimits {
            max_depth: 3,
            max_items: 16,
        },
    ] {
        if let Ok(item) = Item::decode_with(bytes, limits) {
            check_accepted(&item);
        }
        if let Ok((item, used)) = Item::decode_prefix(bytes, limits) {
            assert!(used <= bytes.len() && used > 0);
            check_accepted(&item);
        }
    }
    let _ = Message::decode_body(1, 1, true, bytes);
}

/// Bytes that look like SECS-II more often than uniform noise does: valid format bytes,
/// small lengths, and list headers.
fn plausible_bytes() -> impl Strategy<Value = Vec<u8>> {
    let byte = prop_oneof![
        3 => any::<u8>(),
        2 => prop::sample::select(vec![
            0x01u8, 0x02, 0x03, 0x21, 0x25, 0x41, 0x45, 0x49, 0x61, 0x65, 0x69, 0x71, 0x81,
            0x91, 0xA1, 0xA5, 0xA9, 0xB1, 0x00, 0x22, 0x23,
        ]),
        2 => 0u8..8,
    ];
    vec(byte, 0..96)
}

fn valid_item_bytes() -> impl Strategy<Value = Vec<u8>> {
    let leaf = prop_oneof![
        vec(any::<u8>(), 0..6).prop_map(Item::Binary),
        vec(any::<u8>(), 0..6).prop_map(Item::Ascii),
        vec(any::<u16>(), 0..4).prop_map(Item::U2),
        vec(any::<i64>(), 0..3).prop_map(Item::I8),
        vec(any::<u32>().prop_map(f32::from_bits), 0..3).prop_map(Item::F4),
        (any::<u16>(), vec(any::<u8>(), 0..4)).prop_map(|(e, t)| Item::localized(e, t)),
    ];
    leaf.prop_recursive(4, 64, 6, |inner| vec(inner, 0..6).prop_map(Item::List))
        .prop_map(|item| item.to_bytes().unwrap())
}

#[derive(Debug, Clone)]
enum Mutation {
    Set(usize, u8),
    Flip(usize, u8),
    Insert(usize, u8),
    Remove(usize),
    Truncate(usize),
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (any::<usize>(), any::<u8>()).prop_map(|(i, b)| Mutation::Set(i, b)),
        (any::<usize>(), 0u8..8).prop_map(|(i, bit)| Mutation::Flip(i, bit)),
        (any::<usize>(), any::<u8>()).prop_map(|(i, b)| Mutation::Insert(i, b)),
        any::<usize>().prop_map(Mutation::Remove),
        any::<usize>().prop_map(Mutation::Truncate),
    ]
}

fn apply(bytes: &mut Vec<u8>, mutation: &Mutation) {
    if bytes.is_empty() {
        return;
    }
    let at = |i: usize| i % bytes.len();
    match *mutation {
        Mutation::Set(i, b) => {
            let i = at(i);
            bytes[i] = b;
        }
        Mutation::Flip(i, bit) => {
            let i = at(i);
            bytes[i] ^= 1 << bit;
        }
        Mutation::Insert(i, b) => {
            let i = at(i);
            bytes.insert(i, b);
        }
        Mutation::Remove(i) => {
            let i = at(i);
            bytes.remove(i);
        }
        Mutation::Truncate(i) => {
            let i = at(i);
            bytes.truncate(i);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5_000, ..ProptestConfig::default() })]

    #[test]
    fn arbitrary_bytes_never_panic(bytes in vec(any::<u8>(), 0..64)) {
        decode_any(&bytes);
    }

    #[test]
    fn plausible_bytes_never_panic(bytes in plausible_bytes()) {
        decode_any(&bytes);
    }

    #[test]
    fn mutated_encodings_never_panic(mut bytes in valid_item_bytes(), mutations in vec(mutation(), 1..4)) {
        for m in &mutations {
            apply(&mut bytes, m);
        }
        decode_any(&bytes);
    }

    #[test]
    fn arbitrary_text_never_panics_the_sml_parser(text in ".{0,80}") {
        let _ = Item::from_sml(&text);
        let _ = Message::from_sml(&text);
    }

    #[test]
    fn sml_shaped_text_never_panics(text in r#"[<>\[\]LABUIFWS0-9xX "'\\.\-+/*\n ]{0,60}"#) {
        if let Ok(item) = Item::from_sml(&text) {
            // Anything accepted prints and re-parses to itself.
            prop_assert_eq!(Item::from_sml(&item.to_string()).unwrap(), item);
        }
        let _ = Message::from_sml(&text);
    }

    #[test]
    fn mutated_sml_never_panics(bytes in valid_item_bytes(), cut in any::<usize>(), insert in any::<char>()) {
        let sml = Item::decode(&bytes).unwrap().to_string();
        let mut chars: Vec<char> = sml.chars().collect();
        let i = cut % (chars.len() + 1);
        chars.insert(i, insert);
        let mutated: String = chars.iter().collect();
        let _ = Item::from_sml(&mutated);
        let truncated: String = sml.chars().take(i).collect();
        let _ = Item::from_sml(&truncated);
    }
}

/// xorshift64*: a deterministic generator so a soak failure can be replayed by its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

#[test]
#[ignore = "soak test: cargo test --release -- --ignored"]
fn soak_random_bytes() {
    let mut rng = Rng(0x5EC5_2026_1202_0001);
    let mut buf = Vec::new();
    let mut accepted = 0u32;
    for _ in 0..5_000_000 {
        buf.clear();
        let len = (rng.next() % 48) as usize;
        for _ in 0..len {
            let r = rng.next();
            // Half the bytes are small values, which make plausible headers and lengths.
            buf.push(if r & 1 == 0 {
                (r >> 8) as u8
            } else {
                ((r >> 8) % 8) as u8 | 0x01
            });
        }
        if Item::decode(&buf).is_ok() {
            accepted += 1;
        }
        decode_any(&buf);
    }
    assert!(accepted > 0, "the generator never produced a valid item");
}

#[test]
#[ignore = "soak test: cargo test --release -- --ignored"]
fn soak_mutated_encodings() {
    let mut rng = Rng(0x5EC5_2026_1202_0002);
    let seeds: Vec<Vec<u8>> = [
        r#"<L [3] <U4 7> <U4 1000> <L [1] <L [2] <U4 100> <L [3] <A "LOT"> <F4 72.5> <BOOLEAN TRUE>>>>>"#,
        r#"<L [2] <B 0x00> <L [2] <A "MDLN"> <A "1.0">>>"#,
        r#"<L [4] <C2 2 "x"> <I8 -1 2> <U2 1 2 3> <L [0]>>"#,
        "<F8 1.5 -0.0 1e300>",
    ]
    .iter()
    .map(|s| Item::from_sml(s).unwrap().to_bytes().unwrap())
    .collect();
    for _ in 0..2_000_000 {
        let mut bytes = seeds[(rng.next() % seeds.len() as u64) as usize].clone();
        for _ in 0..1 + rng.next() % 3 {
            let r = rng.next();
            let m = match r % 5 {
                0 => Mutation::Set((r >> 8) as usize, (r >> 40) as u8),
                1 => Mutation::Flip((r >> 8) as usize, ((r >> 40) % 8) as u8),
                2 => Mutation::Insert((r >> 8) as usize, (r >> 40) as u8),
                3 => Mutation::Remove((r >> 8) as usize),
                _ => Mutation::Truncate((r >> 8) as usize),
            };
            apply(&mut bytes, &m);
        }
        decode_any(&bytes);
    }
}

#[test]
#[ignore = "soak test: cargo test --release -- --ignored"]
fn soak_random_sml() {
    let mut rng = Rng(0x5EC5_2026_1202_0003);
    let alphabet: Vec<char> = "<>[]LABUIFJCWS0123456789xX \"'\\.-+/*\n é"
        .chars()
        .collect();
    for _ in 0..2_000_000 {
        let len = (rng.next() % 40) as usize;
        let text: String = (0..len)
            .map(|_| alphabet[(rng.next() % alphabet.len() as u64) as usize])
            .collect();
        if let Ok(item) = Item::from_sml(&text) {
            assert_eq!(Item::from_sml(&item.to_string()).unwrap(), item, "{text:?}");
        }
        let _ = Message::from_sml(&text);
    }
}
