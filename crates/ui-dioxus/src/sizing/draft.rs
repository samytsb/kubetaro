//! The values proposed for a workload, written into the YAML its editor opens on (M15).
//!
//! The YAML tab writes a manifest in one way (two spaces per level, one key per line), and
//! this only knows that way: where the text does not look like it, nothing is written and the
//! editor opens on the manifest as it is. The user reads the draft before anything is sent.

use kd_api::sizing::{WorkloadSizing, cpu_quantity, memory_quantity};

/// The values proposed for the containers of a workload.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Proposal {
    containers: Vec<(String, Vec<Value>)>,
}

/// `requests.cpu: 200m`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Value {
    section: &'static str,
    key: &'static str,
    quantity: String,
}

impl Proposal {
    /// The values proposed for `workload`.
    pub fn of(workload: &WorkloadSizing) -> Proposal {
        let containers = workload
            .containers
            .iter()
            .filter(|container| container.changes())
            .map(|container| {
                let (cpu, memory) = (&container.cpu, &container.memory);
                let values = [
                    ("requests", "cpu", cpu.new_request.map(cpu_quantity)),
                    (
                        "requests",
                        "memory",
                        memory.new_request.map(memory_quantity),
                    ),
                    ("limits", "cpu", cpu.new_limit.map(cpu_quantity)),
                    ("limits", "memory", memory.new_limit.map(memory_quantity)),
                ]
                .into_iter()
                .filter_map(|(section, key, quantity)| {
                    Some(Value {
                        section,
                        key,
                        quantity: quantity?,
                    })
                })
                .collect();
                (container.name.clone(), values)
            })
            .collect();
        Proposal { containers }
    }

    /// `yaml` with the values. A container it does not have was added to the Pods as they were
    /// made, and has no place here. `None`: nothing could be written.
    pub fn write(&self, yaml: &str) -> Option<String> {
        let mut lines: Vec<String> = yaml.split('\n').map(str::to_string).collect();
        let mut wrote = false;
        for (name, values) in &self.containers {
            for value in values {
                let Some(container) = find_container(&lines, name) else {
                    break;
                };
                write_value(&mut lines, container, value)?;
                wrote = true;
            }
        }
        wrote.then(|| lines.join("\n"))
    }
}

/// The block of a key: where its line is, and how deep its keys are.
#[derive(Debug, Clone, Copy)]
struct Block {
    line: usize,
    /// The column of the key itself.
    column: usize,
}

/// The column of the first character of `line` that is not a space; `None`: an empty line.
fn column(line: &str) -> Option<usize> {
    let text = line.trim_start_matches(' ');
    (!text.is_empty()).then(|| line.len() - text.len())
}

/// The key of `line`, its column and what follows it. The dash of a list counts as two spaces.
fn entry(line: &str) -> Option<(usize, &str, &str)> {
    let mut at = column(line)?;
    let mut text = line.get(at..)?;
    if let Some(item) = text.strip_prefix("- ") {
        at += 2;
        text = item;
    }
    let (key, rest) = text.split_once(':')?;
    Some((at, key, rest.trim()))
}

/// The end of the block that starts at `line`: the next one that is at `column` or before.
fn end_of(lines: &[String], line: usize, limit: usize) -> usize {
    lines
        .iter()
        .enumerate()
        .skip(line + 1)
        .find(|(_, text)| column(text).is_some_and(|at| at <= limit))
        .map_or(lines.len(), |(index, _)| index)
}

/// The key `name` right under `block`.
fn child(lines: &[String], block: Block, name: &str) -> Option<Block> {
    let end = end_of(lines, block.line, block.column);
    let column = block.column + 2;
    (block.line + 1..end)
        .find(|index| {
            lines
                .get(*index)
                .and_then(|line| entry(line))
                .is_some_and(|(at, key, _)| at == column && key == name)
        })
        .map(|line| Block { line, column })
}

/// The container `name` of the Pods of a workload: the block of its dash.
fn find_container(lines: &[String], name: &str) -> Option<Block> {
    let spec = lines.iter().position(|line| line == "spec:")?;
    let spec = Block {
        line: spec,
        column: 0,
    };
    let pod = child(lines, child(lines, spec, "template")?, "spec")?;
    ["containers", "initContainers"]
        .into_iter()
        .filter_map(|list| child(lines, pod, list))
        .find_map(|list| {
            let end = end_of(lines, list.line, list.column);
            let dash = lines
                .get(list.line + 1)
                .filter(|line| line.trim_start().starts_with("- "))
                .and_then(|line| column(line))?;
            (list.line + 1..end)
                .filter(|index| {
                    lines.get(*index).is_some_and(|line| {
                        column(line) == Some(dash) && line.trim_start().starts_with("- ")
                    })
                })
                .find(|start| {
                    (*start..end_of(lines, *start, dash)).any(|index| {
                        lines.get(index).and_then(|line| entry(line)).is_some_and(
                            |(at, key, rest)| {
                                at == dash + 2 && key == "name" && rest.trim_matches('"') == name
                            },
                        )
                    })
                })
                .map(|line| Block { line, column: dash })
        })
}

fn write_value(lines: &mut Vec<String>, container: Block, value: &Value) -> Option<()> {
    let resources = ensure(lines, container, "resources")?;
    let section = ensure(lines, resources, value.section)?;
    let place = ensure(lines, section, value.key)?;
    let line = lines.get_mut(place.line)?;
    // As the YAML tab writes quantities.
    *line = format!(
        "{:indent$}{}: \"{}\"",
        "",
        value.key,
        value.quantity,
        indent = place.column
    );
    Some(())
}

