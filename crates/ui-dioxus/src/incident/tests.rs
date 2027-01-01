use std::collections::HashMap;

use kd_api::incident::{IncidentLine, IncidentLog};
use kd_api::usage::{Amount, Usage, UsagePoint};
use kd_api::usage_history::UsageHistory;
use kd_api::{Code, Params};
use kd_shell::testkit::with_text_everywhere;

use super::*;
use crate::fixture::incident::{
    ago, crash, crash_pod, denied, incident_ui, incident_view, subject,
};
use crate::fixture::usage_history::prometheus;
use crate::fixture::{ESO_NOW, issue_list, lone_issue, unsure_issue, workload_issue};
use crate::usage_history::HistoryData;

fn french() -> Catalog {
    Catalog::french_utc()
}

/// The text of `report`, with plain spaces.
fn text(report: &IncidentUi) -> String {
    write(&french(), report)
        .written
        .text
        .replace(['\u{a0}', '\u{202f}'], " ")
}

fn part(report: &IncidentUi, id: &str) -> Shown {
    let page = write(&french(), report);
    let part = page.parts.into_iter().find(|part| part.id == id);
    part.expect("a part of the list")
}

/// `report` with only the part `id`.
fn only(report: &IncidentUi, id: &str) -> IncidentUi {
    let others = parts::PARTS.iter().map(|part| part.id);
    IncidentUi {
        without: others.filter(|other| *other != id).collect(),
        ..report.clone()
    }
}

/// `report` as it is when the dialog opens: nothing answered yet.
fn just_opened(report: &IncidentUi) -> IncidentUi {
    IncidentUi {
        facts: None,
        changes: None,
        readings: None,
        ..report.clone()
    }
}

fn with_facts(report: &IncidentUi, change: impl FnOnce(&mut IncidentFacts)) -> IncidentUi {
    let mut facts = (**report.facts.as_ref().expect("the facts")).clone();
    change(&mut facts);
    IncidentUi {
        facts: Some(Arc::new(facts)),
        ..report.clone()
    }
}

fn with_subject(report: &IncidentUi, change: impl FnOnce(&mut Subject)) -> IncidentUi {
    let mut subject = (*report.subject).clone();
    change(&mut subject);
    IncidentUi {
        subject: Arc::new(subject),
        ..report.clone()
    }
}

fn with_readings(report: &IncidentUi, change: impl FnOnce(&mut Readings)) -> IncidentUi {
    let mut readings = (**report.readings.as_ref().expect("the readings")).clone();
    change(&mut readings);
    IncidentUi {
        readings: Some(Arc::new(readings)),
        ..report.clone()
    }
}

// ---------------------------------------------------------------- the whole text

