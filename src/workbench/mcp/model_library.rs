//! MCP access to the same catalog used by the Model Libraries window.
use super::{Args, Env, Reply, index_or, node_index, required_text, text};
use crate::analog::Part;
use crate::circuit::{Kind, Node};
use crate::storage::model_library::{Catalog, Family, Library, Model, Preset};
use crate::workbench::Workbench;
use logicraft_circuit::model_library::valid_name;
use serde_json::{Value, json};
use std::path::Path;

fn family(args: &Args) -> Result<Option<Family>, String> {
    text(args, "family")?
        .map(|key| Family::from_key(key).ok_or_else(|| format!("Unknown model family `{key}`.")))
        .transpose()
}

fn preset_id(args: &Args) -> Result<u32, String> {
    args.get("preset_id")
        .and_then(Value::as_u64)
        .and_then(|id| u32::try_from(id).ok())
        .ok_or_else(|| "Expected a 32-bit `preset_id`.".into())
}

fn preset(library: &Library, family: Family, id: u32) -> Result<&Preset, String> {
    library
        .presets
        .iter()
        .find(|preset| preset.model.family() == family && preset.model.id() == id)
        .ok_or_else(|| format!("No {} preset {id} in ‘{}’.", family.label(), library.name))
}

fn library_info(index: usize, library: &Library) -> Value {
    json!({"name": library.name, "bundled": Catalog::is_bundled(index), "preset_count": library.presets.len()})
}

fn model_of(node: &Node) -> Result<Model, String> {
    if node.kind == Kind::Analog(Part::ConfigurableOpAmp) {
        Ok(Model::OpAmp(node.analog.op_amp()))
    } else {
        node.semiconductor_settings()
            .map(Model::Semiconductor)
            .ok_or_else(|| "The component does not have a configurable analog model.".into())
    }
}

fn validate_action(args: &Args, fields: &[&str]) -> Result<(), String> {
    if let Some(key) = args
        .keys()
        .find(|key| !matches!(key.as_str(), "action" | "show") && !fields.contains(&key.as_str()))
    {
        return Err(format!(
            "`{key}` does not apply to this model library action."
        ));
    }
    Ok(())
}

// Lists a page in O(L + P) time for L libraries and P presets in a selected
// library, with O(page size) reply storage. Model parameter counts are fixed.
fn list(catalog: &Catalog, args: &Args) -> Result<(Value, Option<usize>), String> {
    let offset = index_or(args, "offset", 0)?;
    let limit = index_or(args, "limit", 64)?.clamp(1, 128);
    let family = family(args)?;
    if let Some(name) = text(args, "library")? {
        let (index, library) = catalog.named(name).map_err(|error| error.to_string())?;
        let entries = library
            .presets
            .iter()
            .filter(|preset| family.is_none_or(|family| preset.model.family() == family));
        let total = entries.clone().count();
        let presets: Vec<_> = entries
            .skip(offset)
            .take(limit)
            .map(|preset| preset.model.write(&preset.name))
            .collect();
        return Ok((
            json!({
                "library": library_info(index, library), "total": total, "offset": offset, "presets": presets,
            }),
            Some(index),
        ));
    }
    if family.is_some() {
        return Err("Choose a library before filtering presets by family.".into());
    }
    let total = catalog.iter().count();
    let libraries: Vec<_> = catalog
        .iter()
        .enumerate()
        .skip(offset)
        .take(limit)
        .map(|(index, library)| library_info(index, library))
        .collect();
    let errors: Vec<_> = catalog
        .errors
        .iter()
        .take(64)
        .map(ToString::to_string)
        .collect();
    Ok((
        json!({"libraries": libraries, "total": total, "offset": offset,
        "load_errors": errors, "load_error_count": catalog.errors.len()}),
        None,
    ))
}

impl Workbench {
    pub(super) fn tool_model_library(&mut self, env: &Env<'_>, args: &Args) -> Reply {
        let show = args.get("show").map_or(Ok(false), |value| {
            value.as_bool().ok_or("`show` must be a boolean.")
        })?;
        if show && env.headless {
            return Err("Showing Model Libraries requires a window-attached session.".into());
        }
        let action = text(args, "action")?.unwrap_or("list");
        let catalog = &mut self.model_libraries.catalog;
        let (reply, library) = match action {
            "list" => {
                validate_action(args, &["library", "family", "offset", "limit"])?;
                list(catalog, args)?
            }
            "reload" => {
                validate_action(args, &[])?;
                self.model_libraries.reload();
                list(&self.model_libraries.catalog, args)?
            }
            "create" | "import" => {
                let index = if action == "create" {
                    validate_action(args, &["library"])?;
                    catalog.create(required_text(args, "library")?)
                } else {
                    validate_action(args, &["path"])?;
                    catalog.import(Path::new(required_text(args, "path")?))
                }
                .map_err(|error| error.to_string())?;
                (
                    json!({"library": library_info(index, catalog.get(index).unwrap())}),
                    Some(index),
                )
            }
            "export" => {
                validate_action(args, &["library", "path"])?;
                let (index, library) = catalog
                    .named(required_text(args, "library")?)
                    .map_err(|error| error.to_string())?;
                let path = required_text(args, "path")?;
                let destination = Path::new(path);
                if !destination.is_absolute() {
                    return Err("path must be absolute".into());
                }
                catalog
                    .export(index, destination)
                    .map_err(|error| error.to_string())?;
                (
                    json!({"library": library_info(index, library), "path": path}),
                    Some(index),
                )
            }
            "save_preset" => self.save_model_preset(args)?,
            "apply_preset" => self.apply_model_preset(args)?,
            _ => return Err(format!("Unknown model library action `{action}`.")),
        };
        if show {
            self.model_libraries.show_library(library);
        }
        Ok(reply)
    }

