//! Property tests: every parser survives arbitrary bodies, IDs round-trip in every format,
//! and report decoding never loses a value.

use secs_gem::messages::{s1, s2, s5, s6, s7, s9, s10};
use secs_gem::{EventLink, Id, IdFormat, IdFormats, ReportDefinition, ReportRegistry};
use proptest::collection::vec;
use proptest::prelude::*;
use secs2::{Item, Message};

fn leaf() -> impl Strategy<Value = Item> {
    prop_oneof![
        vec(any::<u8>(), 0..4).prop_map(Item::Binary),
        vec(any::<bool>(), 0..3).prop_map(Item::Boolean),
        "[ -~]{0,8}".prop_map(Item::ascii),
        vec(any::<u8>(), 0..3).prop_map(Item::U1),
        vec(any::<u16>(), 0..3).prop_map(Item::U2),
        vec(any::<u32>(), 0..3).prop_map(Item::U4),
        vec(any::<u64>(), 0..2).prop_map(Item::U8),
        vec(any::<i8>(), 0..2).prop_map(Item::I1),
        vec(any::<i32>(), 0..2).prop_map(Item::I4),
        vec(any::<i64>(), 0..2).prop_map(Item::I8),
        vec(any::<f32>(), 0..2).prop_map(Item::F4),
    ]
}

fn item() -> impl Strategy<Value = Item> {
    leaf().prop_recursive(5, 64, 7, |inner| vec(inner, 0..7).prop_map(Item::List))
}

/// Every parser, each on the message it parses, with `body`.
fn parse_everything(body: Option<Item>) {
    let m = |s: u8, f: u8| Message::new(s, f, false, body.clone()).unwrap();
    let _ = s1::parse_s1f2(&m(1, 2));
    let _ = s1::parse_s1f4(&m(1, 4));
    let _ = s1::parse_s1f12(&m(1, 12));
    let _ = s1::parse_s1f14(&m(1, 14));
    let _ = s1::parse_s1f16(&m(1, 16));
    let _ = s1::parse_s1f18(&m(1, 18));
    let _ = s1::parse_s1f22(&m(1, 22));
    let _ = s1::parse_s1f24(&m(1, 24));
    let _ = s2::parse_s2f14(&m(2, 14));
    let _ = s2::parse_s2f16(&m(2, 16));
    let _ = s2::parse_s2f18(&m(2, 18));
    let _ = s2::parse_s2f30(&m(2, 30));
    let _ = s2::parse_s2f32(&m(2, 32));
    let _ = s2::parse_s2f34(&m(2, 34));
    let _ = s2::parse_s2f36(&m(2, 36));
    let _ = s2::parse_s2f38(&m(2, 38));
    let _ = s2::parse_s2f42(&m(2, 42));
    let _ = s5::parse_s5f1(&m(5, 1));
    let _ = s5::parse_s5f4(&m(5, 4));
    let _ = s5::parse_s5f6(&m(5, 6));
    let _ = s6::parse_s6f11(&m(6, 11));
    let _ = s6::parse_s6f16(&m(6, 16));
    let _ = s7::parse_s7f2(&m(7, 2));
    let _ = s7::parse_s7f4(&m(7, 4));
    let _ = s7::parse_s7f6(&m(7, 6));
    let _ = s7::parse_s7f18(&m(7, 18));
    let _ = s7::parse_s7f20(&m(7, 20));
    for f in [1, 3, 5, 7, 9, 11, 13, 2, 4] {
        let _ = s9::parse_s9(&m(9, f));
    }
    let _ = s10::parse_s10f1(&m(10, 1));
    let _ = s10::parse_s10f4(&m(10, 4));
}

fn in_range(format: IdFormat) -> impl Strategy<Value = i128> {
    let (lo, hi): (i128, i128) = match format {
        IdFormat::U1 => (0, u8::MAX.into()),
        IdFormat::U2 => (0, u16::MAX.into()),
        IdFormat::U4 => (0, u32::MAX.into()),
        IdFormat::U8 => (0, u64::MAX.into()),
        IdFormat::I1 => (i8::MIN.into(), i8::MAX.into()),
        IdFormat::I2 => (i16::MIN.into(), i16::MAX.into()),
        IdFormat::I4 => (i32::MIN.into(), i32::MAX.into()),
        IdFormat::I8 => (i64::MIN.into(), i64::MAX.into()),
        IdFormat::A => (i64::MIN.into(), u64::MAX.into()),
    };
    lo..=hi
}

