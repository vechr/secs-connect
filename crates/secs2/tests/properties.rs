//! Property tests over random item trees: every guarantee in the crate docs, checked on
//! thousands of generated inputs (more with `PROPTEST_CASES=100000`).

use proptest::collection::vec;
use proptest::prelude::*;
use secs2::{DecodeErrorKind, DecodeLimits, Format, Item, Message};

/// Any non-list item, floats over every bit pattern (signalling NaNs included).
fn leaf() -> impl Strategy<Value = Item> {
    let n = 0..12usize;
    prop_oneof![
        vec(any::<u8>(), n.clone()).prop_map(Item::Binary),
        vec(any::<bool>(), n.clone()).prop_map(Item::Boolean),
        vec(any::<u8>(), n.clone()).prop_map(Item::Ascii),
        vec(any::<u8>(), n.clone()).prop_map(Item::Jis8),
        (any::<u16>(), vec(any::<u8>(), n.clone()))
            .prop_map(|(encoding, text)| Item::Localized { encoding, text }),
        vec(any::<i8>(), n.clone()).prop_map(Item::I1),
        vec(any::<i16>(), n.clone()).prop_map(Item::I2),
        vec(any::<i32>(), n.clone()).prop_map(Item::I4),
        vec(any::<i64>(), n.clone()).prop_map(Item::I8),
        vec(any::<u8>(), n.clone()).prop_map(Item::U1),
        vec(any::<u16>(), n.clone()).prop_map(Item::U2),
        vec(any::<u32>(), n.clone()).prop_map(Item::U4),
        vec(any::<u64>(), n.clone()).prop_map(Item::U8),
        vec(any::<u32>().prop_map(f32::from_bits), n.clone()).prop_map(Item::F4),
        vec(any::<u64>().prop_map(f64::from_bits), n).prop_map(Item::F8),
    ]
}

/// Any item: up to 6 list levels, up to 10 elements per list.
fn item() -> impl Strategy<Value = Item> {
    leaf().prop_recursive(6, 256, 10, |inner| vec(inner, 0..10).prop_map(Item::List))
}

