//! Conformance against a SEMI E5 message definition file: the request and reply structures of
//! `references/default_E005-00-1000.xsc` (third-party material, read at run time; the test
//! passes with a note when the file is absent).
//!
//! The file gives each message as a template: `<L[2] …>` a list of two, `<L[1] …>` a list of
//! any length whose elements look like the one shown, `<A[0] …>`, `<B[0] …>`, `<U1[0] …>`,
//! `<Boolean[0] …>` an item of that format, `<V[0] …>` an item of any format. Every reply the
//! simulated equipment gives, every message it sends of its own, and every request the `secs-gem`
//! host builds must fit the template of its SxFy.

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use common::*;
use secs2::{Item, Message};
use secs_testkit::Delivery;

/// A template item.
#[derive(Debug, Clone)]
enum Template {
    List {
        count: usize,
        children: Vec<Template>,
    },
    Item {
        format: String,
    },
}

/// Templates by (stream, function); a message may be defined more than once (S7F22).
type Definitions = HashMap<(u8, u8), Vec<Option<Template>>>;

fn definitions() -> Option<Definitions> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../references/default_E005-00-1000.xsc");
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut definitions = Definitions::new();
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.trim() == "." {
            if let Some((key, template)) = definition(&lines) {
                definitions.entry(key).or_default().push(template);
            }
            lines.clear();
        } else {
            lines.push(line.to_string());
        }
    }
    Some(definitions)
}