/// The key `name` right under `block`, written at its place in the alphabet when it is not
/// there. `None`: the block is not one key per line.
fn ensure(lines: &mut Vec<String>, block: Block, name: &str) -> Option<Block> {
    if let Some(found) = child(lines, block, name).or_else(|| on_dash(lines, block, name)) {
        return Some(found);
    }
    let head = lines.get(block.line)?;
    if !head.trim_start().starts_with("- ") {
        let (_, key, rest) = entry(head)?;
        match rest {
            "" => {}
            "{}" => {
                let head = format!("{:indent$}{key}:", "", indent = block.column);
                *lines.get_mut(block.line)? = head;
            }
            _ => return None,
        }
    }
    let column = block.column + 2;
    let end = end_of(lines, block.line, block.column);
    let line = (block.line + 1..end)
        .find(|index| {
            lines
                .get(*index)
                .and_then(|line| entry(line))
                .is_some_and(|(at, key, _)| at == column && key > name)
        })
        .unwrap_or(end);
    lines.insert(line, format!("{:column$}{name}:", ""));
    Some(Block { line, column })
}

/// The key `name` on the line of the dash of a list.
fn on_dash(lines: &[String], block: Block, name: &str) -> Option<Block> {
    let line = lines.get(block.line)?;
    if !line.trim_start().starts_with("- ") {
        return None;
    }
    let (column, key, _) = entry(line)?;
    (key == name).then_some(Block {
        line: block.line,
        column,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section, the key and the quantity of a value.
    type Line<'a> = (&'static str, &'static str, &'a str);

    fn proposal(containers: &[(&str, &[Line<'_>])]) -> Proposal {
        Proposal {
            containers: containers
                .iter()
                .map(|(name, values)| {
                    let values = values
                        .iter()
                        .map(|(section, key, quantity)| Value {
                            section,
                            key,
                            quantity: (*quantity).to_string(),
                        })
                        .collect();
                    ((*name).to_string(), values)
                })
                .collect(),
        }
    }

    const YAML: &str = r#"apiVersion: apps/v1
kind: Deployment
metadata:
  name: api
spec:
  replicas: 2
  template:
    metadata:
      labels:
        app: api
    spec:
      containers:
        - args:
            - --name=other
            - |
              name: other
              resources: {}
          env:
            - name: other
              value: "1"
          image: api:1
          name: api
          resources:
            limits:
              cpu: "2"
              memory: "3Gi"
            requests:
              cpu: "1"
              memory: "2Gi"
              nvidia.com/gpu: "1"
          terminationMessagePath: /dev/termination-log
        - image: other:1
          name: other
          resources: {}
      initContainers:
        - image: proxy:1
          name: proxy
          restartPolicy: Always
      restartPolicy: Always
status:
  replicas: 2
"#;

    #[test]
    fn the_values_take_the_place_of_the_old_ones() {
        let written = proposal(&[(
            "api",
            &[("requests", "cpu", "200m"), ("requests", "memory", "768Mi")],
        )])
        .write(YAML)
        .expect("written");
        let expected = YAML
            .replacen("              cpu: \"1\"", "              cpu: \"200m\"", 1)
            .replacen("memory: \"2Gi\"", "memory: \"768Mi\"", 1);
        assert_eq!(written, expected);
    }

    #[test]
    fn what_was_not_asked_for_is_written_at_its_place() {
        let written = proposal(&[
            (
                "other",
                &[("requests", "cpu", "10m"), ("limits", "memory", "64Mi")],
            ),
            ("proxy", &[("requests", "memory", "32Mi")]),
        ])
        .write(YAML)
        .expect("written");
        let expected = YAML
            .replacen(
                "          resources: {}\n      init",
                concat!(
                    "          resources:\n",
                    "            limits:\n",
                    "              memory: \"64Mi\"\n",
                    "            requests:\n",
                    "              cpu: \"10m\"\n",
                    "      init"
                ),
                1,
            )
            .replacen(
                "          name: proxy\n",
                concat!(
                    "          name: proxy\n",
                    "          resources:\n",
                    "            requests:\n",
                    "              memory: \"32Mi\"\n",
                ),
                1,
            );
        assert_eq!(written, expected);
    }

    #[test]
    fn a_container_added_to_the_pods_has_no_place_here() {
        let own: (&str, &[_]) = ("api", &[("requests", "cpu", "200m")]);
        let added: (&str, &[_]) = ("istio-proxy", &[("requests", "cpu", "20m")]);
        assert_eq!(proposal(&[added]).write(YAML), None);
        let both = proposal(&[added, own]).write(YAML);
        assert_eq!(both, proposal(&[own]).write(YAML));
        assert!(both.is_some());
    }

    #[test]
    fn a_text_in_another_form_is_left_as_it_is() {
        let inline = YAML.replacen(
            "          resources: {}\n      init",
            "          resources: {requests: {cpu: 1}}\n      init",
            1,
        );
        let wanted = proposal(&[("other", &[("requests", "cpu", "10m")])]);
        assert_eq!(wanted.write(&inline), None);
        assert_eq!(wanted.write(""), None);
        assert_eq!(wanted.write("kind: Deployment\n"), None);
    }
}