#[test]
fn a_container_that_crashes_is_told_from_its_cause_to_what_was_not_seen() {
    let mut report = crash(&french());
    report.notes = "Retour à la 2.3.9 lancé à 21:45.\nÉquipe paiement prévenue.".to_string();
    let text = text(&report);
    let (before, rest) = text.split_once("```\n21:42:").expect("the log");
    let (log, after) = rest.split_once("```\n").expect("its end");
    assert_eq!(
        before,
        "## checkout-api redémarre en boucle\n\n\
         Retour à la 2.3.9 lancé à 21:45.\nÉquipe paiement prévenue.\n\n\
         **En cours** · Critique · depuis 2026-11-13 18:59 · 2h 48m  \n\
         Contexte `kind-kwok-bench` · namespace `checkout` · heures en UTC\n\n\
         - Cause racine : Deployment `checkout/checkout-api`\n\
         - Concernés : 4 objets · 4 Pods redémarrent en boucle\n\
         - Conteneur `api` : 36 redémarrages, dernier arrêt OOMKilled (code 137) à 21:43\n\n\
         ### Pourquoi\n\
         1. Deployment `checkout/checkout-api` · Cause racine · CrashLoopBackOff\n   \
            ```\n   CrashLoopBackOff · 21:43\n   back-off 5m0s restarting failed container=api\n   \
            ```\n\n\
         ### Ce qui a changé juste avant\n\
         - 18:57 · checkout-api passe à la version 12, image `2.4.0`, avant `2.3.9`\n\
         - 18:56 · checkout synchronisée, révision `4f1c2a4d0b7e`, automatique\n\n\
         ### Événements\n\
         - 21:43 · BackOff ×148 · Pod `checkout-api-5b7d9f-k2x9p` et 3 autres : \
           Back-off restarting failed container api\n\
         - 21:43 · Unhealthy ×12 · Pod `checkout-api-5b7d9f-m8q4t` : \
           Readiness probe failed: connection refused\n\n\
         ### Logs\n\
         `api` dans `checkout-api-5b7d9f-k2x9p`, exécution précédente, \
         20 dernières lignes sur 40 lues\n"
    );
    assert_eq!(log.lines().count(), 20);
    assert!(log.contains("connecting again to postgres://[REDACTED]db:5432/shop\n"));
    assert!(log.ends_with("21:42:59 ERROR cannot allocate 16 MiB\n"));
    assert_eq!(
        after,
        "\n### CPU et mémoire\n\
         Pod `checkout-api-5b7d9f-k2x9p`\n\
         - Mémoire : 188 Mi à 18:57, 511 Mi à 19:03 (au plus haut), 342 Mi à 21:46 \
           · limite 512 Mi\n\
         - CPU : 40m à 18:57, 910m à 19:03 (au plus haut), 380m à 21:46 · sans limite\n\n\
         ### Ce que l'app n'a pas vu\n\
         - 18:10 à 18:24 : rien n'a été vu, l'app était fermée ou sur un autre cluster\n\n\
         Rapport de Kubetaro, 2026-11-13 21:47 UTC. 1 valeur masquée : `[REDACTED]`.\n"
    );
}

#[test]
fn a_container_that_never_started_says_why_there_is_no_log() {
    let report = denied(&french());
    let text = text(&report);
    let mut last = 0;
    for piece in [
        "## AWS refuse le SecretStore aws-sm-checkout\n",
        "- Concernés : 6 objets · 3 Pods ne peuvent pas démarrer\n",
        "- Conteneur `api` : CreateContainerConfigError\n",
        "1. SecretStore `checkout/aws-sm-checkout` · Cause racine",
        "4. Pod `checkout/checkout-api-7f9c4d-x2k8q`",
        "### Ce qui a changé juste avant\nRien d'autre n'a changé de 18:06 à 19:11\n",
        "- et 2 de plus\n",
        "### Logs\nAucun : le conteneur `api` n'a pas démarré (`CreateContainerConfigError`)\n",
        "### CPU et mémoire\nRien de mesuré : le conteneur n'a pas démarré\n",
        "### Ce que l'app n'a pas vu\n\
         - Impossible de lire les Applications Argo CD : accès refusé\n\
         - Impossible de lire les Deployments\n",
    ] {
        let at = text[last..].find(piece);
        last +=
            at.unwrap_or_else(|| panic!("{piece:?} missing in {}", &text[last..])) + piece.len();
    }
    // Nothing looked like a secret: nothing was hidden, and the footer does not say so.
    assert_eq!(write(&french(), &report).written.hidden, 0);
    assert!(text.ends_with("Rapport de Kubetaro, 2026-11-13 21:47 UTC.\n"));
}

/// The summary names the cause as the pane does, then the chain follows with its tag.
#[test]
fn the_summary_names_the_cause_that_the_chain_tags() {
    let report = |issue: &Issue| {
        text(&IncidentUi::new(subject(
            &french(),
            issue,
            Vec::new(),
            Vec::new(),
        )))
    };
    let store = "SecretStore `checkout/aws-sm-checkout`";
    let sure = report(&lone_issue());
    assert!(
        sure.contains(&format!("- Cause racine : {store}\n")),
        "{sure}"
    );
    let unsure = report(&unsure_issue());
    assert!(
        unsure.contains(&format!("- Cause probable : {store}\n")),
        "{unsure}"
    );
    let own = report(&workload_issue());
    assert!(
        own.contains("- Cause racine : Deployment `checkout/checkout-api`\n"),
        "{own}"
    );
}

