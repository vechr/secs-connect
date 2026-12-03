//! Real message definition files: every message in the `*.xsc` files in
//! `<workspace>/references/` (a SEMI E5 standard set and equipment-specific sets).
//!
//! Those files are third-party material and are not part of the crate, so this test reads
//! them at run time and passes with a note when the folder is absent.
//!
//! A definition file mixes concrete messages (`<U4[1] CEID 2003>`) with templates (`<V SVID>`,
//! a count with no value such as `<B[1] SFCD >`, or a `[0]` list holding a prototype
//! element). secs2 parses concrete values only, so:
//!
//! - every message the parser accepts must encode, decode and print back to itself;
//! - every message it refuses must be a template, refused for that reason, never for a
//!   syntax the dialect allows.

use std::path::PathBuf;

use secs2::Message;

fn definition_files() -> Option<Vec<(String, String)>> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../references");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "xsc"))
        .collect();
    files.sort();
    Some(
        files
            .into_iter()
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                // The files are ASCII, but read lossily so one odd byte cannot stop the test.
                let text = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned();
                (name, text)
            })
            .collect(),
    )
}

/// Splits a file into message definitions: each ends with a line holding only `.`.
fn messages(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut start = 1;
    for (i, line) in text.lines().enumerate() {
        if current.trim().is_empty() {
            current.clear();
            start = i + 1;
        }
        current.push_str(line);
        current.push('\n');
        if line.trim() == "." {
            out.push((start, std::mem::take(&mut current)));
        }
    }
    out
}

/// Whether a definition is one of the equipment server's configuration sections
/// (`DATAVARIABLES:`, `SCRIPTS:`, `VFEI_TO_NONGEM_MESSAGES:` …): a label alone on its first
/// line, with no `SxFy`. Those hold lists of variables or sequences, not a message.
fn is_section(definition: &str) -> bool {
    let first = definition
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    first.len() > 1
        && first.ends_with(':')
        && first[..first.len() - 1]
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Whether a refusal is the parser declining a template, as opposed to a dialect bug.
///
/// A count mismatch only counts as a template in its two template shapes: a count with no
/// value at all (`<B[1] SFCD >`), or a `[0]` list holding one prototype element ("repeat
/// this"). A value misread as a name would leave any other mismatch, and that must fail
/// the test, not hide in this category.
fn is_template_refusal(message: &str) -> bool {
    message.contains("template placeholder")
        || message.contains("does not match the 0 element(s)")
        || message.starts_with("[0] does not match")
}

#[test]
fn configuration_sections_are_recognized() {
    assert!(is_section(
        "DATAVARIABLES:
<L
>.
"
    ));
    assert!(is_section(
        "
VFEI_TO_NONGEM_MESSAGES:
<L
>
.
"
    ));
    assert!(!is_section(
        "R: S1F1 W *  Are You There Request
.
"
    ));
    assert!(!is_section(
        "S1F1 W
.
"
    ));
    assert!(!is_section(
        ":
"
    ));
}

#[test]
fn every_concrete_message_round_trips_and_only_templates_are_refused() {
    let Some(files) = definition_files() else {
        eprintln!("references/ not found: definition file test skipped");
        return;
    };
    let (mut total_parsed, mut total_templates, mut total_sections) = (0, 0, 0);
    for (name, text) in &files {
        let (mut parsed, mut templates, mut sections) = (0, 0, 0);
        let mut problems = Vec::new();
        for (line, definition) in messages(text) {
            if is_section(&definition) {
                sections += 1;
                continue;
            }
            match Message::from_sml(&definition) {
                Ok(message) => {
                    parsed += 1;
                    let bytes = message.encode_body().unwrap();
                    let back = Message::decode_body(
                        message.stream(),
                        message.function(),
                        message.w_bit(),
                        &bytes,
                    )
                    .unwrap();
                    assert_eq!(back, message, "{name}:{line}");
                    assert_eq!(
                        Message::from_sml(&message.to_string()).unwrap(),
                        message,
                        "{name}:{line}"
                    );
                    assert_eq!(
                        Message::from_sml(&format!("{message:#}")).unwrap(),
                        message,
                        "{name}:{line}"
                    );
                }
                Err(e) if is_template_refusal(&e.message) => templates += 1,
                Err(e) => problems.push(format!("{name}:{}: {e}", line + e.line - 1)),
            }
        }
        eprintln!(
            "{name}: {parsed} concrete, {templates} templates refused, {sections} configuration sections skipped"
        );
        assert!(
            problems.is_empty(),
            "unexpected refusals:\n{}",
            problems.join("\n")
        );
        assert!(parsed > 0, "{name}: no concrete message parsed");
        total_parsed += parsed;
        total_templates += templates;
        total_sections += sections;
    }
    eprintln!(
        "total: {total_parsed} concrete, {total_templates} templates, {total_sections} sections"
    );
}
