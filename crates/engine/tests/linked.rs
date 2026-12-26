use nowdaw_engine::*;
use serde_json::{Value, json};

fn input(ops: Value) -> Batch<Value> {
    serde_json::from_value(json!({"ops":ops, "label":"Build section","if_revision":0})).unwrap()
}

#[test]
fn linked_track_clip_insert_and_group_share_one_preview_and_undo() {
    let mut s = Session::new(Project::default()).unwrap();
    let mut batch = input(json!([
        {"op":"add_track","voice":"keys","name":"One"},
        {"op":"midi","name":"Part","track":{"created_by":0},"beat":1,"length":4},
        {"op":"notes","clip":{"created_by":1},"notes":[{"key":60,"beat":0.0,"velocity":93,"length":1}]},
        {"op":"duplicate_track","track":{"created_by":0}},
        {"op":"add_effect","track":{"created_by":3},"kind":"compressor"},
        {"op":"sidechain","track":{"created_by":3},"effect":{"created_by":4},"source":{"created_by":0}},
        {"op":"group","tracks":[{"created_by":0},{"created_by":3}],"name":"Band"},
        {"op":"mix","track":{"created_by":6},"volume_db":-2.5}
    ]));
    batch.dry_run = true;
    let ids = s.apply_json(batch.clone()).unwrap();
    assert!(s.project().tracks.is_empty());
    assert!(!s.dirty());
    assert_eq!(s.revision(), 0);
    batch.dry_run = false;
    assert_eq!(s.apply_json(batch.clone()).unwrap(), ids);
    assert!(s.apply_json(batch).is_err());
    let p = s.project();
    let bus = ids[6].unwrap();
    assert_eq!(p.track(bus).unwrap().volume_db, -2.5);
    let copy = p.track(ids[3].unwrap()).unwrap();
    assert_eq!(copy.clips[0].notes()[0].key, 60);
    assert_eq!(copy.effects[0].sidechain, ids[0]);
    assert_eq!(Some(copy.effects[0].id), ids[4]);
    assert_eq!(copy.output, bus);
    assert_eq!(s.undo_label(), Some("Build section"));
    assert!(s.undo());
    assert!(!s.dirty() && s.project().tracks.is_empty());
}

#[test]
fn invalid_references_never_leak_partial_objects_or_consume_ids() {
    let mut s = Session::new(Project::default()).unwrap();
    for bad in [
        json!({"op":"mix","track":{"created_by":1}}),
        json!({"op":"mix","track":{"created_by":2}}),
        json!({"op":"mix","track":{"created_by":0,"other":2}}),
        json!({"op":"mix","track":{"created_by":-1}}),
        json!({"op":"mix","track":{"created_by":0},"pan":{"created_by":0}}),
        json!({"op":"clip","clip":{"created_by":0},"gain_db":0}),
        json!({"op":"group","tracks":[{"created_by":0},{"created_by":32}],"name":"Bad"}),
    ] {
        let b = input(json!([
            {"op":"add_track","voice":"keys","name":"One"},
            {"op":"mix","track":{"created_by":0},"volume_db":-1},
            bad
        ]));
        let err = s.apply_json(b).unwrap_err();
        assert!(format!("{err:#}").contains("operation 3"));
        assert!(s.project().tracks.is_empty() && !s.dirty());
        assert!(s.undo_label().is_none());
    }
    let ids = s
        .apply_json(input(
            json!([{"op":"add_track","voice":"keys","name":"Done"}]),
        ))
        .unwrap();
    assert_eq!(ids, vec![Some(2)]);
}

#[test]
fn agent_schema_only_allows_references_in_id_positions() {
    let schema = edit_schema();
    let edits = schema["$defs"]["Edit"]["oneOf"].as_array().unwrap();
    let fields = |op| {
        &edits
            .iter()
            .find(|e| e["properties"]["op"]["const"] == op)
            .unwrap()["properties"]
    };
    assert_eq!(
        fields("group")["tracks"]["items"]["anyOf"][1]["$ref"],
        "#/$defs/CreatedId"
    );
    assert_eq!(
        fields("mix")["track"]["anyOf"][1]["$ref"],
        "#/$defs/CreatedId"
    );
    assert!(fields("mix")["volume_db"].get("anyOf").is_none());
    assert_eq!(schema["properties"]["ops"]["maxItems"], 4096);
}

#[test]
fn midi_input_is_validated_and_routed_in_an_agent_transaction() {
    let mut s = Session::new(Project::default()).unwrap();
    let route = |voice: &str, channel: u8| {
        input(json!([
            {"op":"add_track","voice":voice,"name":"Part"},
            {"op":"mix","track":{"created_by":0},"armed":true,"midi_channel":channel}
        ]))
    };
    assert!(s.apply_json(route("audio", 1)).is_err());
    assert!(s.apply_json(route("keys", 17)).is_err());
    assert!(s.project().tracks.is_empty());
    s.apply_json(route("drums", 10)).unwrap();
    let mut data = vec![];
    write_project(s.project(), &mut data).unwrap();
    let project = read_project(&mut data.as_slice()).unwrap();
    assert_eq!(project.tracks[0].midi_channel, 10);
    assert!(project.tracks[0].armed);
    assert!(s.undo());
    assert!(s.project().tracks.is_empty());
}