fn format() -> impl Strategy<Value = IdFormat> {
    prop::sample::select(vec![
        IdFormat::U1,
        IdFormat::U2,
        IdFormat::U4,
        IdFormat::U8,
        IdFormat::I1,
        IdFormat::I2,
        IdFormat::I4,
        IdFormat::I8,
        IdFormat::A,
    ])
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 3_000, ..ProptestConfig::default() })]

    #[test]
    fn parsers_never_panic(body in proptest::option::of(item())) {
        parse_everything(body);
    }

    #[test]
    fn numeric_ids_round_trip_in_every_format(
        (format, n) in format().prop_flat_map(|f| (Just(f), in_range(f)))
    ) {
        let id = Id::Num(n);
        let item = id.to_item(format).unwrap();
        if format == IdFormat::A {
            prop_assert_eq!(Id::from_item(&item), Some(Id::Text(n.to_string())));
        } else {
            prop_assert_eq!(Id::from_item(&item), Some(id));
        }
    }

    #[test]
    fn out_of_range_ids_are_refused(n in any::<i128>(), format in format()) {
        let fits = match format {
            IdFormat::U1 => u8::try_from(n).is_ok(),
            IdFormat::U2 => u16::try_from(n).is_ok(),
            IdFormat::U4 => u32::try_from(n).is_ok(),
            IdFormat::U8 => u64::try_from(n).is_ok(),
            IdFormat::I1 => i8::try_from(n).is_ok(),
            IdFormat::I2 => i16::try_from(n).is_ok(),
            IdFormat::I4 => i32::try_from(n).is_ok(),
            IdFormat::I8 => i64::try_from(n).is_ok(),
            IdFormat::A => true,
        };
        prop_assert_eq!(Id::Num(n).to_item(format).is_ok(), fits);
    }

    #[test]
    fn builders_reject_ids_that_do_not_fit_and_accept_the_rest(
        ids in vec(any::<i64>(), 0..5),
        format in format(),
    ) {
        let ids: Vec<Id> = ids.into_iter().map(Id::from).collect();
        let formats = IdFormats::all(format);
        let all_fit = ids.iter().all(|id| id.to_item(format).is_ok());
        prop_assert_eq!(s1::s1f3(&ids, &formats).is_ok(), all_fit);
        let reports = [ReportDefinition { rptid: Id::from(1u8), vids: ids.clone() }];
        prop_assert_eq!(s2::s2f33(&Id::from(1u8), &reports, &formats).is_ok(), all_fit);
        let links: Vec<EventLink> = ids.iter().map(|id| EventLink { ceid: id.clone(), rptids: vec![] }).collect();
        prop_assert_eq!(s2::s2f35(&Id::from(1u8), &links, &formats).is_ok(), all_fit);
    }

    #[test]
    fn decoding_keeps_every_value(
        definitions in vec((0u32..8, vec(0u32..50, 0..4)), 0..6),
        reports in vec((0u32..10, vec(leaf(), 0..4)), 0..6),
    ) {
        let mut registry = ReportRegistry::default();
        registry.define(&definitions.iter().map(|(r, v)| ReportDefinition::new(*r, v.clone())).collect::<Vec<_>>());
        let report = s6::EventReport {
            dataid: Id::from(1u8),
            ceid: Id::from(2u8),
            reports: reports.iter().map(|(r, v)| (Id::from(*r), v.clone())).collect(),
        };
        let event = registry.decode(report.clone());
        prop_assert_eq!(event.reports.len(), report.reports.len());
        for (decoded, (rptid, values)) in event.reports.iter().zip(&report.reports) {
            prop_assert_eq!(&decoded.rptid, rptid);
            prop_assert_eq!(&decoded.values, values);
            if let Some(vids) = &decoded.vids {
                prop_assert_eq!(vids.len(), values.len());
                prop_assert_eq!(Some(vids.as_slice()), registry.get(rptid));
            }
        }
    }
}