/// One definition: the `NAME: SxFy [W]` header, then the body template, if any.
fn definition(lines: &[String]) -> Option<((u8, u8), Option<Template>)> {
    let mut lines = lines.iter().skip_while(|l| l.trim().is_empty());
    let header = lines.next()?;
    let sxfy = header
        .split_whitespace()
        .find(|w| w.starts_with('S') && w.contains('F'))?;
    let (s, f) = sxfy[1..].split_once('F')?;
    let key = (s.parse().ok()?, f.parse().ok()?);
    // Comments run from `*` to the end of the line.
    let body: String = lines
        .map(|l| l.split('*').next().unwrap_or("").to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = body.chars().peekable();
    Some((key, parse(&mut chars)))
}

fn parse(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<Template> {
    while chars.peek().is_some_and(|c| *c != '<') {
        chars.next();
    }
    chars.next()?; // '<'
    let token: String =
        std::iter::from_fn(|| chars.next_if(|c| !c.is_whitespace() && *c != '>')).collect();
    let (format, count) = match token.split_once('[') {
        Some((format, rest)) => (
            format.to_string(),
            rest.trim_end_matches(']').parse().unwrap_or(0),
        ),
        None => (token.clone(), 0),
    };
    if format != "L" {
        for c in chars.by_ref() {
            if c == '>' {
                break;
            }
        }
        return Some(Template::Item { format });
    }
    let mut children = Vec::new();
    loop {
        match chars.peek() {
            None => break,
            Some('>') => {
                chars.next();
                break;
            }
            Some('<') => children.extend(parse(chars)),
            Some(_) => {
                chars.next();
            }
        }
    }
    Some(Template::List { count, children })
}

/// Whether `item` fits `template`, or why not.
fn fits(template: &Template, item: &Item, path: &str) -> Result<(), String> {
    match template {
        Template::Item { format } => {
            let ok = match format.as_str() {
                "V" => true,
                "A" => matches!(item, Item::Ascii(_) | Item::Jis8(_)),
                "B" => matches!(item, Item::Binary(_)),
                "Boolean" => matches!(item, Item::Boolean(_)),
                "U1" => matches!(item, Item::U1(_)),
                "U2" => matches!(item, Item::U2(_)),
                "U4" => matches!(item, Item::U4(_)),
                other => return Err(format!("{path}: unknown template format {other}")),
            };
            if ok {
                Ok(())
            } else {
                Err(format!("{path}: {format} expected, {} sent", item.format()))
            }
        }
        Template::List { count, children } => {
            let elements = item
                .as_list()
                .ok_or_else(|| format!("{path}: a list expected, {} sent", item.format()))?;
            if children.is_empty() {
                return Ok(());
            }
            // `L[1]` with one element shown: a list of any length.
            if *count <= 1 && children.len() == 1 {
                for (i, e) in elements.iter().enumerate() {
                    fits(&children[0], e, &format!("{path}.{}", i + 1))?;
                }
                return Ok(());
            }
            if elements.len() != children.len() {
                return Err(format!(
                    "{path}: {} elements expected, {} sent",
                    children.len(),
                    elements.len()
                ));
            }
            for (i, (t, e)) in children.iter().zip(elements).enumerate() {
                fits(t, e, &format!("{path}.{}", i + 1))?;
            }
            Ok(())
        }
    }
}

/// Checks `message` against every definition of its SxFy; one must fit.
fn check(definitions: &Definitions, message: &Message) -> Result<(), String> {
    let key = (message.stream(), message.function());
    let Some(templates) = definitions.get(&key) else {
        return Err(format!("{} is not defined in the file", message.name()));
    };
    let mut reasons = Vec::new();
    for template in templates {
        let result = match (template, message.body()) {
            (None, None) => Ok(()),
            (None, Some(_)) => Err("no body defined, one sent".to_string()),
            (Some(_), None) => Err("a body defined, none sent".to_string()),
            (Some(t), Some(body)) => fits(t, body, "body"),
        };
        match result {
            Ok(()) => return Ok(()),
            Err(reason) => reasons.push(reason),
        }
    }
    Err(format!("{message}: {}", reasons.join("; ")))
}

/// Where the file contradicts SEMI E5 itself, and E5's own form, which the simulator and the
/// host follow instead: why the message is excused from its template, or `None`.
fn known_error(message: &Message) -> Option<&'static str> {
    let empty_list = message.body().is_some_and(|b| b.as_list() == Some(&[]));
    match (message.stream(), message.function()) {
        (1, 13) if empty_list => Some(
            "the file gives only the equipment's S1F13 <L [2] MDLN SOFTREV>; E5's host form is <L [0]>",
        ),
        (2, 42)
            if message
                .body()
                .and_then(|b| b.get(1))
                .and_then(Item::as_list)
                == Some(&[]) =>
        {
            Some(
                "the file's S2F42 lacks the <L [2] CPNAME CPACK> level; E5: an empty list when no parameter is objected to",
            )
        }
        (6, 16) => Some(
            "the file gives S6F16 as a CEID alone; E5 defines it as S6F11's body, as the EQS manual does",
        ),
        _ => None,
    }
}

#[tokio::test]
async fn replies_and_equipment_messages_fit_the_e5_definitions() {
    let Some(definitions) = definitions() else {
        eprintln!("references/default_E005-00-1000.xsc not found: conformance test skipped");
        return;
    };
    let eq = start(tool().variable_limits(1001u32, "C", Item::f4(0.0), Item::f4(300.0))).await;
    let mut host = Host::connect(&eq).await;
    subscribe_lot_started(&host).await;

    // Requests that make every reply as full as it gets: names that exist, objections with
    // their details, values present.
    let requests = [
        "S1F1 W",
        "S1F3 W <L [2] <U4 1001> <U4 1002>>",
        "S1F11 W <L [0]>",
        "S1F13 W <L [0]>",
        "S1F21 W <L [0]>",
        "S1F23 W <L [0]>",
        "S2F13 W <L [0]>",
        "S2F15 W <L [1] <L [2] <U4 4001> <U2 200>>>",
        "S2F17 W",
        r#"S2F21 W <A "START">"#,
        r#"S2F23 W <L [5] <U4 1> <A "000001"> <U4 1> <U4 1> <L [1] <U4 1001>>>"#,
        "S2F25 W <B 1 2 3>",
        "S2F29 W <L [0]>",
        r#"S2F31 W <A "2026120312000000">"#,
        "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 200> <L [1] <U4 1002>>>>>",
        "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 5002> <L [1] <U4 200>>>>>",
        "S2F37 W <L [2] <BOOLEAN True> <L [0]>>",
        "S2F39 W <L [2] <U4 1> <U4 1000>>",
        r#"S2F41 W <L [2] <A "START"> <L [1] <L [2] <A "LOT"> <A "L1">>>>"#,
        "S2F43 W <L [1] <L [2] <U1 1> <L [1] <U1 1>>>>",
        "S2F45 W <L [2] <U4 1> <L [1] <L [2] <U4 1001> <L [1] <L [2] <B 1> <L [2] <F4 10> <F4 20>>>>>>>",
        "S2F45 W <L [2] <U4 1> <L [1] <L [2] <U4 1001> <L [1] <L [2] <B 1> <L [2] <F4 260> <F4 250>>>>>>>",
        "S2F47 W <L [1] <U4 1001>>",
        r#"S2F49 W <L [4] <U4 1> <A ""> <A "START"> <L [1] <L [2] <A "LOT"> <A "L1">>>>"#,
        "S5F3 W <L [2] <B 0x80> <U4 7001>>",
        "S5F5 W <U4>",
        "S5F7 W",
        "S6F15 W <U4 5001>",
        "S6F17 W <U4 5001>",
        "S6F19 W <U4 100>",
        "S6F21 W <U4 100>",
        "S6F23 W <U1 0>",
        r#"S7F1 W <L [2] <A "RECIPE-B"> <U4 6>>"#,
        r#"S7F3 W <L [2] <A "RECIPE-B"> <A "step 1">>"#,
        r#"S7F5 W <A "RECIPE-A">"#,
        r#"S7F17 W <L [1] <A "RECIPE-B">>"#,
        "S7F19 W",
        r#"S10F3 W <L [2] <B 0> <A "hello">>"#,
        r#"S10F5 W <L [2] <B 0> <L [2] <A "a"> <A "b">>>"#,
        "S1F15 W",
        "S1F17 W",
    ];
    let mut failures = Vec::new();
    for request in requests {
        let request = sml(request);
        if known_error(&request).is_none() {
            if let Err(e) = check(&definitions, &request) {
                failures.push(format!("request {e}"));
            }
        }
        let reply = host.hsms.send(request.clone()).await.unwrap().unwrap();
        assert_ne!(reply.function(), 0, "{request} was aborted");
        assert_ne!(reply.stream(), 9, "{request} was refused: {reply}");
        if let Some(why) = known_error(&reply) {
            eprintln!("{} not checked: {why}", reply.name());
            continue;
        }
        if let Err(e) = check(&definitions, &reply) {
            failures.push(format!("reply to {}: {e}", request.name()));
        }
    }

    // The equipment's own messages: S6F1 of the trace started above, S6F11, S6F13, S5F1,
    // S10F1, S2F17 (answered by the plain host with <B 0>, so only the request is checked).
    assert_eq!(
        eq.trigger(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        eq.trigger_annotated(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        eq.set_alarm(7001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        eq.send_terminal(1, "door").await.unwrap(),
        Delivery::Acknowledged(0)
    );
    let _ = eq.request_time().await;
    let mut seen = Vec::new();
    while let Ok(Some(message)) =
        tokio::time::timeout(Duration::from_millis(1500), host.primaries.recv()).await
    {
        if let Err(e) = check(&definitions, &message) {
            failures.push(format!("equipment message {e}"));
        }
        seen.push(message.name());
        if seen.len() >= 7 {
            break;
        }
    }
    for name in ["S6F1", "S6F11", "S6F13", "S5F1", "S10F1", "S2F17"] {
        assert!(seen.iter().any(|s| s == name), "{name} not sent: {seen:?}");
    }

    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_gem_host_requests_fit_the_e5_definitions() {
    use secs_gem::messages::{s1, s2, s5, s6, s7, s10};
    use secs_gem::{EventLink, Id, IdFormats, ReportDefinition};

    let Some(definitions) = definitions() else {
        eprintln!("references/default_E005-00-1000.xsc not found: conformance test skipped");
        return;
    };
    let f = IdFormats::default();
    let ids = [Id::from(1u32), Id::from(2u32)];
    let requests = vec![
        s1::s1f1(),
        s1::s1f3(&ids, &f).unwrap(),
        s1::s1f11(&ids, &f).unwrap(),
        s1::s1f13(),
        s1::s1f15(),
        s1::s1f17(),
        s1::s1f21(&ids, &f).unwrap(),
        s1::s1f23(&ids, &f).unwrap(),
        s2::s2f13(&ids, &f).unwrap(),
        s2::s2f15(&[(1u32.into(), Item::u4(5))], &f).unwrap(),
        s2::s2f17(),
        s2::s2f21(Item::ascii("START")),
        s2::s2f23(
            &s2::TraceRequest {
                trid: 1u32.into(),
                period: Duration::from_secs(1),
                total_samples: 10,
                group_size: 1,
                svids: ids.to_vec(),
            },
            &f,
        )
        .unwrap(),
        s2::s2f25(&[1, 2]),
        s2::s2f29(&ids, &f).unwrap(),
        s2::s2f31("2026120312000000"),
        s2::s2f33(&1u32.into(), &[ReportDefinition::new(1u32, [1u32])], &f).unwrap(),
        s2::s2f35(&1u32.into(), &[EventLink::new(1u32, [1u32])], &f).unwrap(),
        s2::s2f37(true, &ids, &f).unwrap(),
        s2::s2f39(&1u32.into(), 1000, &f).unwrap(),
        s2::s2f41(
            Item::ascii("START"),
            &[(Item::ascii("LOT"), Item::ascii("L1"))],
        ),
        s2::s2f43(&[(6, vec![11])]),
        s2::s2f45(
            &1u32.into(),
            &[s2::VariableLimits {
                vid: 1u32.into(),
                limits: vec![s2::LimitDefinition {
                    limitid: 1,
                    deadband: Some((Item::f4(2.0), Item::f4(1.0))),
                }],
            }],
            &f,
        )
        .unwrap(),
        s2::s2f47(&ids, &f).unwrap(),
        s2::s2f49(
            &1u32.into(),
            "",
            "START",
            &[(Item::ascii("LOT"), Item::ascii("L1"))],
            &f,
        )
        .unwrap(),
        s5::s5f3(true, Some(&1u32.into()), &f).unwrap(),
        s5::s5f5(&ids, &f).unwrap(),
        s5::s5f7(),
        s6::s6f15(&1u32.into(), &f).unwrap(),
        s6::s6f17(&1u32.into(), &f).unwrap(),
        s6::s6f19(&1u32.into(), &f).unwrap(),
        s6::s6f21(&1u32.into(), &f).unwrap(),
        s6::s6f23(false),
        s7::s7f1("R1", 10),
        s7::s7f3(&s7::ProcessProgram {
            ppid: "R1".into(),
            body: Item::ascii("x"),
        }),
        s7::s7f5("R1"),
        s7::s7f17(&["R1"]),
        s7::s7f19(),
        s10::s10f3(0, "hello"),
        s10::s10f5(0, &["a", "b"]),
    ];
    let failures: Vec<String> = requests
        .iter()
        .filter(|m| known_error(m).is_none())
        .filter_map(|m| check(&definitions, m).err())
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_template_reader_understands_the_file() {
    let Some(definitions) = definitions() else {
        return;
    };
    // A few definitions read back as the file writes them.
    let s1f14 = &definitions[&(1, 14)][0];
    let ok = sml(r#"S1F14 <L [2] <B 0> <L [2] <A "M"> <A "1">>>"#);
    assert!(fits(s1f14.as_ref().unwrap(), ok.body().unwrap(), "body").is_ok());
    let bad = sml(r#"S1F14 <L [2] <U1 0> <L [2] <A "M"> <A "1">>>"#);
    assert!(fits(s1f14.as_ref().unwrap(), bad.body().unwrap(), "body").is_err());
    assert!(definitions[&(1, 1)][0].is_none(), "S1F1 has no body");
    assert_eq!(
        definitions[&(7, 22)].len(),
        3,
        "S7F22 is defined three times"
    );
    assert!(check(&definitions, &sml("S6F11 W <L [3] <U4 1> <U4 2> <L [0]>>")).is_ok());
    assert!(check(&definitions, &sml("S6F11 W <L [2] <U4 1> <U4 2>>")).is_err());
}
