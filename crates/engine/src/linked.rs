//! A JSON transaction may refer to a track, clip or insert created earlier
//! in the same transaction. Project IDs stay concrete inside the engine.
use crate::{Batch, Edit, Id, Session, session::MAX_OPS};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

fn id_field(name: &str) -> bool {
    matches!(name, "track" | "clip" | "output" | "effect" | "source")
}
fn list_field(name: &str) -> bool {
    matches!(name, "tracks" | "clips")
}
fn resolve(value: &mut Value, ids: &[Option<Id>]) -> Result<()> {
    if let Some(object) = value.as_object() {
        ensure!(
            object.len() == 1,
            "an ID reference must contain only created_by"
        );
        let index = object
            .get("created_by")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .context("created_by must be a zero-based operation index")?;
        let id = ids
            .get(index)
            .context("created_by must reference an earlier operation")?
            .context("referenced operation did not create an object")?;
        *value = Value::from(id);
    }
    Ok(())
}

impl Session {
    /// Resolve IDs only in the fields that accept them. Each operation still
    /// goes through normal typed deserialization, editing and validation.
    pub fn apply_json(&mut self, batch: Batch<Value>) -> Result<Vec<Option<Id>>> {
        self.apply_ops(
            batch.ops.into_iter(),
            batch.label.as_deref(),
            batch.if_revision,
            batch.dry_run,
            |p, mut op, ids| {
                for (field, value) in op.as_object_mut().context("expected an operation")? {
                    if id_field(field) {
                        resolve(value, ids)?;
                    } else if list_field(field) {
                        for item in value.as_array_mut().context("expected an ID list")? {
                            resolve(item, ids)?;
                        }
                    }
                }
                serde_json::from_value::<Edit>(op)?.apply(p)
            },
        )
    }
}

pub fn edit_schema() -> Value {
    let mut schema = json!(schemars::schema_for!(Batch));
    let ops = &mut schema["properties"]["ops"];
    ops["minItems"] = json!(1);
    ops["maxItems"] = json!(MAX_OPS);
    schema["$defs"]["CreatedId"] = json!({
        "type":"object", "required":["created_by"], "additionalProperties":false,
        "description":"ID created by an earlier operation in this batch, indexed from zero.",
        "properties":{"created_by":{"type":"integer","minimum":0,"maximum":MAX_OPS-2}}
    });
    for edit in schema["$defs"]["Edit"]["oneOf"]
        .as_array_mut()
        .expect("Edit schema")
    {
        for (field, rule) in edit["properties"].as_object_mut().expect("Edit fields") {
            let target = if id_field(field) {
                rule
            } else if list_field(field) {
                &mut rule["items"]
            } else {
                continue;
            };
            *target = json!({"anyOf":[target.take(), {"$ref":"#/$defs/CreatedId"}]});
        }
    }
    schema
}