#[test]
fn the_full_report_gives_the_objects_and_every_line_read() {
    let mut report = crash(&french());
    report.length = Length::Full;
    let text = text(&report);
    assert!(text.contains("- Objets : `checkout/checkout-api-5b7d9f-k2x9p` et 3 de plus\n"));
    assert!(text.contains("exécution précédente, 40 lignes\n"));
    assert!(text.contains("DEBUG tariff 1 read\n"));
}

#[test]
fn a_report_stays_in_the_language_it_opened_in() {
    let report = crash(&french());
    let english = french().with_locale(Locale::En);
    assert_eq!(write(&english, &report), write(&french(), &report));
}

#[test]
fn a_problem_that_is_over_has_its_end_and_how_long_it_lasted() {
    let report = with_subject(&crash(&french()), |subject| {
        subject.ended = Some(ago(20));
    });
    let text = text(&report);
    assert!(
        text.contains("**Résolu** · Critique · de 2026-11-13 18:59 à 2026-11-13 21:27 · 2h 28m"),
        "{text}"
    );
    assert!(!text.contains("En cours"));
}

#[test]
fn an_object_that_fails_without_a_problem_of_its_own_has_its_state() {
    let catalog = french();
    let kind_name = |kind: Kind| kind.as_str().to_string();
    let around = Around {
        catalog: &catalog,
        now: ESO_NOW,
        context: None,
        issues: None,
        kind_name: &kind_name,
    };
    let focus = ChangeFocus {
        object: crash_pod(),
        at: ESO_NOW,
    };
    let state = Some("ErrImagePull".to_string());
    let subject = Subject::of_object(&around, &crash_pod(), state, focus, None);
    let report = IncidentUi::new(subject);
    let text = text(&report);
    assert!(
        text.contains("**En cours**  \nnamespace `checkout` · heures en UTC\n"),
        "{text}"
    );
    assert!(text.contains("- Pod `checkout/checkout-api-5b7d9f-k2x9p`\n- État : `ErrImagePull`\n"));
    assert!(text.contains("### Pourquoi\nLa chaîne des causes n'a pas été lue\n"));
    assert!(!text.contains("Contexte"));
}

// ---------------------------------------------------------------- its parts

#[test]
fn each_part_can_be_taken_out_alone_and_all_of_them() {
    let report = crash(&french());
    let whole = write(&french(), &report);
    assert_eq!(
        whole.parts.iter().map(|part| part.id).collect::<Vec<_>>(),
        [
            "summary", "why", "changes", "events", "logs", "usage", "unseen"
        ]
    );
    for part in parts::PARTS {
        let mut ui = incident_ui(report.clone());
        toggle(&mut ui, part.id);
        let without = ui.incident.clone().expect("the dialog");
        let page = write(&french(), &without);
        let shown = page.parts.iter().find(|shown| shown.id == part.id);
        assert!(!shown.expect("its box stays").on);
        let alone = write(&french(), &only(&report, part.id)).written.text;
        let body = alone.lines().nth(3).expect("what it says");
        let says = |text: &str| text.lines().any(|line| line == body);
        assert!(says(&whole.written.text), "{}: {body}", part.id);
        assert!(!says(&page.written.text), "{}: {body}", part.id);
        toggle(&mut ui, part.id);
        assert_eq!(*ui.incident.expect("the dialog"), report);
    }
    let none = IncidentUi {
        without: parts::PARTS.iter().map(|part| part.id).collect(),
        ..report
    };
    assert_eq!(
        text(&none),
        "## checkout-api redémarre en boucle\n\n\
         Rapport de Kubetaro, 2026-11-13 21:47 UTC.\n"
    );
}

