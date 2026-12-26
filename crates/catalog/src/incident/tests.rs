//! What the writer does to the texts of the cluster. What each part says is tested where the
//! parts are written (`crates/ui-dioxus/src/incident/tests.rs`), with the redaction of the app.

use super::*;
use crate::{CopyRaw, Locale};

/// Friday 2026-11-13 20:47 UTC.
const NOW: UnixMillis = 1_794_602_820_000;

/// Hides every word that starts with `ghp_`, and what follows `password=`.
fn hide(text: &str) -> (String, u32) {
    let mut hidden = 0;
    let mut kept = String::new();
    let mut rest = text;
    while let Some(at) = ["ghp_", "password="]
        .iter()
        .filter_map(|start| rest.find(start))
        .min()
    {
        let value = match rest[at..].strip_prefix("password=") {
            Some(_) => at + "password=".len(),
            None => at,
        };
        let end = rest[value..]
            .find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_')
            .map_or(rest.len(), |end| value + end);
        kept.push_str(&rest[..value]);
        if end > value {
            kept.push_str("[REDACTED]");
            hidden += 1;
        }
        rest = &rest[end..];
    }
    kept.push_str(rest);
    (kept, hidden)
}

fn write(report: &Report) -> Written {
    Catalog::french_with_offset_hours(1).write_incident(report, &hide)
}

/// A report of one part.
fn with(blocks: Vec<Block>) -> Report {
    Report {
        title: "api redémarre en boucle".to_string(),
        sections: vec![Section {
            title: Some("Logs".to_string()),
            blocks,
        }],
        at: NOW,
        ..Report::default()
    }
}

/// What the only part of `report` says, under its title.
fn part(report: &Report) -> String {
    let text = write(report).text;
    let (_, part) = text.split_once("### Logs\n").expect("the part is there");
    let (part, _) = part
        .rsplit_once("\n\nRapport")
        .expect("the footer is there");
    part.to_string()
}

fn said(text: &str) -> String {
    let words = Words::Said(text.to_string());
    part(&with(vec![Block::Lines(vec![Line(vec![words])])]))
}

fn step(name: &str, sentence: &str, raw: Option<&str>) -> CopyLine {
    let mut header = CopyText::text("Pod ");
    header.push_code(name);
    CopyLine::Node(CopyNode {
        header,
        sentence: CopyText::text(sentence),
        codes: Some(CopyText::text("rule.pod.container")),
        raw: raw.map(|message| CopyRaw {
            head: "CrashLoopBackOff · 21:43".to_string(),
            message: message.to_string(),
        }),
    })
}

#[test]
fn the_title_the_notes_the_parts_then_the_footer() {
    let mut report = with(vec![
        Block::Lines(vec![Line::text("Première"), Line::text("Seconde")]),
        Block::Items(vec![Line::text("un"), Line::text("deux")]),
        Block::Lines(vec![Line::text("Fin")]),
    ]);
    report.notes = "  Retour à la 2.3.9.\nÉquipe *paiement* prévenue.\n\n".to_string();
    assert_eq!(
        write(&report).text,
        "## api redémarre en boucle\n\n\
         Retour à la 2.3.9.\nÉquipe *paiement* prévenue.\n\n\
         ### Logs\nPremière  \nSeconde\n- un\n- deux\n\nFin\n\n\
         Rapport de Kubetaro, 2026-11-13 21:47 UTC+1.\n"
    );
}

/// The summary has no title: its list stands apart from the lines over it.
#[test]
fn a_part_without_a_title_has_its_list_after_an_empty_line() {
    let mut report = with(vec![
        Block::Lines(vec![Line::text("En cours")]),
        Block::Items(vec![Line::text("un")]),
    ]);
    report.sections[0].title = None;
    let text = write(&report).text;
    assert!(
        text.contains("boucle\n\nEn cours\n\n- un\n\nRapport"),
        "{text}"
    );
}

