//! Identity, usage, and replacement of definitions shared by multiple instances.
use crate::circuit::{Circuit, Node};
use crate::subcircuit::Module;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

/// Retains revision identities while the draft and undo history own the definitions.
pub(in crate::workbench) type DefinitionRevision = (Weak<Module>, Weak<Module>);

/// An embedded definition and how the document uses it.
pub(in crate::workbench) struct DefinitionUse {
    pub(in crate::workbench) module: Arc<Module>,
    /// Instances in the expanded hierarchy.
    pub(in crate::workbench) instances: usize,
    /// No component refers to it, and the document itself keeps it.
    pub(in crate::workbench) removable: bool,
}

pub(super) fn embedded_definitions(circuit: &Circuit) -> Vec<Arc<Module>> {
    fn collect(circuit: &Circuit, found: &mut Vec<Arc<Module>>, seen: &mut HashSet<*const Module>) {
        for module in circuit
            .subcircuits
            .iter()
            .chain(circuit.nodes.iter().filter_map(|node| node.module.as_ref()))
        {
            if module.embedded && seen.insert(Arc::as_ptr(module)) {
                found.push(module.clone());
                collect(&module.circuit, found, seen);
            }
        }
    }
    let mut found = Vec::new();
    collect(circuit, &mut found, &mut HashSet::new());
    found
}

pub(super) fn linked_definition(circuit: &Circuit, path: &std::path::Path) -> Option<Arc<Module>> {
    fn find(
        circuit: &Circuit,
        path: &std::path::Path,
        seen: &mut HashSet<*const Module>,
    ) -> Option<Arc<Module>> {
        circuit.nodes.iter().filter_map(|node| node.module.as_ref())
            .chain(&circuit.subcircuits)
            .find_map(|module| {
                if !seen.insert(Arc::as_ptr(module)) {
                    return None;
                }
                if module.embedded {
                    find(&module.circuit, path, seen)
                } else if !module.built_in && module.path == path {
                    Some(module.clone())
                } else {
                    None
                }
            })
    }
    find(circuit, path, &mut HashSet::new())
}

fn placed_definitions(circuit: &Circuit) -> impl Iterator<Item = &Arc<Module>> {
    circuit
        .nodes
        .iter()
        .filter_map(|node| node.module.as_ref())
        .filter(|module| module.embedded)
}

/// The embedded definitions of `circuit` with their instance counts.
///
/// Time O(N) and O(D) auxiliary space, for N components in the document and
/// in each of its D distinct embedded definitions. The component library
/// calls it once per frame while it is visible.
pub(super) fn definition_usage(circuit: &Circuit) -> Vec<DefinitionUse> {
    fn visit(
        module: &Arc<Module>,
        seen: &mut HashSet<*const Module>,
        order: &mut Vec<Arc<Module>>,
    ) {
        if seen.insert(Arc::as_ptr(module)) {
            for child in placed_definitions(&module.circuit) {
                visit(child, seen, order);
            }
            order.push(module.clone());
        }
    }
    // Children precede their parents in `order`, so the reverse pass has the
    // final count of a definition before it reaches the parts inside it.
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    let mut counts = HashMap::<*const Module, usize>::new();
    for module in placed_definitions(circuit) {
        visit(module, &mut seen, &mut order);
        *counts.entry(Arc::as_ptr(module)).or_default() += 1;
    }
    for parent in order.iter().rev() {
        let instances = counts[&Arc::as_ptr(parent)];
        for child in placed_definitions(&parent.circuit) {
            let count = counts.entry(Arc::as_ptr(child)).or_default();
            *count = count.saturating_add(instances);
        }
    }
    let definitions = embedded_definitions(circuit);
    let kept: HashSet<_> = circuit.subcircuits.iter().map(Arc::as_ptr).collect();
    let referenced: HashSet<_> = definitions
        .iter()
        .flat_map(|module| placed_definitions(&module.circuit))
        .map(Arc::as_ptr)
        .collect();
    definitions
        .into_iter()
        .map(|module| {
            let key = Arc::as_ptr(&module);
            let instances = counts.get(&key).copied().unwrap_or(0);
            DefinitionUse {
                removable: instances == 0 && !referenced.contains(&key) && kept.contains(&key),
                instances,
                module,
            }
        })
        .collect()
}

/// Instances of `target` in the expanded hierarchy of `circuit`.
///
/// Time O(N) and O(D) auxiliary space, for N components in `circuit` and in
/// each of its D distinct embedded definitions. `cache` holds the count
/// inside each definition already visited. The Inspector calls it once per
/// frame while a user subcircuit is selected.
pub(super) fn instance_count(circuit: &Circuit, target: &Arc<Module>) -> usize {
    count_placements(circuit, target, &mut HashMap::new())
}