#[test]
fn a_part_that_is_not_there_yet_says_so() {
    let report = with_subject(&just_opened(&crash(&french())), |subject| {
        subject.chain = None;
    });
    for (id, line, said) in [
        ("why", "non lus", "La chaîne des causes n'a pas été lue"),
        (
            "changes",
            "lecture en cours…",
            "Les changements n'étaient pas encore lus",
        ),
        (
            "events",
            "lecture en cours…",
            "Les événements n'étaient pas encore lus",
        ),
        (
            "logs",
            "lecture en cours…",
            "Les logs n'étaient pas encore lus",
        ),
        (
            "usage",
            "lecture en cours…",
            "Les mesures n'étaient pas encore là",
        ),
    ] {
        let part = part(&report, id);
        assert_eq!((part.line.as_str(), part.missing), (line, true), "{id}");
        assert!(text(&only(&report, id)).contains(said), "{id}");
    }
    // The summary holds what is known already.
    assert!(!part(&report, "summary").missing);
}

#[test]
fn a_log_that_cannot_be_read_says_why() {
    let report = crash(&french());
    let logs = |log: IncidentLog| {
        let report = with_facts(&report, |facts| facts.log = log);
        (part(&report, "logs"), text(&only(&report, "logs")))
    };
    let (refused, said) = logs(IncidentLog::Failed {
        code: Code::RbacForbidden,
        params: Params::new(),
    });
    assert!(refused.missing);
    assert!(
        said.contains("### Logs\nN'ont pas pu être lus : "),
        "{said}"
    );
    let (empty, said) = logs(IncidentLog::Read {
        previous: false,
        lines: Vec::new(),
        more: false,
    });
    assert!(!empty.missing);
    assert!(said.contains("Le conteneur `api` n'a rien écrit"));
    let nothing = with_facts(&report, |facts| {
        facts.container = None;
        facts.log = IncidentLog::NoContainer;
    });
    assert!(text(&nothing).contains("Aucun : aucun conteneur de ce problème n'est en échec"));
    assert!(text(&nothing).contains("Rien à mesurer : aucun conteneur"));
}

#[test]
fn a_problem_without_a_warning_says_so() {
    let report = with_facts(&crash(&french()), |facts| facts.events.clear());
    assert_eq!(part(&report, "events").line, "aucun");
    assert!(text(&report).contains("Le cluster n'a gardé aucun avertissement sur ces objets"));

    // Refused, or not read: the reader must not take it for a cluster without a warning.
    let refused = with_facts(&report, |facts| facts.events_refused = true);
    let failed = with_facts(&report, |facts| facts.events_failed = true);
    for (report, denied) in [(refused, true), (failed, false)] {
        assert!(part(&report, "events").missing);
        let said = text(&report);
        assert!(said.contains("Impossible de lire les Events"), "{said}");
        assert_eq!(said.contains("accès refusé"), denied, "{said}");
        assert!(!said.contains("aucun avertissement"), "{said}");
    }
}

#[test]
fn a_log_line_of_another_day_has_its_date() {
    let report = with_facts(&crash(&french()), |facts| {
        facts.log = IncidentLog::Read {
            previous: true,
            lines: vec![IncidentLine {
                at: Some(ago(24 * 60)),
                text: "stopped".to_string(),
                hidden: 0,
            }],
            more: false,
        };
    });
    assert!(
        text(&report).contains("```\n12/11 21:47:00 stopped\n```"),
        "{}",
        text(&report)
    );
}

#[test]
fn a_usage_that_was_not_measured_says_why() {
    let report = crash(&french());
    let said = |state: UsageState, failed: Option<(Code, Params)>| {
        let report = with_readings(&report, |readings| {
            readings.points.clear();
            readings.state = state;
            readings.failed = failed;
        });
        assert!(part(&report, "usage").missing);
        text(&only(&report, "usage"))
    };
    assert!(said(UsageState::Ready, None).contains("Rien n'a été mesuré pour ce Pod"));
    let not_served = said(UsageState::NotServed, None);
    let forbidden = said(UsageState::Forbidden, None);
    assert!(not_served != forbidden && !not_served.contains("Rien n'a été mesuré"));
    assert!(
        !said(
            UsageState::Ready,
            Some((Code::RbacForbidden, Params::new()))
        )
        .contains("Rien")
    );
    // One reading is one figure, and what came before it is not known.
    let one = with_readings(&report, |readings| {
        readings.points.drain(..readings.points.len() - 1);
    });
    let one = text(&only(&one, "usage"));
    assert!(
        one.contains("Pod `checkout-api-5b7d9f-k2x9p` · Mesuré depuis 21:46"),
        "{one}"
    );
    assert!(
        one.contains("- Mémoire : 342 Mi à 21:46 · limite 512 Mi"),
        "{one}"
    );
}

