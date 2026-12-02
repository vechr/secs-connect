//! Cross-check against an independent open-source SECS-II implementation (Python).
//!
//! `fixtures/reference_vectors.txt` holds 1,500 random items plus length-boundary items, each
//! as the reference implementation's encoding and the same item in SML (see
//! `fixtures/gen_reference_vectors.py`).

use secs2::{DecodeLimits, Item};

const VECTORS: &str = include_str!("fixtures/reference_vectors.txt");

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len() % 2 == 0, "odd hex length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

fn vectors() -> impl Iterator<Item = (usize, Vec<u8>, &'static str)> {
    VECTORS
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.starts_with('#') && !line.is_empty())
        .map(|(i, line)| {
            let (bytes, sml) = line.split_once('\t').expect("tab-separated line");
            (i + 1, hex(bytes), sml)
        })
}

#[test]
fn fixture_is_complete() {
    // Guard against a truncated or regenerated-empty fixture passing vacuously.
    assert!(
        vectors().count() >= 1_500,
        "only {} vectors",
        vectors().count()
    );
}

#[test]
fn fixture_covers_every_length_byte_count() {
    let mut seen = [false; 4];
    for (_, bytes, _) in vectors() {
        seen[usize::from(bytes[0] & 0b11)] = true;
    }
    assert_eq!(seen, [false, true, true, true]);
}

#[test]
fn encodes_exactly_what_the_reference_encodes() {
    for (line, bytes, sml) in vectors() {
        let item = Item::from_sml(sml).unwrap_or_else(|e| panic!("line {line}: {e}"));
        let ours = item.to_bytes().unwrap();
        assert!(
            ours == bytes,
            "line {line}: encoding differs from the reference"
        );
        assert_eq!(item.encoded_len(), bytes.len(), "line {line}");
    }
}

#[test]
fn decodes_what_the_reference_encodes() {
    for (line, bytes, sml) in vectors() {
        let expected = Item::from_sml(sml).unwrap();
        let decoded = Item::decode_with(&bytes, DecodeLimits::DEFAULT)
            .unwrap_or_else(|e| panic!("line {line}: {e}"));
        assert!(decoded == expected, "line {line}: decoded item differs");
    }
}

#[test]
fn our_sml_matches_the_independent_printer() {
    // The generator's printer and ours agree on everything except float spelling (Python's
    // repr vs Rust's Debug); those are compared by re-parsing rather than by text.
    for (line, _, sml) in vectors() {
        let item = Item::from_sml(sml).unwrap();
        let printed = item.to_string();
        if !sml.contains("<F") {
            assert_eq!(printed, sml, "line {line}");
        }
        assert_eq!(Item::from_sml(&printed).unwrap(), item, "line {line}");
    }
}
