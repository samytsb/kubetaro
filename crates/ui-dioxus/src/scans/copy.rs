//! The page "Scan results" in Markdown (X8 of `docs/behaviour.md`): the tab that shows, with its
//! filters, as a list of tasks. Every name and every text of the cluster is escaped.

use kd_api::UnixMillis;
use kd_api::scans::ScansReport;
use kd_catalog::Catalog;
use kd_catalog::scans::keys;
use kd_catalog::upgrade::{markdown_code, markdown_text};

use super::{GapText, Group, ImageRow, Line, Note, ObjectRow, RuleRow, ScansUi, Words};

/// The most packages and the most objects written under a task.
const MAX_INSIDE: usize = 20;

/// The tab that shows, in Markdown. `context` is the name of the cluster. `None`: there is
/// nothing to copy.
pub fn markdown(
    catalog: &Catalog,
    report: &ScansReport,
    ui: &ScansUi,
    context: Option<&str>,
    now: UnixMillis,
) -> Option<String> {
    // What has no fix is named too, open or not.
    let ui = ScansUi {
        groups: std::iter::once(Group::NoFix)
            .chain(ui.groups.iter().copied())
            .collect(),
        ..ui.clone()
    };
    let words = Words {
        catalog,
        now,
        all: true,
    };
    let shown = words.shown(report, &ui)?.page()?;
    let title = format!(
        "# {}: {}",
        markdown_text(&catalog.text(keys::TITLE)),
        markdown_text(&catalog.text(shown.tab.key()))
    );
    let mut blocks = vec![title];
    if let (Some(context), Some(at)) = (context, report.read_at) {
        let moment = format!("{} {}", catalog.date(at, now), catalog.time(at));
        let head = catalog.text_segments(
            keys::MARKDOWN_HEAD,
            &[("context", context), ("datetime", &moment)],
        );
        let bold = |text: &str| format!("**{}**", markdown_text(text));
        let head = head.iter().map(|segment| match segment.text == context {
            true => bold(context),
            false => markdown_text(&segment.text),
        });
        blocks.push(head.collect());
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
    // The rows with something to install are tasks; the others are only named.
    let mut task = true;
    for line in &shown.lines {
        match line {
            Line::Section(title, count) => {
                flush(&mut list, &mut blocks);
                blocks.push(format!("## {} ({count})", markdown_text(title)));
            }
            Line::Image(row) if task => list.push(image(catalog, row)),
            Line::Image(row) => list.push(format!("- {}", markdown_code(&row.title))),
            Line::Rule(row) => list.push(rule(row)),
            Line::Fold(fold) => {
                flush(&mut list, &mut blocks);
                task = false;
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

fn gap(gap: &GapText) -> String {
    let command = gap.command.as_deref().map(markdown_code);
    format!(
        "- **{}** {} {}",
        markdown_text(&gap.what),
        markdown_text(&gap.why),
        command.unwrap_or_default()
    )
    .trim_end()
    .to_string()
}

fn note(note: &Note) -> String {
    let strong = match note.strong.as_str() {
        "" => String::new(),
        strong => format!("**{}** ", markdown_text(strong)),
    };
    format!("{strong}{}", markdown_text(&note.text))
}

/// `namespace/name`, as code.
fn object(object: &ObjectRow) -> String {
    match object.namespace.as_str() {
        "" => markdown_code(&object.name),
        namespace => markdown_code(&format!("{namespace}/{}", object.name)),
    }
}

/// An image with a fix: a task, with what to update.
fn image(catalog: &Catalog, row: &ImageRow) -> String {
    let mut lines = vec![format!("- [ ] {}", markdown_code(&row.title))];
    let Some(panel) = &row.panel else {
        return lines.concat();
    };
    if !panel.runs.is_empty() {
        let runs: Vec<String> = panel.runs.iter().take(MAX_INSIDE).map(object).collect();
        lines.push(format!(
            "  - {} {}{}",
            markdown_text(&catalog.text(keys::COL_RUNS)),
            runs.join(", "),
            if panel.runs.len() > MAX_INSIDE {
                "…"
            } else {
                ""
            }
        ));
    }
    let packages = panel.packages.iter().flat_map(|packages| &packages.rows);
    for package in packages.clone().take(MAX_INSIDE) {
        lines.push(format!(
            "  - {} {} → {} ({})",
            markdown_code(&package.name),
            markdown_code(&package.installed),
            markdown_code(&package.fixed),
            markdown_text(&package.flaw.id)
        ));
    }
    if packages.count() > MAX_INSIDE {
        lines.push("  - …".to_string());
    }
    lines.extend(panel.notes.iter().map(|own| format!("  - {}", note(own))));
    lines.join("\n")
}

fn rule(row: &RuleRow) -> String {
    let title = match row.title.as_str() {
        "" => String::new(),
        title => format!(" {}", markdown_text(title)),
    };
    let tag = row.tag.as_ref().map(|(tag, _)| markdown_text(tag));
    let about: Vec<String> = [
        Some(markdown_text(&row.severity)),
        Some(row.tool.clone()),
        tag,
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut lines = vec![format!(
        "- [ ] {}{title} ({})",
        markdown_code(&row.name),
        about.join(", ")
    )];
    if let Some(panel) = &row.panel {
        for own in panel.objects.iter().take(MAX_INSIDE) {
            lines.push(format!(
                "  - {} {}: {}",
                markdown_text(&own.kind),
                object(own),
                markdown_text(&own.says)
            ));
        }
        if panel.objects.len() > MAX_INSIDE || panel.more.is_some() {
            lines.push("  - …".to_string());
        }
    }
    lines.join("\n")
}