// ---------------------------------------------------------------- what may not get in

/// The two reports, with `text` in everything the cluster can write.
fn hostile(text: &str) -> [IncidentUi; 2] {
    let catalog = french();
    [
        (crash(&catalog), "checkout-api"),
        (denied(&catalog), "aws-sm-checkout"),
    ]
    .map(|(report, name)| {
        let issue = with_text_everywhere(&crate::fixture::incident::problem(name), text);
        let mut subject =
            crate::fixture::incident::subject(&catalog, &issue, Vec::new(), Vec::new());
        subject.context = subject.context.map(|context| format!("{context}{text}"));
        IncidentUi {
            subject: Arc::new(subject),
            facts: report
                .facts
                .map(|facts| Arc::new(with_text_everywhere(&*facts, text))),
            changes: report
                .changes
                .map(|list| Arc::new(with_text_everywhere(&*list, text))),
            readings: report.readings.map(|readings| {
                let pod = with_text_everywhere(&readings.pod, text);
                Arc::new(Readings {
                    pod,
                    ..(*readings).clone()
                })
            }),
            ..report
        }
    })
}

/// No part can carry a value that looks like a secret, whatever text of the cluster holds it.
/// A part added to the list is checked with the others.
#[test]
fn no_part_can_carry_what_looks_like_a_secret() {
    for secret in [
        " password=hunter2hunter2",
        " Authorization: Bearer hunter2hunter2hunter2hunter2",
        " postgres://app:hunter2hunter2@db:5432/shop",
    ] {
        let [crash, denied] = hostile(secret);
        for report in [&crash, &denied] {
            for length in [Length::Short, Length::Full] {
                let mut report = report.clone();
                report.length = length;
                let whole = write(&french(), &report);
                assert!(
                    !whole.written.text.contains("hunter2"),
                    "{}",
                    whole.written.text
                );
                let title = write(&french(), &only(&report, "")).written.hidden;
                for part in parts::PARTS {
                    let alone = write(&french(), &only(&report, part.id)).written;
                    assert!(
                        !alone.text.contains("hunter2"),
                        "{}: {}",
                        part.id,
                        alone.text
                    );
                    // It was there to hide: `unseen` is the only part without a text of the
                    // cluster, `usage` has none when nothing was measured.
                    let without = part.id == "unseen"
                        || (part.id == "usage" && report.readings.is_none())
                        || (part.id == "changes" && report.readings.is_none());
                    assert_eq!(
                        alone.hidden > title,
                        !without,
                        "{}: {}",
                        part.id,
                        alone.text
                    );
                }
            }
        }
    }
}

/// The lines of `text` outside its fenced blocks.
fn outside_the_blocks(text: &str) -> Vec<&str> {
    let mut fence: Option<usize> = None;
    let mut outside = Vec::new();
    for line in text.lines() {
        let ticks = line.trim_start().chars().take_while(|c| *c == '`').count();
        match fence {
            Some(open) if ticks >= open && line.trim().chars().all(|c| c == '`') => fence = None,
            Some(_) => {}
            // With other backticks after it, it is a code span.
            None if ticks >= 3 && line.trim_start().chars().skip(ticks).all(|c| c != '`') => {
                fence = Some(ticks);
            }
            None => outside.push(line),
        }
    }
    assert_eq!(fence, None, "a block is still open in {text}");
    outside
}

