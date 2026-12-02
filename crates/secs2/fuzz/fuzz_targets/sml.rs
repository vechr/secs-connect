//! Arbitrary text into the SML parser: it must not panic, and anything it accepts must print
//! and parse back to the same item.
#![no_main]

use libfuzzer_sys::fuzz_target;
use secs2::{Item, Message};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(item) = Item::from_sml(text) {
        let canonical = item.to_string();
        let again = Item::from_sml(&canonical).expect("printed SML parses");
        // NaN payloads are the one documented loss; compare the canonical text instead.
        assert_eq!(again.to_string(), canonical);
        assert!(item.to_bytes().is_ok());
    }
    let _ = Message::from_sml(text);
});