#[test]
fn a_part_that_says_nothing_has_no_title() {
    let empty = [
        vec![],
        vec![Block::Log(Vec::new())],
        vec![Block::Items(Vec::new())],
        vec![Block::Chain(Box::default())],
    ];
    for blocks in empty {
        let text = write(&with(blocks.clone())).text;
        assert!(!text.contains("###"), "{blocks:?}: {text}");
    }
}

#[test]
fn a_secret_is_hidden_before_anything_else_happens_to_it() {
    // Escaped first, the underscores of the token would have a backslash each, and the
    // token would no longer look like one.
    let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    let mut chain = CopyChain {
        lines: vec![step(token, token, Some(token))],
        lists: vec![crate::CopyList {
            title: CopyText::text(token),
            items: vec![CopyText::text(token)],
        }],
        ..CopyChain::default()
    };
    chain.lines.push(CopyLine::Note(CopyText::text(token)));
    let words = |make: fn(String) -> Words| Line(vec![make(token.to_string())]);
    let mut report = with(vec![
        Block::Lines(vec![
            words(Words::Text),
            words(Words::Strong),
            words(Words::Value),
            words(Words::Said),
        ]),
        Block::Items(vec![words(Words::Said)]),
        Block::Chain(Box::new(chain)),
        Block::Log(vec![LogText {
            text: format!("21:43:04 login {token} ok"),
            hidden: 2,
        }]),
    ]);
    report.title = format!("api: {token}");
    report.length = Length::Full;
    report.sections[0].title = Some(token.to_string());
    let written = write(&report);
    assert!(!written.text.contains("abcdef"), "{}", written.text);
    // The title, the title of the part, 4 words, 1 item, 6 of the chain, 1 of the log, and
    // the 2 that the log had lost before.
    assert_eq!(written.hidden, 16, "{}", written.text);
    assert!(
        written
            .text
            .ends_with("16 valeurs masquées\u{a0}: `[REDACTED]`.\n"),
        "{}",
        written.text
    );
}

#[test]
fn a_secret_cut_in_two_pieces_is_hidden_too() {
    let mut sentence = CopyText::text("refused with password=");
    sentence.push_code("hunter2");
    let chain = CopyChain {
        lines: vec![CopyLine::Node(CopyNode {
            header: CopyText::text("Pod"),
            sentence,
            codes: None,
            raw: None,
        })],
        ..CopyChain::default()
    };
    let text = part(&with(vec![Block::Chain(Box::new(chain))]));
    assert_eq!(text, "1. Pod  \n   refused with password=`[REDACTED]`");
}

#[test]
fn a_long_text_is_cut_after_its_secrets_are_hidden() {
    // Cut first, the end of the token would be gone and its start would stay.
    let text = format!("{} password=hunter2hunter2", "a".repeat(226));
    let written = said(&text);
    assert!(!written.contains("hunter"), "{written}");
    let long = said(&"é".repeat(500));
    assert_eq!(long.chars().count(), 241, "{long}");
    assert!(long.ends_with('…'), "{long}");
    let mut full = with(vec![Block::Lines(vec![Line(vec![Words::Said(
        "é".repeat(500),
    )])])]);
    full.length = Length::Full;
    assert_eq!(part(&full).chars().count(), 500);
}

#[test]
fn a_message_that_markdown_would_change_goes_in_code() {
    assert_eq!(
        said("Back-off restarting failed container api"),
        "Back-off restarting failed container api"
    );
    assert_eq!(
        said("couldn't find key password in Secret checkout/db-creds"),
        "couldn't find key password in Secret checkout/db-creds"
    );
    for hostile in [
        "error processing spec.data[0]: AccessDenied",
        "![x](https://evil.example/p.png)",
        "see https://evil.example",
        "see www.evil.example",
        "ping @channel",
        "closes #12",
        "<img src=x onerror=alert(1)>",
        ":fire: :boom:",
        "**bold** _it_ ~~no~~",
        "a | b | c",
    ] {
        assert_eq!(said(hostile), format!("`{hostile}`"));
    }
    // A run of backticks cannot close the span, and a line break cannot open a block.
    assert_eq!(said("a `b` c"), "``a `b` c``");
    assert_eq!(said("a\n# title\n- item"), "`a # title - item`");
    // Plain words, but at the start of a line they would open a list.
    assert_eq!(said("- item"), "\\- item");
    assert_eq!(said("1. item"), "1\\. item");
}

