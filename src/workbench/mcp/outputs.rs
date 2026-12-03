//! Output contracts for the tools that also provide structured MCP content.
use serde_json::{Value, json};
use solidcraft_mcp_server::object;

type Schema = fn() -> Value;
const CONTRACTS: &[(&str, Schema)] = &[
    ("arrange", arrange),
    ("author", author),
    ("netlist", netlist),
    ("stimulus", stimulus),
    ("describe_component", descriptions),
    ("read_signals", readings),
    ("reroute", reroute),
    ("scope_configure", scope_configuration),
    ("scope_control", scope_control),
    ("step", step),
    ("subcircuit", subcircuit),
];

pub(super) fn schema(tool: &str) -> Option<Schema> {
    CONTRACTS
        .iter()
        .find_map(|&(name, schema)| (tool == name).then_some(schema))
}

fn open(properties: Value, required: &[&str]) -> Value {
    let mut schema = object(properties, required);
    schema["additionalProperties"] = json!(true);
    schema
}

fn array(items: Value) -> Value {
    json!({"type": "array", "items": items})
}

fn optional_value(schema: Value) -> Value {
    json!({"anyOf": [schema, {"type": "null"}]})
}

fn coordinate() -> Value {
    json!({"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": "integer"}})
}

fn arrange() -> Value {
    open(
        json!({
            "revision": {"type":"string"}, "applied": {"type":"boolean"}, "safe_to_apply": {"type":"boolean"},
            "changed": {"type":"integer"}, "wire_count": {"type":"integer"},
            "positions": array(open(json!({"component":{"type":"integer"},"at":coordinate()}), &["component","at"])),
            "before": {"type":"object"}, "after": {"type":"object"},
            "diagnostics": array(open(json!({"code":{"type":"string"},"message":{"type":"string"}}), &["code"])),
        }),
        &["revision", "applied", "safe_to_apply"],
    )
}

fn author() -> Value {
    open(
        json!({
            "revision": {"type":"string"}, "applied": {"type":"boolean"}, "safe_to_apply": {"type":"boolean"},
            "positions": array(open(json!({"id":{"type":"string"},"index":{"type":"integer"},"at":coordinate()}), &["id","index","at"])),
            "metrics":{"type":"object"}, "diagnostics":array(open(json!({"code":{"type":"string"},"message":{"type":"string"}}), &["code","message"])),
        }),
        &[
            "revision",
            "applied",
            "safe_to_apply",
            "positions",
            "diagnostics",
        ],
    )
}

fn netlist() -> Value {
    let integers = array(json!({"type":"integer"}));
    let terminal = open(
        json!({
            "component": {"type":"object"}, "pin":{"type":"integer"}, "name":{"type":"string"},
            "kind":{"type":"string"}, "bits":optional_value(json!({"type":"integer"})),
            "boundary":{"type":"boolean"}, "at":coordinate()
        }),
        &["component", "pin", "name", "kind", "boundary"],
    );
    let net = open(
        json!({
            "net":{"type":"integer"}, "aliases":array(json!({"type":"string"})),
            "widths":integers.clone(),"drivers":integers.clone(),"loads":integers,
            "terminals":array(terminal),
        }),
        &["net", "aliases", "widths", "drivers", "loads", "terminals"],
    );
    open(
        json!({
            "path":array(json!({"type":["integer","string"]})), "revision":{"type":"string"},
            "offset":{"type":"integer"},"total":{"type":"integer"},"truncated":{"type":"boolean"},
            "nets":array(net)
        }),
        &["path", "revision", "offset", "total", "truncated", "nets"],
    )
}

fn stimulus() -> Value {
    let clock = open(
        json!({
            "component":{"type":"integer"}, "value":{"type":"object"}, "edge":{"enum":["rising","falling"]}
        }),
        &["component", "value", "edge"],
    );
    open(
        json!({
            "complete":{"type":"boolean"},"completed":{"type":"integer"},"queued_step":{"type":"integer"},
            "diagnostic":{"type":"string"},
            "rows":array(open(json!({"step":{"type":"integer"},"clock":optional_value(clock),
                "observation":optional_value(readings())}), &["step","clock","observation"]))
        }),
        &["complete", "completed", "rows"],
    )
}

fn descriptions() -> Value {
    let component = open(
        json!({
            "kind": {"type": "string"},
            "name": {"type": "string"},
            "description": {"type": "string"},
            "builtin": {"type": "string"},
            "pins": array(open(json!({"at": coordinate(), "name": {"type": "string"}}), &["at", "name"])),
            "property_schema": object(json!({
                "type": {"const": "object"},
                "properties": {"type": "object"},
                "additionalProperties": {"type": "boolean"},
            }), &["type", "properties", "additionalProperties"]),
        }),
        &["kind", "name", "description", "pins", "property_schema"],
    );
    json!({
        "type": "object",
        "oneOf": [component, object(json!({"components": array(component)}), &["components"])],
    })
}

