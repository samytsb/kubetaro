use kd_api::application_set::Generator;
use kd_catalog::Locale;

use super::*;
use crate::fixture::NOW;
use crate::fixture::application_set::{by_steps, failing, made};

fn plain(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn sentence(depth: &ApplicationSetDepth) -> Said {
    let said = said(&Catalog::french_utc(), NOW, depth).expect("a sentence");
    Said {
        lede: plain(&said.lede),
        sub: said.sub.as_deref().map(plain),
        raw: said.raw,
    }
}

/// What a row is, in a word.
fn word(item: &Item<'_>) -> String {
    match item {
        Item::Stage(step) => format!("step {step}"),
        Item::NoStage => "no step".to_string(),
        Item::Made(application) => application.name.clone(),
    }
}

#[test]
fn a_generator_that_fails_says_what_stays() {
    let said = sentence(&failing());
    assert_eq!(
        said.lede,
        "Argo CD n'arrive pas à lire le générateur git : rien n'est créé ni mis à jour depuis 41m."
    );
    assert_eq!(
        said.sub.as_deref(),
        Some(
            "4 Applications déjà créées restent comme elles étaient. Une nouvelle n'apparaîtra \
             qu'une fois l'erreur corrigée."
        )
    );
    assert_eq!(
        said.raw.as_deref(),
        Some(
            "ApplicationGenerationFromParamsError: error generating params from git: failed to \
             list refs for https://git.example.com/platform/tenants.git: authentication required"
        )
    );
}

#[test]
fn two_generators_name_none() {
    let mut depth = failing();
    depth.generators.push(Generator {
        kind: "clusters".to_string(),
        ..Generator::default()
    });
    assert!(sentence(&depth).lede.contains("un des générateurs"));
    // A matrix and its two parts are one generator.
    depth.generators[0].kind = "matrix".to_string();
    depth.generators[1].nested = true;
    assert!(sentence(&depth).lede.contains("le générateur matrix"));
}

#[test]
fn nothing_was_made_only_when_argo_cd_says_it() {
    let mut depth = ApplicationSetDepth {
        applications: Vec::new(),
        ..failing()
    };
    assert_eq!(
        sentence(&depth).sub.as_deref(),
        Some("Aucune Application n'a encore été créée.")
    );
    // An Argo CD before 2.12 does not list them.
    depth.listed = false;
    assert_eq!(sentence(&depth).sub, None);
}

#[test]
fn every_reason_has_its_sentence_in_every_language() {
    for locale in Locale::ALL {
        let catalog = Catalog::french_utc().with_locale(locale);
        for why in [
            SetWhy::Generator,
            SetWhy::Template,
            SetWhy::Invalid,
            SetWhy::Write,
            SetWhy::Error,
            SetWhy::Empty,
            SetWhy::NotSeen,
            SetWhy::Waiting,
        ] {
            for since in [Some(NOW - 60_000), None] {
                let depth = ApplicationSetDepth {
                    why: Some(why),
                    since,
                    ..by_steps()
                };
                let said = said(&catalog, NOW, &depth).expect("a sentence");
                assert_eq!(said.raw.is_some(), why.fails(), "{why:?}");
                for text in [Some(&said.lede), said.sub.as_ref()].into_iter().flatten() {
                    assert!(
                        !text.contains(['{', '}'])
                            && !text.contains("  ")
                            && !text.contains("set."),
                        "{locale:?} {why:?}: {text:?}"
                    );
                }
            }
        }
    }
    let fine = ApplicationSetDepth {
        why: None,
        ..by_steps()
    };
    assert_eq!(said(&Catalog::french_utc(), NOW, &fine), None);
}

#[test]
fn the_applications_are_by_step_only_when_argo_cd_wrote_the_steps() {
    let depth = by_steps();
    let words: Vec<String> = items(&depth).iter().map(word).collect();
    assert_eq!(
        words,
        [
            "step 1",
            "tenant-nova",
            "tenant-atlas",
            "step 2",
            "tenant-boreal",
            "tenant-cassis",
            "no step",
            "tenant-dune"
        ]
    );
    // The steps are written, and nothing says that Argo CD follows them.
    let mut off = by_steps();
    for application in &mut off.applications {
        application.step = None;
        application.state = None;
    }
    assert_eq!(items(&off).len(), off.applications.len());
    // A step the spec does not have any more loses nobody.
    let mut old = by_steps();
    old.applications[0].step = Some(7);
    let made = items(&old)
        .iter()
        .filter(|item| matches!(item, Item::Made(_)))
        .count();
    assert_eq!(made, old.applications.len());
}

#[test]
fn a_step_waits_for_the_names_that_are_not_healthy() {
    let depth = by_steps();
    assert_eq!(waits(&depth), Some((2, 1, vec!["tenant-nova".to_string()])));
    let mut done = by_steps();
    for application in &mut done.applications {
        application.state = Some(StepState::Healthy);
    }
    assert_eq!(waits(&done), None);
    assert_eq!(waits(&failing()), None);
}

#[test]
fn a_long_list_of_names_is_counted() {
    let names: Vec<String> = ["a", "b", "c", "d", "e"].map(str::to_string).to_vec();
    let more = |left: usize| format!("et {left} autres");
    assert_eq!(few(&names, more), "a, b, c et 2 autres");
    assert_eq!(few(&names[..2], more), "a, b");
    assert_eq!(made("a", "Synced", "Healthy").name, "a");
}
