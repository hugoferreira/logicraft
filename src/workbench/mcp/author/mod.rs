//! Author a digital schematic from a named terminal graph.

use super::{Args, Reply, index_or, point, text};
use crate::circuit::{Circuit, GRID, Node};
use crate::workbench::{Workbench, lint};
use logicraft_schematic::author::{
    self, Blocked, Draft, Gaps, LayoutPart, NetIntent, PinChoice, TerminalIntent,
};
use serde_json::{Value, json};
use std::collections::HashMap;

struct Parts {
    nodes: Vec<Node>,
    layout: Vec<LayoutPart>,
    ids: HashMap<String, usize>,
}

impl Workbench {
    pub(super) fn tool_author(&mut self, args: &Args) -> Reply {
        self.root_editable()?;
        if self.circuit().analog.is_some() {
            return Err("Author is available for digital schematics.".into());
        }
        let revision = self.document_revision();
        let expected = text(args, "expected_revision")?;
        if expected.is_some_and(|value| value != revision) {
            return Err("The circuit revision has changed. Preview the design again.".into());
        }
        let entries = args
            .get("components")
            .and_then(Value::as_array)
            .filter(|entries| (1..=1024).contains(&entries.len()))
            .ok_or("Provide 1 to 1024 named components.")?;
        let Parts { nodes, layout, ids } = self.author_parts(entries)?;
        let draft = Circuit {
            analog: None,
            nodes,
            wires: Vec::new(),
            symbol: self.circuit().symbol.clone(),
            subcircuits: self.circuit().subcircuits.clone(),
        };

        let declared = args
            .get("nets")
            .and_then(Value::as_array)
            .ok_or("Provide an array of named nets.")?;
        let nets = read_nets(&draft, &ids, declared)?;
        let component_ids: Vec<_> = entries
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        let gaps = Gaps {
            column: spacing(args, "column_gap", 5)?,
            row: spacing(args, "row_gap", 5)?,
        };
        let fallback_gap = if args.get("column_gap").is_some() {
            gaps.column
        } else {
            10 * GRID
        };
        let Draft { circuit, review } =
            author::plan(draft, &layout, &component_ids, &nets, gaps, fallback_gap)?;
        let positions: Vec<_> = entries.iter().zip(&circuit.nodes).enumerate()
            .map(|(index, (entry, node))| {
                json!({"id":entry["id"],"index":index,"at":[node.pos.0,node.pos.1]})
            })
            .collect();
        let review = match review {
            Ok(review) => review,
            Err(blocked) => {
                let diagnostic = match blocked {
                    Blocked::Placement(finding) => finding_value(finding, false),
                    Blocked::Net(id) => json!({"code":"blockedRoute","net":id,
                        "message":"Increase spacing or give the terminals more room through row and column constraints."}),
                };
                return Ok(
                    json!({"applied":false,"safe_to_apply":false,"revision":revision,
                    "positions":positions,"diagnostics":[diagnostic]}),
                );
            }
        };

        let safe =
            review.net_mismatch.is_none() && !review.findings.iter().any(|f| f.rule.is_error());
        let mut diagnostics = Vec::new();
        if let Some(message) = review.net_mismatch {
            diagnostics.push(json!({"code":"netMismatch","severity":"error","message":message}));
        }
        diagnostics.extend(
            review
                .findings
                .into_iter()
                .map(|finding| finding_value(finding, true)),
        );
        let applied = safe && expected.is_some();
        if applied {
            self.confirm_discard(args)?;
            self.select(None);
            self.apply_document_draft(circuit, expected)?;
            self.settle();
        }
        let metrics = review.metrics;
        Ok(
            json!({"applied":applied,"safe_to_apply":safe,"revision":revision,
            "positions":positions,"diagnostics":diagnostics,
            "metrics":{"bends":metrics.bends,"crossings":metrics.crossings,"wire_length":metrics.wire_length}}),
        )
    }

    fn author_parts(&self, entries: &[Value]) -> Result<Parts, String> {
        let mut ids = HashMap::with_capacity(entries.len());
        let mut nodes = Vec::with_capacity(entries.len());
        let mut layout = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let mut object = entry
                .as_object()
                .ok_or("Each component must be an object.")?
                .clone();
            let id = object
                .remove("id")
                .and_then(|value| value.as_str().map(str::to_owned))
                .filter(|id| !id.trim().is_empty())
                .ok_or("Each component needs a nonempty string id.")?;
            if ids.insert(id.clone(), index).is_some() {
                return Err(format!("Duplicate component id `{id}`."));
            }
            let column = layout_index(object.remove("column"))?;
            let row = layout_index(object.remove("row"))?;
            let exact = object.get("at").map(point).transpose()?;
            if exact.is_some() && (column.is_some() || row.is_some()) {
                return Err(format!("Give a position or a row and column for `{id}`."));
            }
            object.entry("label").or_insert(json!(id));
            object.entry("at").or_insert(json!([0, 0]));
            nodes.push(self.new_component(&Value::Object(object), &nodes)?);
            layout.push(LayoutPart { exact, column, row });
        }
        Ok(Parts { nodes, layout, ids })
    }
}

fn read_nets(
    circuit: &Circuit,
    ids: &HashMap<String, usize>,
    declared: &[Value],
) -> Result<Vec<NetIntent>, String> {
    declared
        .iter()
        .map(|entry| {
            let id = entry
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .ok_or("Each net needs a nonempty id.")?;
            let pins = entry
                .get("pins")
                .and_then(Value::as_array)
                .filter(|pins| pins.len() >= 2)
                .ok_or_else(|| format!("Net `{id}` needs at least two terminals."))?;
            let pins = pins
                .iter()
                .map(|pin| {
                    let name = pin
                        .get("component")
                        .and_then(Value::as_str)
                        .ok_or("A terminal needs a component id.")?;
                    let &component = ids
                        .get(name)
                        .ok_or_else(|| format!("No declared component `{name}`."))?;
                    let pin = if pin.get("pin").and_then(Value::as_str) == Some("auto")
                        && circuit.nodes[component].kind.has_interchangeable_inputs()
                    {
                        PinChoice::Interchangeable
                    } else {
                        PinChoice::Fixed(super::netlist::pin_number(
                            circuit,
                            component,
                            pin.get("pin"),
                        )?)
                    };
                    Ok(TerminalIntent { component, pin })
                })
                .collect::<Result<_, String>>()?;
            Ok(NetIntent {
                id: id.to_owned(),
                pins,
            })
        })
        .collect()
}

/// Blocked drafts predate the severity field in routed-draft findings.
fn finding_value(finding: lint::Finding, include_severity: bool) -> Value {
    let mut value = json!({"code":finding.rule.id(),"message":finding.message,
        "components":finding.components,"at":[finding.at.0,finding.at.1]});
    if include_severity {
        value["severity"] = json!(if finding.rule.is_error() {
            "error"
        } else {
            "warning"
        });
    }
    value
}

fn layout_index(value: Option<Value>) -> Result<Option<usize>, String> {
    value
        .map(|value| {
            value
                .as_u64()
                .filter(|&n| n <= 4096)
                .map(|n| n as usize)
                .ok_or_else(|| "Row and column must be integers from 0 to 4096.".to_owned())
        })
        .transpose()
}

fn spacing(args: &Args, name: &str, default: usize) -> Result<i32, String> {
    let steps = index_or(args, name, default)?;
    if !(1..=256).contains(&steps) {
        return Err(format!("`{name}` must be 1 to 256 grid steps."));
    }
    Ok(steps as i32 * GRID)
}
