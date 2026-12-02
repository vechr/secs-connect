//! Arbitrary bytes into the decoder: it must not panic, and anything it accepts must
//! re-encode to bytes that decode to the same item.
#![no_main]

use libfuzzer_sys::fuzz_target;
use secs2::{DecodeLimits, Item};

fuzz_target!(|data: &[u8]| {
    let limits = DecodeLimits {
        max_depth: 64,
        max_items: 100_000,
    };
    if let Ok(item) = Item::decode_with(data, limits) {
        let bytes = item.to_bytes().expect("a decoded item fits the length limit");
        assert_eq!(Item::decode_with(&bytes, limits).unwrap(), item);
        let _ = item.to_string();
    }
    let _ = Item::decode_prefix(data, limits);
});