fn readings() -> Value {
    let digital = object(
        json!({
            "value": {"type": "integer", "minimum": 0},
            "bits": {"type": "integer", "minimum": 1, "maximum": 64},
            "text": {"type": "string"},
            "state": {"enum": ["Z", "X", "conflict", "partial"]},
            "driven_mask": {"type": "integer", "minimum": 0},
        }),
        &["text"],
    );
    let pin = object(
        json!({
            "at": coordinate(), "name": {"type": "string"},
            "pin": {"type": "integer"}, "value": digital.clone(),
            "voltage": {"type": ["number", "null"]},
        }),
        &["at", "name"],
    );
    object(
        json!({
            "running": {"type": "boolean"},
            "updates": {"type": "integer"},
            "components": array(object(json!({
                "component": {"type": "integer"},
                "kind": {"type": "string"},
                "label": {"type": "string"},
                "value": digital.clone(),
                "shown": {"type": "string"},
                "pins": array(pin),
                "reading": object(json!({
                    "value": {"type": ["number", "null"]}, "unit": {"type": "string"},
                    "text": {"type": "string"},
                }), &["value", "unit", "text"]),
                "current_a": {"type": ["number", "null"]},
                "position": {"type": "integer"},
            }), &["component", "kind", "label"])),
            "points": array(object(json!({
                "at": coordinate(), "value": digital,
                "net": {"type": "integer"}, "widths": array(json!({"type": "integer"})),
                "voltage": {"type": ["number", "null"]},
                "issue": {"type": "string"}, "note": {"type": "string"},
            }), &["at"])),
            "wire_currents": array(object(json!({
                "wire": {"type": "integer"}, "at": coordinate(),
                "from": coordinate(), "to": coordinate(),
                "current_a": {"type": ["number", "null"]},
                "voltage": {"type": ["number", "null"]},
            }), &["wire", "at", "from", "to", "current_a", "voltage"])),
            "subcircuit_path": {"type": "array", "items": {"type": "integer"}},
            "time_s": {"type": "number"},
            "solver_error": {"type": "string"},
            "oscillating": {"type": "boolean"},
        }),
        &["running", "updates", "components"],
    )
}

fn step() -> Value {
    object(
        json!({
            "running": {"type": "boolean"},
            "sample_current": {"type": "boolean"},
            "steps": {"type": "integer"},
            "updates": {"type": "integer"},
            "time_s": {"type": "number"},
            "step_ns": {"type": "integer"},
            "integration": {"type": "string"},
            "kernel": {"type": "string"},
            "solver_error": {"type": ["string", "null"]},
            "oscillating": {"type": "boolean"},
            "observation": optional_value(readings()),
            "observation_error": {"type": "string"},
        }),
        &["running", "sample_current", "steps"],
    )
}

fn scope_configuration() -> Value {
    let channel = object(
        json!({
            "channel": {"type": "integer"},
            "label": {"type": "string"},
            "bits": {"type": "integer"},
            "unit": {"enum": ["V", "A"]},
        }),
        &["channel", "label"],
    );
    object(
        json!({
            "open": {"type": "boolean"},
            "sample_current": {"type": "boolean"},
            "channels": optional_value(array(channel)),
            "note": {"type": "string"},
        }),
        &["open", "sample_current", "channels", "note"],
    )
}

fn scope_control() -> Value {
    let trigger = object(
        json!({
            "mode": {"enum": ["live", "auto", "normal", "single"]},
            "channel": {"type": "integer"},
            "edge": {"enum": ["rising", "falling", "either"]},
            "level": {"type": ["number", "null"]},
            "hysteresis": {"type": ["number", "null"]},
            "samples": {"type": "integer"},
            "pretrigger": {"type": "integer"},
            "holdoff_ms": {"type": "number"},
        }),
        &[
            "mode",
            "channel",
            "edge",
            "level",
            "hysteresis",
            "samples",
            "pretrigger",
            "holdoff_ms",
        ],
    );
    object(
        json!({
            "frozen": {"type": "boolean"},
            "waiting_for_trigger": {"type": "boolean"},
            "trigger_sample": {"type": ["integer", "null"]},
            "persistence": {"enum": ["off", "fade", "hold"]},
            "past_sweeps": {"type": "integer"},
            "trigger": trigger,
        }),
        &[
            "frozen",
            "waiting_for_trigger",
            "trigger_sample",
            "persistence",
            "past_sweeps",
            "trigger",
        ],
    )
}

fn reroute() -> Value {
    let pin = object(
        json!({
            "component": {"type": "integer"}, "pin": {"type": "integer"},
            "name": {"type": "string"},
        }),
        &["component", "pin", "name"],
    );
    let diagnostic = object(
        json!({
            "at": coordinate(),
            "code": {"type": "string"},
            "category": {"enum": ["connectivity", "layout", "electrical"]},
            "severity": {"enum": ["error", "warning"]},
            "message": {"type": "string"},
            "components": {"type": "array", "items": {"type": "integer"}},
            "wire": {"type": ["integer", "null"]},
            "wires": {"type": "array", "items": {"type": "integer"}},
            "pins": optional_value(array(pin)),
        }),
        &["code", "category", "severity", "message"],
    );
    object(
        json!({
            "revision": {"type": "string"},
            "applied": {"type": "boolean"},
            "safe_to_apply": {"type": "boolean"},
            "routes": array(array(coordinate())),
            "removed_wires": {"type": "integer"},
            "wire_count": {"type": "integer"},
            "diagnostics": array(diagnostic),
        }),
        &[
            "revision",
            "applied",
            "safe_to_apply",
            "routes",
            "removed_wires",
            "wire_count",
            "diagnostics",
        ],
    )
}

fn subcircuit() -> Value {
    let port = open(
        json!({
            "id": {"type": "integer"},
            "name": {"type": "string"},
            "bits": {"type": "integer"},
            "direction": {"enum": ["input", "output", "inout"]},
        }),
        &["name", "bits", "direction"],
    );
    // Each action returns a different object. The shared definition fields
    // apply to define, list, and extract. Instance fields are native fields.
    open(
        json!({
            "definition": {"type": "string"},
            "ports": array(port.clone()),
            "instance": {"type": ["object", "null"]},
            "definitions": array(open(json!({
                "definition": {"type": "string"},
                "ports": array(port),
                "instances": {"type": "integer"},
                "removable": {"type": "boolean"},
            }), &["definition", "ports", "instances", "removable"])),
            "editing": {"type": "boolean"},
            "applied": {"type": "boolean"},
            "removed": {"type": "string"},
        }),
        &[],
    )
}
