#![cfg(not(target_arch = "wasm32"))]
use nowdaw_engine::{Project, decode_audio, midi};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
#[test]
fn stdio_agent_validates_edits_and_renders_a_real_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_nowdaw"))
        .args(["agent", "--dir"])
        .arg(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let requests = [
        json!({"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
        json!({"method":"tools/list"}),
        json!({"method":"tools/call","params":{"name":"apply","arguments":{"ops":[{"op":"add_track","voice":"bass","name":"Bass"}]}}}),
        json!({"method":"apply","params":{"if_revision":0,"ops":[{"op":"delete_track","track":2}]}}),
        json!({"method":"apply","params":{"if_revision":1,"ops":[{"op":"midi","name":"Pulse","beat":0.0,"length":4.0,"track":2,"notes":[{"key":45,"beat":0.0,"length":1.0,"velocity":105}]}]}}),
        json!({"method":"save","params":{"file":"session.now"}}),
        json!({"method":"save","params":{"file":"session.now"}}),
        json!({"method":"save","params":{"file":"../escape.now"}}),
        json!({"method":"render","params":{"file":"track.wav","rate":44100,"tail":0}}),
        json!({"method":"export_midi","params":{"file":"midi.mid"}}),
        json!({"method":"inspect","params":{"notes":false}}),
        json!({"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"studio","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}}}),
    ];
    let writer = std::thread::spawn(move || {
        writeln!(pipe, "bad-json").unwrap();
        writeln!(
            pipe,
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .unwrap();
        for (id, mut msg) in requests.into_iter().enumerate() {
            msg["id"] = json!(id);
            msg["jsonrpc"] = json!("2.0");
            writeln!(pipe, "{msg}").unwrap();
        }
    });
    let response = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(response.status.success());
    let replies: Vec<Value> = String::from_utf8(response.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 13);
    assert_eq!(replies[0]["error"]["code"], -32700);
    let r = &replies[1..];
    assert_eq!(r[0]["result"]["protocolVersion"], "2025-11-25");
    assert!(
        r[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "apply")
    );
    assert_eq!(r[2]["result"]["structuredContent"]["created"][0], 2);
    assert!(
        r[3]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("revision conflict")
    );
    assert_eq!(r[4]["result"]["revision"], 2);
    assert_eq!(r[5]["result"]["dirty"], false);
    assert!(r[6].get("error").is_some());
    assert!(r[7].get("error").is_some());
    assert_eq!(r[8]["result"]["frames"], 88200);
    assert_eq!(
        r[10]["result"]["project"]["tracks"][0]["clips"][0]["note_count"],
        1
    );
    assert_eq!(r[11]["result"]["resultType"], "complete");
    let file = |s: &str| std::fs::read(dir.path().join(s)).unwrap();
    let wav = decode_audio("track.wav", file("track.wav")).unwrap();
    assert!(wav.frames.iter().flatten().any(|s| s.abs() > 0.05));
    let p = nowdaw::storage::load(&dir.path().join("session.now")).unwrap();
    let mut q = Project::default();
    midi::import(&mut q, "midi.mid", &file("midi.mid"), 0.).unwrap();
    assert_eq!(q.tracks[0].clips[0].notes(), p.tracks[0].clips[0].notes());
}

#[test]
fn documented_json_lines_work_in_a_fresh_agent_workspace() {
    use nowdaw::agent::{Access, Agent};
    use nowdaw_engine::Session;
    let dir = tempfile::tempdir().unwrap();
    let mut agent = Agent::new(dir.path()).unwrap();
    let mut session = Session::new(Project::default()).unwrap();
    let requests = include_str!("../docs/agents.md")
        .split_once("```jsonl\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    for line in requests.lines() {
        let request = serde_json::from_str(line).unwrap();
        let reply = agent
            .respond(request, Access::headless(&mut session))
            .unwrap();
        assert!(reply.get("error").is_none(), "{reply}");
    }
    assert_eq!(session.revision(), 2);
    assert!(!session.dirty());
    for name in ["Piano.now", "Piano.wav"] {
        assert!(dir.path().join(name).metadata().unwrap().len() > 40);
    }
}

#[test]
fn preview_analysis_and_audio_use_a_temporary_transaction_and_its_tempo_bounds() {
    use nowdaw::agent::{Access, Agent};
    use nowdaw_engine::Session;
    let dir = tempfile::tempdir().unwrap();
    let mut a = Agent::new(dir.path()).unwrap();
    let mut s = Session::new(Project::default()).unwrap();
    let mut run = |method: &str, params: Value| {
        a.respond(
            json!({"jsonrpc":"2.0","id":9,"method":method,"params":params}),
            Access::headless(&mut s),
        )
        .unwrap()
    };
    let ops = json!([
        {"op":"project","bpm":60.0},
        {"op":"add_track","voice":"keys","name":"Preview"},
        {"op":"midi","name":"Test","track":{"created_by":1},"beat":0.0,"length":2.0,"notes":[{"key":60,"velocity":105,"length":1.0,"beat":0.0}]}
    ]);
    let settings = json!({"preview_ops":ops,"if_revision":0,"rate":48000,"tail":0.0});
    let levels = run("analyze", settings.clone());
    assert_eq!(levels["result"]["frames"], 96000, "{levels}");
    assert!(levels["result"]["peak"][0].as_f64().unwrap() > 0.01);
    assert_eq!(levels["result"]["preview_created"], json!([null, 2, 3]));
    let mut render = settings;
    render["file"] = json!("option.wav");
    let audio = run("render", render);
    assert_eq!(audio["result"]["frames"], 96000, "{audio}");
    assert_eq!(audio["result"]["preview_created"], json!([null, 2, 3]));
    let wave = decode_audio(
        "option.wav",
        std::fs::read(dir.path().join("option.wav")).unwrap(),
    )
    .unwrap();
    assert_eq!(wave.frames.len(), 96000);
    assert!(wave.frames.iter().flatten().any(|x| x.abs() > 0.01));
    assert!(
        run(
            "render",
            json!({"preview_ops":[{"op":"mix","track":44,"volume_db":0}],"file":"fail.wav"})
        )
        .get("error")
        .is_some()
    );
    assert!(!dir.path().join("fail.wav").exists());
    let current = run("inspect", json!({}));
    assert_eq!(current["result"]["project"]["tracks"], json!([]));
    assert_eq!(current["result"]["revision"], 0);
    assert_eq!(current["result"]["dirty"], false);
    assert!(!s.undo());
}