/// Replaces every NaN with the canonical one: SML spells all NaNs `NaN`.
fn canonical_nan(item: &Item) -> Item {
    match item {
        Item::List(items) => Item::List(items.iter().map(canonical_nan).collect()),
        Item::F4(v) => Item::F4(
            v.iter()
                .map(|x| if x.is_nan() { f32::NAN } else { *x })
                .collect(),
        ),
        Item::F8(v) => Item::F8(
            v.iter()
                .map(|x| if x.is_nan() { f64::NAN } else { *x })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// An independent encoder that writes every header with three length bytes, the widest
/// form E5 allows. The decoder must read it the same as the minimal form.
fn encode_wide(item: &Item, out: &mut Vec<u8>) {
    let minimal = Item::empty(item.format()).to_bytes().unwrap();
    let format_byte = (minimal[0] & !0b11) | 0b11;
    let body: Vec<u8> = match item {
        Item::List(items) => {
            let mut body = Vec::new();
            for child in items {
                encode_wide(child, &mut body);
            }
            body
        }
        // Reuse the real encoder for the values, then strip its header.
        other => {
            let bytes = other.to_bytes().unwrap();
            let header = 1 + usize::from(bytes[0] & 0b11);
            bytes[header..].to_vec()
        }
    };
    let length = match item {
        Item::List(items) => items.len(),
        _ => body.len(),
    };
    out.push(format_byte);
    out.extend_from_slice(&(length as u32).to_be_bytes()[1..]);
    out.extend(body);
}

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|c| c.parse().ok())
            .unwrap_or(cases),
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config(3_000))]

    #[test]
    fn binary_round_trip(item in item()) {
        let bytes = item.to_bytes().unwrap();
        prop_assert_eq!(bytes.len(), item.encoded_len());
        prop_assert_eq!(Item::decode(&bytes).unwrap(), item);
    }

    #[test]
    fn encoding_is_canonical(item in item()) {
        // Decoding then re-encoding a canonical encoding gives the same bytes.
        let bytes = item.to_bytes().unwrap();
        let again = Item::decode(&bytes).unwrap().to_bytes().unwrap();
        prop_assert_eq!(again, bytes);
    }

    #[test]
    fn wide_length_bytes_decode_the_same(item in item()) {
        let mut wide = Vec::new();
        encode_wide(&item, &mut wide);
        prop_assert_eq!(Item::decode(&wide).unwrap(), item);
    }

    #[test]
    fn sml_round_trip(item in item()) {
        let item = canonical_nan(&item);
        let compact = item.to_string();
        prop_assert_eq!(Item::from_sml(&compact).unwrap(), item.clone(), "{}", compact);
        let pretty = format!("{item:#}");
        prop_assert_eq!(Item::from_sml(&pretty).unwrap(), item.clone(), "{}", pretty);
        prop_assert!(compact.is_ascii() && !compact.contains('\n'));
    }

    #[test]
    fn every_strict_prefix_is_incomplete(item in item()) {
        let bytes = item.to_bytes().unwrap();
        for cut in 0..bytes.len() {
            let err = Item::decode(&bytes[..cut]).unwrap_err();
            let ok = matches!(err.kind, DecodeErrorKind::UnexpectedEof { needed } if needed > 0)
                || (cut == 0 && err.kind == DecodeErrorKind::Empty);
            prop_assert!(ok, "cut {}: {}", cut, err);
        }
    }

    #[test]
    fn prefix_decoding_ignores_what_follows(item in item(), tail in vec(any::<u8>(), 0..16)) {
        let mut bytes = item.to_bytes().unwrap();
        let length = bytes.len();
        bytes.extend(&tail);
        let (decoded, used) = Item::decode_prefix(&bytes, DecodeLimits::DEFAULT).unwrap();
        prop_assert_eq!(decoded, item);
        prop_assert_eq!(used, length);
        if !tail.is_empty() {
            let err = Item::decode(&bytes).unwrap_err();
            prop_assert_eq!(err.offset, length);
            prop_assert_eq!(err.kind, DecodeErrorKind::TrailingBytes { count: tail.len() });
        }
    }

    #[test]
    fn concatenated_items_decode_in_sequence(items in vec(item(), 1..6)) {
        let mut bytes = Vec::new();
        for item in &items {
            item.encode_into(&mut bytes).unwrap();
        }
        let mut rest = &bytes[..];
        for item in &items {
            let (decoded, used) = Item::decode_prefix(rest, DecodeLimits::DEFAULT).unwrap();
            prop_assert_eq!(&decoded, item);
            rest = &rest[used..];
        }
        prop_assert!(rest.is_empty());
    }

    #[test]
    fn message_round_trip(
        stream in 0u8..=127,
        function in any::<u8>(),
        w_bit in any::<bool>(),
        body in proptest::option::of(item()),
    ) {
        let message = Message::new(stream, function, w_bit, body.map(|b| canonical_nan(&b))).unwrap();
        let bytes = message.encode_body().unwrap();
        prop_assert_eq!(&Message::decode_body(stream, function, w_bit, &bytes).unwrap(), &message);
        prop_assert_eq!(&Message::from_sml(&message.to_string()).unwrap(), &message);
        prop_assert_eq!(&Message::from_sml(&format!("{message:#}")).unwrap(), &message);
    }

    #[test]
    fn decoded_trees_respect_the_limits(item in item(), max_depth in 0usize..8, max_items in 1usize..64) {
        let limits = DecodeLimits { max_depth, max_items };
        let bytes = item.to_bytes().unwrap();
        let (depth, count) = shape(&item);
        match Item::decode_with(&bytes, limits) {
            Ok(decoded) => {
                prop_assert!(depth <= max_depth && count <= max_items);
                prop_assert_eq!(decoded, item);
            }
            Err(e) => {
                let expected = match e.kind {
                    DecodeErrorKind::TooDeep { .. } => depth > max_depth,
                    DecodeErrorKind::TooManyItems { .. } => count > max_items,
                    _ => false,
                };
                prop_assert!(expected, "{} (depth {}, items {})", e, depth, count);
            }
        }
    }

    #[test]
    fn accessors_agree_with_formats(item in leaf()) {
        prop_assert_eq!(Item::empty(item.format()).format(), item.format());
        let single = item.len() == 1;
        match item.format() {
            Format::I1 | Format::I2 | Format::I4 | Format::I8 => {
                prop_assert_eq!(item.to_i64().is_some(), single);
            }
            Format::U1 | Format::U2 | Format::U4 | Format::Binary => {
                prop_assert_eq!(item.to_u64().is_some(), single);
            }
            Format::F4 | Format::F8 => prop_assert_eq!(item.to_f64().is_some(), single),
            Format::Boolean => prop_assert_eq!(item.as_bool().is_some(), single),
            _ => {}
        }
    }
}

/// (list nesting depth, total item count)
fn shape(item: &Item) -> (usize, usize) {
    match item {
        Item::List(items) => {
            let (depth, count) = items
                .iter()
                .map(shape)
                .fold((0, 0), |(d, c), (d2, c2)| (d.max(d2), c + c2));
            (depth + 1, count + 1)
        }
        _ => (0, 1),
    }
}