fn count_placements(
    circuit: &Circuit,
    target: &Arc<Module>,
    cache: &mut HashMap<*const Module, usize>,
) -> usize {
    placed_definitions(circuit).fold(0usize, |total, module| {
        let key = Arc::as_ptr(module);
        let count = if Arc::ptr_eq(module, target) {
            1
        } else if let Some(&count) = cache.get(&key) {
            count
        } else {
            let count = count_placements(&module.circuit, target, cache);
            cache.insert(key, count);
            count
        };
        total.saturating_add(count)
    })
}

/// Builds and validates the complete replacement before the editor publishes it.
pub(super) fn revise_definition(
    original: &Circuit,
    target: &Arc<Module>,
    mut draft: Circuit,
    nested: Vec<DefinitionRevision>,
) -> Result<(Circuit, DefinitionChanges), String> {
    if draft.symbol.layout == crate::circuit::SymbolLayout::Custom {
        for port in &target.ports {
            let Some(id) = port.id else { continue };
            if let Some(node) = draft.nodes.iter().find(|node| node.port_id() == Some(id))
                && node.label != port.name
                && !draft.symbol.custom_pins.contains_key(&node.label)
                && let Some(offset) = draft.symbol.custom_pins.remove(&port.name)
            {
                draft.symbol.custom_pins.insert(node.label.clone(), offset);
            }
        }
    }
    let mut module = Module::from_circuit(target.path.clone(), draft)?;
    if !module.supported_layout || module.generic {
        return Err("The definition needs a usable symbol and pin layout.".into());
    }
    module.embedded = target.embedded;
    let mut changes = DefinitionChanges::from_draft(target, Arc::new(module), nested);
    let mut circuit = original.clone();
    changes.apply(&mut circuit)?;
    if !changes.applied_edit {
        return Err("The original definition is no longer in this document.".into());
    }
    Ok((circuit, changes))
}

pub(super) struct DefinitionChanges {
    edited: *const Module,
    applied_edit: bool,
    replacements: HashMap<*const Module, (Weak<Module>, Arc<Module>)>,
    unchanged: HashSet<*const Module>,
}

impl DefinitionChanges {
    pub(super) fn into_revisions(self) -> impl Iterator<Item = DefinitionRevision> {
        self.replacements
            .into_values()
            .map(|(old, new)| (old, Arc::downgrade(&new)))
    }

    // For H recorded transitions and N components and library references in
    // the draft's distinct definitions, this takes expected O(N + H) time
    // and O(D + H) space for D reachable definitions, including traversal.
    fn from_draft(
        target: &Arc<Module>,
        revision: Arc<Module>,
        nested: Vec<DefinitionRevision>,
    ) -> Self {
        let used: HashMap<_, _> = embedded_definitions(&revision.circuit)
            .into_iter()
            .map(|module| (Arc::as_ptr(&module), module))
            .collect();
        let mut replacements: HashMap<_, (_, Arc<Module>)> = HashMap::new();
        // Work back from the revisions that still appear in the draft. This
        // also follows a chain of edits back to the module in the parent.
        for (old, new) in nested.into_iter().rev() {
            let old_key = old.as_ptr();
            if used.contains_key(&old_key) || replacements.contains_key(&old_key) {
                continue;
            }
            let new_key = new.as_ptr();
            let destination = used
                .get(&new_key)
                .or_else(|| replacements.get(&new_key).map(|(_, latest)| latest))
                .cloned();
            if let Some(destination) = destination {
                replacements.insert(old_key, (old, destination));
            }
        }
        let edited = Arc::as_ptr(target);
        replacements.insert(edited, (Arc::downgrade(target), revision));
        Self {
            edited,
            applied_edit: false,
            replacements,
            unchanged: HashSet::new(),
        }
    }

    fn revise(&mut self, module: &Arc<Module>) -> Result<Option<Arc<Module>>, String> {
        let key = Arc::as_ptr(module);
        if let Some((_, replacement)) = self.replacements.get(&key) {
            self.applied_edit |= key == self.edited;
            return Ok(Some(replacement.clone()));
        }
        if !module.embedded || self.unchanged.contains(&key) {
            return Ok(None);
        }
        let mut revised = (**module).clone();
        if self.apply(&mut revised.circuit)? {
            let revised = Arc::new(revised);
            self.replacements
                .insert(key, (Arc::downgrade(module), revised.clone()));
            Ok(Some(revised))
        } else {
            self.unchanged.insert(key);
            Ok(None)
        }
    }