    fn save_model_preset(&mut self, args: &Args) -> Result<(Value, Option<usize>), String> {
        validate_action(
            args,
            &[
                "library",
                "name",
                "family",
                "preset_id",
                "revision",
                "component",
                "model",
            ],
        )?;
        let catalog = &self.model_libraries.catalog;
        let (index, library) = catalog
            .named(required_text(args, "library")?)
            .map_err(|error| error.to_string())?;
        let name = valid_name(required_text(args, "name")?)?;
        let requested_family = family(args)?;
        let existing = match (args.get("preset_id"), args.get("revision")) {
            (None, None) => None,
            (Some(_), Some(value)) => {
                let family = requested_family.ok_or("Revising a preset requires its `family`.")?;
                let existing = preset(library, family, preset_id(args)?)?.model;
                if value.as_u64() != Some(u64::from(existing.revision())) {
                    return Err(
                        "The preset revision changed. List the library before saving.".into(),
                    );
                }
                Some(existing)
            }
            _ => {
                return Err("Supply both `preset_id` and `revision` when revising a preset.".into());
            }
        };
        let model = match (args.get("component"), args.get("model")) {
            (Some(_), Some(_)) => return Err("Supply either `component` or `model`.".into()),
            (Some(component), None) => {
                let view = self.model_source_circuit()?;
                model_of(&view.nodes[node_index(component, view.nodes.len())?])?
            }
            (None, Some(raw)) => {
                let fields = raw.as_object().ok_or("`model` must be an object.")?;
                let model_family = family(fields)?
                    .or(requested_family)
                    .ok_or("Supply the model's `family`.")?;
                Model::read(raw, 0, 1, model_family)?
            }
            (None, None) => existing
                .or_else(|| requested_family.map(Family::default_model))
                .ok_or("Supply a `family`, `component`, or `model`.")?,
        };
        if requested_family.is_some_and(|family| family != model.family()) {
            return Err("The supplied model does not match the requested family.".into());
        }
        let library_name = library.name.clone();
        let saved = self
            .model_libraries
            .catalog
            .put_preset(index, existing, name, model)
            .map_err(|error| error.to_string())?;
        Ok((
            json!({"library": library_name, "preset": saved.write(name)}),
            Some(index),
        ))
    }

    fn model_source_circuit(&self) -> Result<&crate::circuit::Circuit, String> {
        if self.definition_tabs.active().is_some() {
            return Err(
                "Digital subcircuit definitions have no configurable analog models.".into(),
            );
        }
        Ok(self.visible_circuit())
    }

    fn apply_model_preset(&mut self, args: &Args) -> Result<(Value, Option<usize>), String> {
        validate_action(args, &["library", "family", "preset_id", "component"])?;
        self.root_editable()?;
        let circuit = self.model_source_circuit()?;
        let component = node_index(
            args.get("component").ok_or("Missing `component`.")?,
            circuit.nodes.len(),
        )?;
        let original = &circuit.nodes[component];
        let model_family = model_of(original)?.family();
        let family = family(args)?.ok_or("Applying a preset requires its `family`.")?;
        if family != model_family {
            return Err("The preset family does not match the component's model.".into());
        }
        let (index, library) = self
            .model_libraries
            .catalog
            .named(required_text(args, "library")?)
            .map_err(|error| error.to_string())?;
        let preset = preset(library, family, preset_id(args)?)?;
        let mut replacement = original.clone();
        match preset.model {
            Model::OpAmp(model) => replacement.analog.set_op_amp(model),
            Model::Semiconductor(model) => replacement.set_semiconductor_settings(model)?,
        }
        let changed = replacement != *original;
        let reply = json!({"library": library.name, "component": component, "changed": changed,
            "preset": preset.model.write(&preset.name)});
        if changed {
            self.edit_node(component, replacement);
            self.property = None;
            self.settle();
        }
        Ok((reply, Some(index)))
    }
}
