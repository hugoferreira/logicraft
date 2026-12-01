use crate::circuit::{Circuit, GRID, Kind, Node, Point, Symbol, SymbolLayout};
use crate::package::Package;
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const MAX_PUBLIC_PORTS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleSetting {
    Port(u64),
    Parameter(u64),
    Overrides(BTreeMap<u64, u64>),
}

impl Node {
    pub fn port_id(&self) -> Option<u64> {
        match self.module_setting.as_deref() {
            Some(ModuleSetting::Port(id)) => Some(*id),
            _ => None,
        }
    }

    pub fn parameter_id(&self) -> Option<u64> {
        match self.module_setting.as_deref() {
            Some(ModuleSetting::Parameter(id)) => Some(*id),
            _ => None,
        }
    }

    pub fn parameter_overrides(&self) -> Option<&BTreeMap<u64, u64>> {
        match self.module_setting.as_deref() {
            Some(ModuleSetting::Overrides(values)) => Some(values),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub node: usize,
    pub id: Option<u64>,
    pub name: String,
    pub output: bool,
    pub bidirectional: bool,
    pub bits: u8,
    pub number: u16,
    default_offset: Point,
    custom_offset: Option<Point>,
}

impl Port {
    /// The parent supplies the value for an input, including a bidirectional
    /// terminal. Inside the definition, a direct control may not overwrite it.
    pub fn driven_from_parent(&self) -> bool {
        !self.output
    }

    pub fn matches(&self, next: &Self) -> bool {
        match (self.id, next.id) {
            (Some(a), Some(b)) => a == b,
            _ => self.name == next.name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub path: PathBuf,
    pub circuit: Circuit,
    pub ports: Vec<Port>,
    pub supported_layout: bool,
    pub generic: bool,
    pub chip_default: bool,
    pub package: Package,
    pub built_in: bool,
    /// The definition is stored inside the circuit that uses it.
    pub embedded: bool,
}

impl Module {
    pub fn offset(&self, port: &Port, simple: bool) -> Point {
        if simple {
            port.default_offset
        } else {
            port.custom_offset.unwrap_or(port.default_offset)
        }
    }

    pub fn depends_on(&self, path: &Path) -> bool {
        fn contains(module: &Module, path: &Path, seen: &mut HashSet<*const Module>) -> bool {
            seen.insert(module)
                && (module.path == path
                    || module
                        .circuit
                        .nodes
                        .iter()
                        .filter_map(|node| node.module.as_deref())
                        .chain(module.circuit.subcircuits.iter().map(Arc::as_ref))
                        .any(|child| contains(child, path, seen)))
        }
        contains(self, path, &mut HashSet::new())
    }

    pub fn from_circuit(path: PathBuf, circuit: Circuit) -> Result<Self, String> {
        if circuit.analog.is_some() {
            return Err("Analog circuits cannot be inserted as digital subcircuits.".into());
        }
        let symbol = &circuit.symbol;
        let generic = symbol.generic;
        let width = i32::from(
            symbol
                .width
                .clamp(*Symbol::WIDTH.start(), *Symbol::WIDTH.end()),
        );
        let custom = if symbol.layout == SymbolLayout::Custom {
            symbol.custom_pins.clone()
        } else {
            Default::default()
        };
        let bidirectional = crate::circuit::topology::bidirectional_ports(&circuit);
        let mut ports = Vec::new();
        let mut names = HashSet::new();
        let mut ids = HashSet::new();
        for output in [false, true] {
            let mut terminals: Vec<_> = circuit
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| {
                    if symbol.explicit_ports && n.port_id().is_none() {
                        return false;
                    }
                    if output {
                        n.kind == Kind::Output
                    } else {
                        matches!(n.kind, Kind::Input | Kind::Clock)
                    }
                })
                .collect();
            if symbol.explicit_ports {
                terminals.sort_by_key(|(_, node)| node.port_id());
            }
            for (index, (node_index, node)) in terminals.into_iter().enumerate() {
                let name = node.label.trim();
                let id = node.port_id().or(Some(node_index as u64 + 1));
                if id.is_some_and(|id| id == 0 || !ids.insert(id)) {
                    return Err("Subcircuit ports need distinct, positive IDs.".into());
                }
                if name.is_empty() || !names.insert(name) {
                    return Err(
                        "Subcircuit inputs, outputs, and clocks need distinct labels.".into(),
                    );
                }
                ports.push(Port {
                    node: node_index,
                    id,
                    name: name.into(),
                    output,
                    bidirectional: bidirectional.contains(&node_index),
                    bits: node.bits,
                    number: 0,
                    default_offset: Point(
                        if output { width * GRID } else { 0 },
                        index as i32 * GRID,
                    ),
                    custom_offset: custom.get(name).copied(),
                });
            }
        }
        if ports.len() > MAX_PUBLIC_PORTS {
            return Err("The subcircuit has too many public pins.".into());
        }
        if ports.is_empty() && !generic && !symbol.explicit_ports {
            return Err("The subcircuit needs at least one labeled pin.".into());
        }
        let mut parameter_names = HashSet::new();
        let mut parameter_ids = HashSet::new();
        for node in &circuit.nodes {
            if let Some(id) = node.parameter_id()
                && (node.kind != Kind::Constant
                    || id == 0
                    || !parameter_ids.insert(id)
                    || node.label.trim().is_empty()
                    || !parameter_names.insert(node.label.trim()))
            {
                return Err("Parameters need distinct labels and IDs on constant sources.".into());
            }
        }
        let (package, numbers) = Package::from_symbol(symbol)
            .assign(ports.iter().map(|port| circuit.nodes[port.node].pin_number));
        for (port, number) in ports.iter_mut().zip(numbers) {
            port.number = number;
        }
        let supported_layout = match symbol.layout {
            SymbolLayout::Default | SymbolLayout::Simple | SymbolLayout::Dil => true,
            SymbolLayout::Custom => ports.iter().all(|port| port.custom_offset.is_some()),
            SymbolLayout::Unsupported(_) => false,
        };
        let chip_default = symbol.layout == SymbolLayout::Dil;
        Ok(Self {
            path,
            circuit,
            ports,
            supported_layout,
            generic,
            chip_default,
            package,
            built_in: false,
            embedded: false,
        })
    }

    pub fn parameters(&self) -> impl Iterator<Item = (&Node, u64)> {
        self.circuit
            .nodes
            .iter()
            .filter_map(|node| node.parameter_id().map(|id| (node, id)))
    }

    pub fn validate_overrides(&self, values: &BTreeMap<u64, u64>) -> Result<(), String> {
        for (&id, &value) in values {
            let Some((node, _)) = self.parameters().find(|&(_, parameter)| id == parameter) else {
                return Err(format!("Subcircuit parameter {id} is missing."));
            };
            if value > crate::mask(node.bits) {
                return Err(format!("{} must fit in {} bits.", node.label, node.bits));
            }
        }
        Ok(())
    }
}

pub fn component(module: Arc<Module>, position: Point) -> Node {
    let name = module
        .path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut node = Node::new(Kind::Subcircuit, position, "");
    node.original_id = name;
    node.rotation = u8::from(module.chip_default);
    node.module = Some(module);
    node
}