    // Visits each distinct embedded definition once. For N component and
    // library references and W wires in them, this takes expected O(N + W)
    // time plus pin validation and updates, and O(D) memo slots for D definitions.
    // Rebuilt definitions also retain copies of their circuit data.
    fn apply(&mut self, circuit: &mut Circuit) -> Result<bool, String> {
        let mut changed = false;
        for module in &mut circuit.subcircuits {
            if let Some(updated) = self.revise(module)? {
                *module = updated;
                changed = true;
            }
        }
        for index in 0..circuit.nodes.len() {
            let Some(module) = circuit.nodes[index].module.as_ref() else {
                continue;
            };
            if let Some(module) = self.revise(module)? {
                let mut node = circuit.nodes[index].clone();
                if let Some(values) = node.parameter_overrides() {
                    module.validate_overrides(values)?;
                }
                node.module = Some(module);
                check_pin_changes(circuit, index, &node)?;
                circuit.set_node(index, node);
                changed = true;
            }
        }
        Ok(changed)
    }
}

// For P old and Q new ports, matching visits O(P * Q) pairs after
// materializing the instances' pins once in O(P + Q) space. Each moved or
// replaced port may also scan the N external pins and W wires, in O(N + W)
// time and O(maximum pins per component) temporary space.
fn check_pin_changes(circuit: &Circuit, index: usize, revision: &Node) -> Result<(), String> {
    let old = &circuit.nodes[index];
    let old_module = old.module.as_ref().unwrap();
    let new_module = revision.module.as_ref().unwrap();
    let old_pins: Vec<_> = old
        .positioned_pins()
        .map(|(pin, point)| {
            let port = pin
                .channel
                .and_then(|channel| old_module.ports.get(usize::from(channel)));
            (port, point)
        })
        .collect();
    let new_pins: Vec<_> = revision
        .positioned_pins()
        .filter_map(|(pin, point)| {
            let port = new_module.ports.get(usize::from(pin.channel?))?;
            Some((port, point))
        })
        .collect();
    let touches = |at| {
        circuit
            .nodes
            .iter()
            .enumerate()
            .any(|(i, node)| i != index && node.positioned_pins().any(|(_, point)| point == at))
    };
    for &(port, at) in &old_pins {
        let Some(port) = port else {
            continue;
        };
        let matched = new_pins
            .iter()
            .copied()
            .find(|(other, _)| port.matches(other));
        let compatible = matched.is_some_and(|(other, _)| {
            (other.bits, other.output, other.bidirectional)
                == (port.bits, port.output, port.bidirectional)
        });
        if compatible && matched.is_some_and(|(_, to)| to == at) {
            continue;
        }
        let touching = touches(at);
        let wired = circuit
            .wires
            .iter()
            .any(|wire| wire.0 == at || wire.1 == at);
        if touching || (wired && !compatible) {
            return Err(format!(
                "Disconnect {} on {} before changing that pin.",
                port.name,
                old.display_label()
            ));
        }
        if let Some((_, to)) = matched
            && to != at
            && (touches(to)
                || (circuit.wires.iter().any(|wire| wire.contains(to))
                    && !old_pins.iter().any(|&(_, point)| point == to)))
        {
            return Err(format!(
                "Pin {} on {} would touch another connection.",
                port.name,
                old.display_label()
            ));
        }
    }
    for (port, at) in new_pins {
        if !old_module
            .ports
            .iter()
            .any(|previous| previous.matches(port))
            && (touches(at) || circuit.wires.iter().any(|wire| wire.contains(at)))
        {
            return Err(format!(
                "New pin {} on {} would touch an existing connection.",
                port.name,
                old.display_label()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn nested_apply_follows_history_through_a_released_intermediate_revision() {
    use crate::circuit::Point;
    use crate::subcircuit::component;

    let source = |name: &str, parts: Vec<Node>| {
        let mut circuit = Circuit::default();
        circuit.symbol.explicit_ports = true;
        circuit.nodes = parts;
        let mut module = Module::from_circuit(name.into(), circuit).unwrap();
        module.embedded = true;
        Arc::new(module)
    };
    let initial = source("Leaf", Vec::new());
    let intermediate = source("Leaf", Vec::new());
    let current = source("Leaf", Vec::new());
    let target = source("Parent", vec![component(initial.clone(), Point(0, 200))]);
    let draft = source("Parent", vec![component(current.clone(), Point(0, 200))]);
    let history = vec![
        (Arc::downgrade(&initial), Arc::downgrade(&intermediate)),
        (Arc::downgrade(&intermediate), Arc::downgrade(&current)),
    ];
    drop(intermediate);
    assert!(history[0].1.upgrade().is_none());
    let mut changes = DefinitionChanges::from_draft(&target, draft, history);
    let mut circuit = Circuit {
        nodes: vec![
            component(target, Point(0, 0)),
            component(initial, Point(0, 200)),
        ],
        ..Default::default()
    };
    changes.apply(&mut circuit).unwrap();
    assert!(Arc::ptr_eq(
        circuit.nodes[1].module.as_ref().unwrap(),
        &current
    ));
}
