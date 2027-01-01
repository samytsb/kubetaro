//! The page "Compliance" in Markdown (X20 of `docs/behaviour.md`): the tab that shows, with its
//! filter, as a list of tasks. Every name and every text of the cluster is escaped.

use kd_api::UnixMillis;
use kd_api::compliance::ComplianceReport;
use kd_catalog::Catalog;
use kd_catalog::compliance::keys;
use kd_catalog::upgrade::{markdown_code, markdown_text};

use super::rule::card;
use super::{CheckRow, ComplianceUi, DebtorRow, Line, PolicyRow, Reader, rule_of};
use crate::scans::ObjectRow;
use crate::scans::copy::{gap, moment};

/// The most objects written under a task.
const MAX_INSIDE: usize = 20;

/// The tab that shows, in Markdown. `context` is the name of the cluster. `None`: there is
/// nothing to copy.
pub fn markdown(
    catalog: &Catalog,
    report: &ComplianceReport,
    ui: &ComplianceUi,
    context: Option<&str>,
    now: UnixMillis,
) -> Option<String> {
    let shown = Reader::new(catalog, report, now, true).shown(ui)?.page()?;
    let title = format!(
        "# {}: {}",
        markdown_text(&catalog.text(keys::TITLE)),
        markdown_text(&catalog.text(shown.tab.key()))
    );
    let mut blocks = vec![title];
    if let (Some(context), Some(at)) = (context, report.read_at) {
        blocks.push(moment(catalog, context, (at, report.nothing_read), now));
    }
    let mut lede = vec![format!("**{}.**", markdown_text(&shown.lede))];
    lede.extend(shown.facts.iter().map(|fact| markdown_text(fact)));
    blocks.push(lede.join(" "));
    let mut list: Vec<String> = shown.gaps.iter().map(gap).collect();
    let flush = |list: &mut Vec<String>, blocks: &mut Vec<String>| {
        if !list.is_empty() {
            blocks.push(std::mem::take(list).join("\n"));
        }
    };
    for line in &shown.lines {
        match line {
            Line::Section(title, count) => {
                flush(&mut list, &mut blocks);
                blocks.push(format!("## {} ({count})", markdown_text(title)));
            }
            Line::Rule(row) => list.push(rule(catalog, report, row, now)),
            Line::Debtor(row) => list.push(debtor(row)),
            Line::Check(row) => list.push(check(row)),
            Line::Fold(fold) => {
                flush(&mut list, &mut blocks);
                blocks.push(format!(
                    "## {} ({})\n\n{}",
                    markdown_text(&fold.title),
                    fold.count,
                    markdown_text(&fold.text)
                ));
            }
            Line::Text(text) | Line::Left(text, _) => {
                flush(&mut list, &mut blocks);
                blocks.push(markdown_text(text));
            }
        }
    }
    flush(&mut list, &mut blocks);
    let limits: Vec<String> = shown
        .limits
        .iter()
        .map(|limit| markdown_text(limit))
        .collect();
    blocks.push(limits.join(" "));
    Some(blocks.join("\n\n") + "\n")
}

/// `Deployment checkout/api`: what the engine says of it.
fn object(row: &ObjectRow) -> String {
    let name = match row.namespace.as_str() {
        "" => markdown_code(&row.name),
        namespace => markdown_code(&format!("{namespace}/{}", row.name)),
    };
    format!(
        "  - {} {name}: {}",
        markdown_text(&row.kind),
        markdown_text(&row.says)
    )
}

fn objects<'a>(rows: impl Iterator<Item = &'a ObjectRow>, more: bool, lines: &mut Vec<String>) {
    let rows: Vec<&ObjectRow> = rows.collect();
    lines.extend(rows.iter().take(MAX_INSIDE).map(|row| object(row)));
    if more || rows.len() > MAX_INSIDE {
        lines.push("  - …".to_string());
    }
}

/// `name` and its title.
fn named(name: &str, title: &str) -> String {
    match title {
        "" => markdown_code(name),
        title => format!("{} {}", markdown_code(name), markdown_text(title)),
    }
}

/// A rule: a task when something breaks it.
fn rule(catalog: &Catalog, report: &ComplianceReport, row: &PolicyRow, now: UnixMillis) -> String {
    let broken = rule_of(report, &row.key).filter(|rule| rule.finding.is_broken());
    let mut about = vec![markdown_text(&row.mode.text), row.tool.clone()];
    if let Some(count) = &row.count {
        about.push(markdown_text(&format!("{} {}", count.num.text, count.unit)));
    }
    let bullet = if broken.is_some() { "- [ ]" } else { "-" };
    let name = named(&row.name, &row.title);
    let mut lines = vec![format!("{bullet} {name} ({})", about.join(", "))];
    if row.why {
        lines.push(format!("  - {}", markdown_text(&row.who)));
    }
    if let Some(rule) = broken {
        let card = card(catalog, report, rule, now);
        let rows = card.breakers.iter().map(|breaker| &breaker.row);
        objects(rows, card.more.is_some(), &mut lines);
    }
    lines.join("\n")
}

/// A workload: a task, with the rules it breaks.
fn debtor(row: &DebtorRow) -> String {
    let mut lines = vec![format!(
        "- [ ] {} {}",
        markdown_text(&row.kind),
        markdown_code(&row.name)
    )];
    for debt in row.panel.iter().flatten() {
        lines.push(format!(
            "  - {} ({}): {}",
            markdown_code(&debt.name),
            markdown_text(&debt.mode.text),
            markdown_text(&debt.says)
        ));
    }
    lines.join("\n")
}

/// A check of another tool.
fn check(row: &CheckRow) -> String {
    let mut about = vec![markdown_text(&row.severity), row.tool.clone()];
    about.extend(row.tag.as_ref().map(|(tag, _)| markdown_text(tag)));
    let name = named(&row.name, &row.title);
    let mut lines = vec![format!("- [ ] {name} ({})", about.join(", "))];
    if let Some((rows, more)) = &row.panel {
        objects(rows.iter(), more.is_some(), &mut lines);
    }
    lines.join("\n")
}