/// The text of `line` outside its code spans, without its escaped characters.
fn outside_the_code(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        out.push_str(&rest[..start]);
        let ticks = rest[start..].chars().take_while(|c| *c == '`').count();
        let after = &rest[start + ticks..];
        match after.find(&"`".repeat(ticks)) {
            Some(end) => rest = &after[end + ticks..],
            None => {
                out.push_str(&rest[start..start + ticks]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let mut bare = String::new();
    let mut chars = out.chars();
    while let Some(char) = chars.next() {
        if char == '\\' {
            chars.next();
        } else {
            bare.push(char);
        }
    }
    bare
}

/// A name or a message of the cluster stays a name or a message: it adds no title, closes no
/// block, makes no link, no image and no HTML, and turns no text around.
#[test]
fn no_text_of_the_cluster_changes_the_markdown() {
    let text = "`x\n# Faux titre\n```\n<img src=x>\u{202e} [ici](http://evil.example) ![i](y)";
    for report in hostile(text) {
        for length in [Length::Short, Length::Full] {
            let mut report = report.clone();
            report.length = length;
            let written = write(&french(), &report).written.text;
            assert!(!written.contains('\u{202e}'), "{written}");
            let lines = outside_the_blocks(&written);
            let titles: Vec<&str> = lines
                .iter()
                .copied()
                .filter(|line| line.trim_start().starts_with('#'))
                .collect();
            assert!(titles[0].starts_with("## "), "{titles:?}");
            assert_eq!(
                titles[1..],
                [
                    "### Pourquoi",
                    "### Ce qui a changé juste avant",
                    "### Événements",
                    "### Logs",
                    "### CPU et mémoire",
                    "### Ce que l'app n'a pas vu",
                ][..titles.len() - 1]
            );
            for line in lines {
                let bare = outside_the_code(line);
                for mark in ["](", "<img"] {
                    assert!(!bare.contains(mark), "{mark} in {line}\n\n{written}");
                }
            }
        }
    }
}

#[test]
fn the_address_of_the_server_is_hidden_wherever_the_cluster_wrote_it() {
    let report = with_facts(&crash(&french()), |facts| {
        facts.events[0].message = Some(
            "Get \"https://api.prod.example.internal:6443/api\": dial api.prod.example.internal: \
             no route"
                .to_string(),
        );
    });
    let served = |server: &str| {
        with_subject(&report, |subject| {
            subject.server = Some(server.to_string());
        })
    };
    let hidden = served("api.prod.example.internal:6443");
    let page = write(&french(), &only(&hidden, "events")).written;
    assert!(!page.text.contains("example.internal"), "{}", page.text);
    assert_eq!(page.hidden, 2);
    // Its own address in a container is not the one of the server.
    let here = "127.0.0.1:6443";
    assert_eq!(addresses(here), [here]);
    assert_eq!(addresses("[::1]:6443"), ["[::1]:6443"]);
    assert_eq!(
        addresses("34.76.12.8:443"),
        ["34.76.12.8:443", "34.76.12.8"]
    );
    assert!(addresses("").is_empty());
}

/// The address of the server inside a longer one is another address.
#[test]
fn only_the_address_of_the_server_is_hidden() {
    for (server, text, shown, count) in [
        (
            "10.0.0.1:6443",
            "10.0.0.15 and 110.0.0.1 wait for 10.0.0.1, 10.0.0.1:6443 or 10.0.0.1:64430.",
            "10.0.0.15 and 110.0.0.1 wait for [REDACTED], [REDACTED] or [REDACTED]:64430.",
            3,
        ),
        (
            "prod:6443",
            "production, preprod: no route to prod. admin.prod-eu",
            "production, preprod: no route to [REDACTED]. admin.[REDACTED]-eu",
            2,
        ),
        // What stands before it is the end of an escape, not of a name.
        (
            "10.0.0.1:6443",
            r"failed\n10.0.0.1 https%3A%2F%2F10.0.0.1%3A6443",
            r"failed\n[REDACTED] https%3A%2F%2F[REDACTED]%3A6443",
            2,
        ),
        (
            "10.0.0.1:6443",
            r"\u003c10.0.0.1\u003e \x2610.0.0.1 \u001b[31m10.0.0.1 [1;31m10.0.0.1 %252F10.0.0.1",
            r"\u003c[REDACTED]\u003e \x26[REDACTED] \u001b[31m[REDACTED] [1;31m[REDACTED] %252F[REDACTED]",
            5,
        ),
        // A name after an escape, or in a list, is still another one.
        (
            "10.0.0.1:6443",
            r"\n110.0.0.1 %2F110.0.0.1 [110.0.0.1]",
            r"\n110.0.0.1 %2F110.0.0.1 [110.0.0.1]",
            0,
        ),
        // A name that starts inside one that is skipped.
        ("prod-prod:6443", "xprod-prod-prod", "xprod-[REDACTED]", 1),
    ] {
        let hidden = hide(text, Some(server));
        assert_eq!(hidden, (shown.to_string(), count));
        assert_eq!(hide(&hidden.0, Some(server)).1, 0, "nothing more to hide");
    }
}

#[test]
fn the_account_in_the_name_of_a_context_stays_out() {
    assert_eq!(
        without_account("shop/api-prod-example:6443/samy"),
        "shop/api-prod-example:6443"
    );
    for name in [
        "prod-eu-west",
        "arn:aws:eks:eu-west-1:1234:cluster/prod",
        "a/b/c",
        "",
    ] {
        assert_eq!(without_account(name), name);
    }
}

// ---------------------------------------------------------------- what it waits for

fn ask_of(report: &IncidentUi) -> (Command, Option<(u64, u64)>) {
    due(None, 7, Some(report)).expect("a new report asks")
}

#[test]
fn a_report_asks_once_and_says_when_it_closes() {
    let report = just_opened(&crash(&french()));
    let (command, sent) = ask_of(&report);
    let Command::Incident {
        request:
            IncidentRequest::Ask {
                id,
                objects,
                since,
                until,
            },
    } = command
    else {
        panic!("another command");
    };
    assert_eq!((id, since, until), (report.id, Some(ago(168)), None));
    assert_eq!(objects[0].key, report.subject.cause.key);
    assert_eq!(objects[0].kind, "Deployment");
    assert_eq!(objects[1].key, crash_pod());
    assert_eq!(sent, Some((7, report.id)));
    assert!(due(sent, 7, Some(&report)).is_none(), "once");
    assert!(due(sent, 8, Some(&report)).is_some(), "another host");
    let (command, sent) = due(sent, 7, None).expect("closed");
    let leave = IncidentRequest::Leave;
    assert_eq!(
        (command, sent),
        (Command::Incident { request: leave }, None)
    );
    assert!(due(None, 7, None).is_none());
}

/// The report open in a window, and what its host answered.
fn followed_with(report: &IncidentUi, data: &HostData) -> Option<IncidentUi> {
    followed(
        &incident_ui(report.clone()),
        data,
        &UsageSnapshot::default(),
    )
}

#[test]
fn a_report_takes_each_answer_once_then_stays_as_it_is() {
    let whole = crash(&french());
    let report = just_opened(&whole);
    let mut ui = incident_ui(report.clone());
    let wanted = changes_wanted(&ui).expect("the changes are asked for");
    assert_eq!(wanted.focus.as_ref(), Some(&report.subject.focus));
    let mut data = incident_view().data;
    assert_eq!(followed_with(&report, &data), None);

    // The answer to another report, and the changes of another question.
    let mut facts = (**whole.facts.as_ref().expect("the facts")).clone();
    facts.id += 1;
    data.incident = Some(Box::new(facts.clone()));
    data.changes = Some(Box::new(
        (**whole.changes.as_ref().expect("a list")).clone(),
    ));
    assert_eq!(followed_with(&report, &data), None);

    facts.id = report.id;
    data.incident = Some(Box::new(facts.clone()));
    data.changes_sent = Some((7, wanted));
    let next = followed_with(&report, &data).expect("both");
    assert_eq!((&next.facts, &next.changes), (&whole.facts, &whole.changes));
    assert_eq!(
        next.readings.as_ref().map(|readings| &readings.pod),
        Some(&crash_pod())
    );
    ui.incident = Some(Box::new(next.clone()));
    assert_eq!(changes_wanted(&ui), None, "the question is let go");
    assert_eq!(followed_with(&next, &data), None);

    // What changes after that is not of this report; the log that arrives is.
    if let Some(list) = &mut data.changes {
        list.lines.clear();
    }
    assert_eq!(followed_with(&next, &data), None);
    facts.log = IncidentLog::Failed {
        code: Code::RbacForbidden,
        params: Params::new(),
    };
    data.incident = Some(Box::new(facts));
    let last = followed_with(&next, &data).expect("the log");
    assert!(part(&last, "logs").missing);
    assert_eq!(last.changes, whole.changes);
}

#[test]
fn the_usage_is_the_one_the_app_read_then_the_one_of_prometheus() {
    let whole = crash(&french());
    let report = just_opened(&whole);
    let mut data = incident_view().data;
    data.incident = whole.facts.as_deref().cloned().map(Box::new);
    if let Some(facts) = &mut data.incident {
        facts.id = report.id;
    }
    let reading = |minutes: i64, memory_mib: u32| UsagePoint {
        at: ago(minutes),
        used: Amount {
            cpu_milli: 100,
            memory_mib,
        },
    };
    let held = Usage {
        meters: Meters::default(),
        points: [reading(30, 300), reading(1, 342)].into(),
        containers: Vec::new(),
        pods: 0,
    };
    let usage = UsageSnapshot {
        pods: HashMap::from([(crash_pod(), Arc::new(held))]),
        pods_state: UsageState::Ready,
        every: 30_000,
        ..UsageSnapshot::default()
    };
    // Without a Prometheus, nothing more is asked for.
    let mut ui = incident_ui(report.clone());
    let next = followed(&ui, &data, &usage).expect("the readings");
    let readings = next.readings.as_deref().expect("the readings");
    assert_eq!((readings.points.len(), &readings.asked), (2, &None));

    // With one, it is asked for the shortest period that holds the start.
    ui.prometheus = Some(prometheus());
    let next = followed(&ui, &data, &usage).expect("the readings");
    ui.incident = Some(Box::new(next.clone()));
    let asked = usage_wanted(&ui).expect("a question");
    assert_eq!(
        (&asked.key, asked.range),
        (&crash_pod(), OverviewRange::Day)
    );
    assert_eq!(followed(&ui, &data, &usage), None, "it waits");

    let point = |minutes: i64, memory: u32| HistoryPoint {
        at: ago(minutes),
        cpu_milli: Some(100),
        memory_mib: Some(memory),
    };
    data.usage_history = Some(HistoryData {
        key: crash_pod(),
        range: OverviewRange::Day,
        read: Some(UsageHistory {
            // Hours before: not of this problem.
            points: vec![point(600, 90), point(170, 188), point(164, 511)],
            step: 60_000,
            containers_only: false,
            volume: Vec::new(),
        }),
        failed: None,
    });
    let next = followed(&ui, &data, &usage).expect("the past");
    let readings = next.readings.as_deref().expect("the readings");
    assert_eq!(readings.asked, None);
    let memory: Vec<_> = readings
        .points
        .iter()
        .filter_map(|point| point.memory_mib)
        .collect();
    assert_eq!(memory, [188, 511, 300, 342]);
    ui.incident = Some(Box::new(next));
    assert_eq!(usage_wanted(&ui), None);
}

#[test]
fn an_object_is_of_the_problem_it_causes_before_the_one_it_is_touched_by() {
    let mut list = issue_list();
    let cause = list.open[1].cause.key.clone();
    list.open[0].affected.sample = vec![cause.clone(), crash_pod()];
    assert_eq!(
        issue_about(Some(&list), &cause).map(|issue| &issue.id),
        Some(&list.open[1].id)
    );
    assert_eq!(
        issue_about(Some(&list), &crash_pod()).map(|issue| &issue.id),
        Some(&list.open[0].id)
    );
    let other = ObjectKey::namespaced(Kind::Pod, "web", "calm");
    assert!(issue_about(Some(&list), &other).is_none());
    assert!(issue_about(None, &other).is_none());
}

#[test]
fn the_file_is_named_after_the_object_and_the_time() {
    let report = crash(&french());
    assert_eq!(
        file_base(&french(), &report),
        "incident-checkout-api-20261113-214700"
    );
    let hostile = with_subject(&report, |subject| {
        subject.cause.key.name = format!("../..//{}", "x".repeat(300));
    });
    let base = file_base(&french(), &hostile);
    assert!(!base.contains('/') && base.len() < 160, "{base}");
}