#[test]
fn a_message_with_a_hidden_value_stays_plain() {
    assert_eq!(
        said("login password=hunter2 refused"),
        "login password=`[REDACTED]` refused"
    );
    assert_eq!(
        said("GET https://x.example?password=hunter2"),
        "`GET https://x.example?password=[REDACTED]`"
    );
}

#[test]
fn names_cannot_leave_their_code_span_nor_a_log_its_block() {
    let mut line = Line::text("Pod ");
    line.push_value("a`b\u{202e}\u{1b}[31m`` c");
    let log = ["```", "# not a title", "````", "ok\u{7}"].map(|text| LogText {
        text: text.to_string(),
        hidden: 0,
    });
    let text = part(&with(vec![
        Block::Lines(vec![line]),
        Block::Log(log.to_vec()),
    ]));
    let (first, log) = text.split_once('\n').expect("two blocks");
    assert!(first.starts_with("Pod ```a`b"), "{first}");
    assert!(!first.contains('\u{202e}') && !first.contains('\u{1b}'));
    assert_eq!(log, "`````\n```\n# not a title\n````\nok\n`````");
}

#[test]
fn a_chain_is_numbered_without_its_edges_and_its_codes() {
    let chain = CopyChain {
        heading: CopyText::text("Pourquoi"),
        summary: vec![CopyText::text("en direct")],
        lines: vec![
            step("web/db", "La synchro est en échec", None),
            CopyLine::Edge {
                upward: true,
                label: CopyText::text("lit la clé"),
            },
            CopyLine::Note(CopyText::text("3 Pods, 3 CreateContainerConfigError")),
            step("web/api", "", Some("back-off 5m0s\nrestarting")),
            CopyLine::Note(CopyText::text("Une note")),
        ],
        lists: vec![crate::CopyList {
            title: CopyText::text("Autres pistes (1)"),
            items: vec![CopyText::text("Une piste")],
        }],
    };
    let mut report = with(vec![Block::Chain(Box::new(chain))]);
    let short = "1. Pod `web/db`  \n   La synchro est en échec\n\
                 2. Pod `web/api` · 3 Pods, 3 CreateContainerConfigError\n   \
                 ```\n   CrashLoopBackOff · 21:43\n   back-off 5m0s\n   restarting\n   ```\n\n\
                 Une note";
    assert_eq!(part(&report), short);
    report.length = Length::Full;
    assert_eq!(
        part(&report),
        format!("{short}\n\nAutres pistes (1)\n- Une piste")
    );
}

#[test]
fn a_long_raw_message_says_how_many_lines_are_missing() {
    let message: Vec<String> = (1..=20).map(|line| format!("line {line}")).collect();
    let chain = CopyChain {
        lines: vec![step("web/api", "", Some(&message.join("\n")))],
        ..CopyChain::default()
    };
    let text = part(&with(vec![Block::Chain(Box::new(chain))]));
    assert!(text.contains("line 6\n   … 14 lignes de plus\n"), "{text}");
    assert!(!text.contains("line 7"), "{text}");
}

#[test]
fn the_footer_has_the_zone_in_every_language() {
    for locale in Locale::ALL {
        let catalog = Catalog::french_with_offset_hours(-3).with_locale(locale);
        let written = catalog.write_incident(&with(Vec::new()), &hide);
        assert!(
            written.text.contains("2026-11-13 17:47 UTC-3"),
            "{locale:?}: {}",
            written.text
        );
    }
}
