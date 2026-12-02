//! Byte-exact vectors: the worked examples of SEMI E5-0301 §6.5, and real GEM bodies.

use secs2::{Format, Item, Message};

fn check(item: &Item, bytes: &[u8]) {
    assert_eq!(item.to_bytes().unwrap(), bytes, "encode {item}");
    assert_eq!(&Item::decode(bytes).unwrap(), item, "decode {item}");
    assert_eq!(item.encoded_len(), bytes.len(), "encoded_len {item}");
}

#[test]
fn e5_example_a_one_binary_byte() {
    // 00100001 item binary, 1 length byte / 00000001 / 10101010
    check(
        &Item::binary_byte(0b1010_1010),
        &[0b0010_0001, 0b0000_0001, 0b1010_1010],
    );
}

#[test]
fn e5_example_b_three_ascii_characters() {
    check(
        &Item::ascii("ABC"),
        &[0b0100_0001, 0b0000_0011, b'A', b'B', b'C'],
    );
}

#[test]
fn e5_example_c_three_two_byte_signed_integers() {
    // 01101001 item 2-byte integers / 00000110 six bytes, MSB first.
    check(
        &Item::I2(vec![1, -2, 0x1234]),
        &[0b0110_1001, 0b0000_0110, 0x00, 0x01, 0xFF, 0xFE, 0x12, 0x34],
    );
}

#[test]
fn e5_example_d_one_four_byte_float() {
    // 10010001 item 4-byte floating point / 00000100, IEEE 754, sign byte first.
    check(
        &Item::f4(-118.625),
        &[0b1001_0001, 0b0000_0100, 0xC2, 0xED, 0x40, 0x00],
    );
}

#[test]
fn e5_example_e_s5f1_alarm_report_body() {
    // The body of the S5F1 in example e: a list of ALCD (binary), ALID (1-byte integer 17)
    // and ALTX ("T1 HIGH").
    let body = [
        0b0000_0001,
        0b0000_0011, // list, 3 elements
        0b0010_0001,
        0b0000_0001,
        0b0000_0100, // binary, 1 byte: 4
        0b0110_0101,
        0b0000_0001,
        0b0001_0001, // I1, 1 byte: 17
        0b0100_0001,
        0b0000_0111,
        b'T',
        b'1',
        b' ',
        b'H',
        b'I',
        b'G',
        b'H', // ASCII, 7
    ];
    let expected = Item::list([Item::binary_byte(4), Item::i1(17), Item::ascii("T1 HIGH")]);
    check(&expected, &body);
    assert_eq!(
        body.len(),
        17,
        "E5: 'The entire message contains 17 bytes of data'"
    );

    let s5f1 = Message::decode_body(5, 1, false, &body).unwrap();
    assert_eq!(
        s5f1.to_string(),
        r#"S5F1 <L [3] <B 0x04> <I1 17> <A "T1 HIGH">> ."#
    );
}

#[test]
fn e5_table_1_format_bytes() {
    // The format byte of each format with one length byte: code << 2 | 1.
    let expected = [
        (Format::List, 0x01),
        (Format::Binary, 0x21),
        (Format::Boolean, 0x25),
        (Format::Ascii, 0x41),
        (Format::Jis8, 0x45),
        (Format::Localized, 0x49),
        (Format::I8, 0x61),
        (Format::I1, 0x65),
        (Format::I2, 0x69),
        (Format::I4, 0x71),
        (Format::F8, 0x81),
        (Format::F4, 0x91),
        (Format::U8, 0xA1),
        (Format::U1, 0xA5),
        (Format::U2, 0xA9),
        (Format::U4, 0xB1),
    ];
    for (format, byte) in expected {
        assert_eq!(Item::empty(format).to_bytes().unwrap()[0], byte, "{format}");
    }
}

#[test]
fn e5_6_4_localized_string_length_includes_its_header() {
    // "a 2 byte localized string ... will have a 4 byte length in the item header."
    let item = Item::localized(secs2::encoding::UCS2, vec![0x30, 0x42]); // あ in UCS-2
    check(&item, &[0x49, 0x04, 0x00, 0x01, 0x30, 0x42]);
}

#[test]
fn s1f13_establish_communications_from_the_host() {
    // S1F13 W from a host: an empty list (<L [0]>).
    let m = Message::new(1, 13, true, Some(Item::empty_list())).unwrap();
    assert_eq!(m.encode_body().unwrap(), [0x01, 0x00]);
}

#[test]
fn s1f14_establish_communications_ack() {
    // <L [2] <B 0x00> <L [2] <A "MDLN"> <A "1.0">>>
    let body = [
        0x01, 0x02, 0x21, 0x01, 0x00, 0x01, 0x02, 0x41, 0x04, b'M', b'D', b'L', b'N', 0x41, 0x03,
        b'1', b'.', b'0',
    ];
    let item = Item::from_sml(r#"<L [2] <B 0x00> <L [2] <A "MDLN"> <A "1.0">>>"#).unwrap();
    check(&item, &body);
    let commack = item.get(0).and_then(Item::to_u64);
    assert_eq!(commack, Some(0));
}

#[test]
fn s2f33_define_report() {
    // DATAID 1, RPTID 100 with VIDs 1001 and 1002 (all U4).
    let sml = "<L [2] <U4 1> <L [1] <L [2] <U4 100> <L [2] <U4 1001> <U4 1002>>>>>";
    let item = Item::from_sml(sml).unwrap();
    let bytes = item.to_bytes().unwrap();
    #[rustfmt::skip]
    let expected = [
        0x01, 0x02,
            0xB1, 0x04, 0, 0, 0, 1,
            0x01, 0x01,
                0x01, 0x02,
                    0xB1, 0x04, 0, 0, 0, 100,
                    0x01, 0x02,
                        0xB1, 0x04, 0, 0, 0x03, 0xE9,
                        0xB1, 0x04, 0, 0, 0x03, 0xEA,
    ];
    assert_eq!(bytes, expected);
    assert_eq!(item.to_string(), sml);
}

#[test]
fn s6f11_event_report_values_read_back() {
    let sml = r#"<L [3] <U4 7> <U4 1000> <L [1] <L [2] <U4 100> <L [3] <A "LOT-0001"> <F4 72.5> <BOOLEAN TRUE>>>>>"#;
    let item = Item::from_sml(sml).unwrap();
    let decoded = Item::decode(&item.to_bytes().unwrap()).unwrap();
    let report = decoded.get(2).and_then(|r| r.get(0)).unwrap();
    let values = report.get(1).and_then(Item::as_list).unwrap();
    assert_eq!(decoded.get(1).and_then(Item::to_u64), Some(1000)); // CEID
    assert_eq!(report.get(0).and_then(Item::to_u64), Some(100)); // RPTID
    assert_eq!(values[0].as_str(), Some("LOT-0001"));
    assert_eq!(values[1].to_f64(), Some(72.5));
    assert_eq!(values[2].as_bool(), Some(true));
}
