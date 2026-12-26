//! Local JSON-RPC and MCP tools over stdio. No listener or agent is started by default.
pub(crate) mod review;
use crate::{
    audio::Audio,
    plugins::{Library, Rack},
    storage,
};
use anyhow::{Context, Result, bail, ensure};
use nowdaw_engine::{dsp::*, *};
use review::Review;
use serde_json::{Value as V, json};
use std::{
    io::{self, BufRead, Write},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
};

const CURRENT: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const INSTRUCTIONS: &str = "Inspect first. Times are quarter-note beats from zero. Track 0 means master for inserts. Use if_revision from inspect to reject stale edits. A batch is atomic. Created IDs are returned in operation order. Paths are simple file names in the configured workspace. Audio devices and external code cannot be opened by tools.";

pub struct Agent {
    folder: PathBuf,
    pub saved: Option<PathBuf>,
    pub(crate) review: Option<Review>,
    cancel: Arc<AtomicBool>,
}
pub struct Access<'a> {
    pub session: &'a mut Session,
    pub audio: Option<&'a mut Audio>,
    pub editor: Option<&'a mut dyn EditorView>,
    pub recording: bool,
    pub editing: bool,
    pub library: Option<&'a Library>,
}
impl<'a> Access<'a> {
    pub fn headless(session: &'a mut Session) -> Self {
        Self {
            session,
            audio: None,
            editor: None,
            recording: false,
            editing: false,
            library: None,
        }
    }
}
/// Only the live editor implements these methods. A snapshot used for file
/// work cannot move the selection or change a user's transport.
pub trait EditorView {
    fn selection(&self) -> V;
    fn focus(&mut self, project: &Project, target: &V) -> Result<()>;
}
fn tool(name: &str, description: &str, properties: V, required: &[&str]) -> V {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
}
pub fn tools(live: bool) -> Vec<V> {
    let file = json!({"type":"string","description":"File name only, within the agent workspace"});
    let guard = json!({"type":"integer","minimum":0});
    let dest =
        json!({"file":file,"overwrite":{"type":"boolean","default":false},"if_revision":guard});
    let mut batch = edit_schema();
    if live {
        batch["properties"]["review"] = json!({"type":"boolean","default":false,"description":"Offer this batch in the desktop A/B review. The project stays unchanged until the user accepts. Do not combine with dry_run. Check review_status for the decision."});
    }
    let mut list = vec![
        tool(
            "inspect",
            "Return session state, IDs and revision. Filter by track or arrangement clip. Set notes to false for a compact overview.",
            json!({"notes":{"type":"boolean","default":true},"track":{"type":"integer","minimum":1},"clip":{"type":"integer","minimum":1},"if_revision":guard}),
            &[],
        ),
        json!({"name":"apply","description":"Apply an atomic batch as one undo step. Use {\"created_by\":0} for the ID created by the first operation, 1 for the second, etc. dry_run previews IDs without edits.","inputSchema":batch}),
        tool(
            "undo",
            "Undo the last edit.",
            json!({"if_revision":guard}),
            &[],
        ),
        tool(
            "redo",
            "Redo the most recently undone edit.",
            json!({"if_revision":guard}),
            &[],
        ),
        tool(
            "import",
            "Import local audio or Standard MIDI into the project.",
            json!({"file":file,"track":{"type":"integer"},"beat":{"type":"number","minimum":0},"if_revision":guard}),
            &["file"],
        ),
        tool(
            "bounce_track",
            "Render source and inserts to a new audio track and mute the original. Mixer controls and automation stay editable. One undo step.",
            json!({"track":{"type":"integer","minimum":1},"rate":{"type":"integer","minimum":8000,"maximum":384000},"tail":{"type":"number","minimum":0,"maximum":60},"if_revision":guard}),
            &["track"],
        ),
        tool(
            "consolidate",
            "Join unmuted clips into one region per track, preserving MIDI notes and printing audio before inserts. Original audio stays in Project Media.",
            json!({"clips":{"type":"array","minItems":1,"items":{"type":"integer","minimum":1}},"rate":{"type":"integer","minimum":8000,"maximum":384000},"if_revision":guard}),
            &["clips"],
        ),
        tool(
            "stretch_audio",
            "Set an audio clip's length in beats and shift its pitch in semitones independently. Both length ratio and combined stretch must be 25–400%. Keeps the original media. Undoable.",
            json!({"clip":{"type":"integer","minimum":1},"length":{"type":"number","minimum":MIN_BEAT,"maximum":MAX_BEAT},"pitch":{"type":"number","minimum":-12,"maximum":12,"default":0},"if_revision":guard}),
            &["clip"],
        ),
        tool(
            "save",
            "Save a self-contained .now project.",
            dest.clone(),
            &["file"],
        ),
        tool(
            "export_midi",
            "Export all unmuted MIDI clips to a .mid file.",
            dest.clone(),
            &["file"],
        ),
    ];
    let mut render = dest;
    render["preview_ops"] = json!({"type":"array","minItems":1,"maxItems":4096,"items":{"type":"object"},"description":"Optional operations in apply.ops format. Render or measure this temporary edit without changing the session."});
    render["rate"] = json!({"type":"integer","minimum":8000,"maximum":384000});
    render["format"] = json!({"enum":["pcm16","pcm24","float32"]});
    render["tail"] = json!({"type":"number","minimum":0,"maximum":60});
    render["track"] = json!({"type":"integer","minimum":1,"description":"Solo a specific track, keeping the project timeline"});
    render["pre_master"] =
        json!({"type":"boolean","description":"Bypass master gain and inserts","default":false});
    render["range"] = json!({"type":"object","properties":{"start":{"type":"number","minimum":0},"end":{"type":"number","minimum":0}},"required":["start","end"],"additionalProperties":false});
    let mut analyze = render.clone();
    if let Some(fields) = analyze.as_object_mut() {
        for name in ["file", "overwrite", "format"] {
            fields.remove(name);
        }
    }
    analyze["target_lufs"] = json!({"type":"number","minimum":-36,"maximum":-5,"default":-14});
    analyze["ceiling_dbtp"] = json!({"type":"number","minimum":-24,"maximum":0,"default":-1});
    list.push(tool("analyze","Measure integrated loudness, loudness range, true and sample peaks, RMS, correlation, DC offset and over-range frames. Returns optional match_gain_db for render. Peak, RMS and DC arrays are linear.", analyze,&[]));
    render["gain_db"] = json!({"type":"number","minimum":-96,"maximum":36,"default":0,"description":"Constant gain after the master chain, before dithering"});
    list.push(tool(
        "render",
        "Bounce a stereo .wav with mixer, automation and effects. Defaults to 48 kHz, 24-bit.",
        render,
        &["file"],
    ));
    if live {
        list.push(tool("review_status","Read the latest desktop review ID and status (idle, pending, accepted, declined or expired). Only the user can decide.",json!({}),&[]));
        list.push(tool(
            "selection",
            "Read live track, clip and note selection, editor pane, grid and playhead. Note indices start at zero.",
            json!({}),
            &[],
        ));
        list.push(tool(
            "focus",
            "Show a track or clip in the editor without modifying the project or playback. Supply a clip to select its note indices. Track 0 opens the master.",
            json!({
                "track":{"type":"integer","minimum":0},
                "clip":{"type":"integer","minimum":1},
                "notes":{"type":"array","items":{"type":"integer","minimum":0}},
                "pane":{"enum":["editor","mixer","devices"]},
                "if_revision":guard
            }),
            &[],
        ));
        list.push(tool(
            "transport",
            "Inspect or change live playback. Recording always requires user action.",
            json!({"beat":{"type":"number","minimum":0},"playing":{"type":"boolean"}}),
            &[],
        ));
    }
    list
}
// The batch uses serde's tagged enum. Check each scalar tool against the same
// field names and limits that the client discovers through tools/list.
fn validate_arguments(method: &str, args: &V) -> Result<()> {
    if method == "apply" {
        return Ok(());
    }
    static INTERFACE: OnceLock<Vec<V>> = OnceLock::new();
    let tools = INTERFACE.get_or_init(|| tools(true));
    let schema = &tools
        .iter()
        .find(|t| t["name"] == method)
        .context("unknown tool")?["inputSchema"];
    for key in schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
    {
        ensure!(args.get(key).is_some(), "missing {key}");
    }
    for (name, value) in args.as_object().context("expected object")? {
        let rule = schema["properties"]
            .get(name)
            .with_context(|| format!("unexpected argument {name}"))?;
        if let Some(choices) = rule["enum"].as_array() {
            ensure!(choices.contains(value), "invalid {name}");
            continue;
        }
        let valid = match rule["type"].as_str() {
            Some("integer") => value.is_u64(),
            Some("number") => value.is_number(),
            Some("string") => value.is_string(),
            Some("boolean") => value.is_boolean(),
            Some("object") => value.is_object(),
            Some("array") if name == "preview_ops" => value
                .as_array()
                .is_some_and(|a| (1..=4096).contains(&a.len()) && a.iter().all(V::is_object)),
            Some("array") => value.as_array().is_some_and(|a| {
                let min = rule["items"]["minimum"].as_u64().unwrap_or(0);
                a.len() >= rule["minItems"].as_u64().unwrap_or(0) as usize
                    && a.iter().all(|v| v.as_u64().is_some_and(|id| id >= min))
            }),
            _ => false,
        };
        ensure!(valid, "invalid type for {name}");
        if let Some(v) = value.as_f64() {
            ensure!(
                rule["minimum"].as_f64().is_none_or(|m| v >= m)
                    && rule["maximum"].as_f64().is_none_or(|m| v <= m),
                "{name} outside supported range"
            );
        }
    }
    Ok(())
}
impl Agent {
    pub fn new(folder: impl AsRef<Path>) -> Result<Self> {
        let folder = folder.as_ref().canonicalize()?;
        ensure!(folder.is_dir(), "the agent workspace must be a directory");
        Ok(Self {
            folder,
            saved: None,
            review: None,
            cancel: Default::default(),
        })
    }
    fn path(&self, name: &str, extensions: &[&str]) -> Result<PathBuf> {
        let path = Path::new(name);
        ensure!(
            matches!(
                path.components().collect::<Vec<_>>().as_slice(),
                [Component::Normal(_)]
            ) && !name.contains(['/', '\\', ':'])
                && !name.starts_with('.'),
            "use a simple file name in the agent workspace"
        );
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            extensions.contains(&ext.as_str()),
            "unsupported file extension"
        );
        let path = self.folder.join(name);
        ensure!(!path.is_symlink(), "symbolic links are unsupported");
        Ok(path)
    }
    fn execute(&mut self, method: &str, mut args: V, access: &mut Access<'_>) -> Result<V> {
        ensure!(args.is_object(), "expected an object for arguments");
        validate_arguments(method, &args)?;
        let s = &mut *access.session;
        if method == "review_status" {
            return Ok(self
                .review
                .as_ref()
                .context("requires the live desktop editor")?
                .status(s.revision()));
        }
        if matches!(method, "selection" | "focus") {
            let editor = access
                .editor
                .as_mut()
                .context("requires the live desktop editor")?;
            if method == "focus" {
                ensure!(
                    !access.recording && !access.editing,
                    "recording or editing in progress"
                );
                s.check_revision(args["if_revision"].as_u64())?;
                editor.focus(s.project(), &args)?;
            }
            let mut view = editor.selection();
            view["revision"] = json!(s.revision());
            view["recording"] = json!(access.recording);
            view["editing"] = json!(access.editing || s.in_gesture());
            if let Some(audio) = &access.audio {
                view["beat"] = json!(audio.client.beat());
                view["playing"] = json!(audio.client.playing());
            }
            return Ok(view);
        }
        if method == "inspect" {
            if let Some(revision) = args["if_revision"].as_u64() {
                s.check_revision(Some(revision))?;
            }
            let p = s.project();
            let compact = args["notes"] == false;
            let mut summary = p.clone();
            let clip_id = args["clip"].as_u64();
            let track_id = args["track"].as_u64();
            let owner = clip_id.map(|c| p.owner(c)).transpose()?;
            if let Some(id) = track_id.or(owner) {
                p.track(id)?;
                ensure!(
                    owner.is_none_or(|t| t == id),
                    "clip belongs to another track"
                );
                summary.tracks.retain(|t| t.id == id);
                if let Some(clip) = clip_id {
                    summary.tracks[0].clips.retain(|c| c.id == clip);
                    summary.tracks[0].takes = Default::default();
                }
            }
            for insert in summary
                .master_fx
                .iter_mut()
                .chain(summary.tracks.iter_mut().flat_map(|t| t.effects.iter_mut()))
            {
                if let Some(ext) = &mut insert.external {
                    ext.state = None;
                }
            }
            if compact {
                for track in &mut summary.tracks {
                    for clip in track.clips.iter_mut().chain(
                        Arc::make_mut(&mut track.takes)
                            .iter_mut()
                            .flat_map(|set| &mut set.passes),
                    ) {
                        if let Content::Midi {
                            notes, controllers, ..
                        } = &mut clip.content
                        {
                            *notes = Default::default();
                            *controllers = Default::default();
                        }
                    }
                }
            }
            let mut project = serde_json::to_value(summary)?;
            for (id, sample) in &p.assets {
                project["assets"][id.to_string()]["seconds"] = json!(sample.seconds());
            }
            if compact {
                for (i, t) in p
                    .tracks
                    .iter()
                    .filter(|t| track_id.or(owner).is_none_or(|id| id == t.id))
                    .enumerate()
                {
                    for (s, set) in t.takes.iter().filter(|_| clip_id.is_none()).enumerate() {
                        for (j, pass) in set.passes.iter().enumerate() {
                            let c = &mut project["tracks"][i]["takes"][s]["passes"][j];
                            if let Some(content) = c["content"].as_object_mut()
                                && content.remove("notes").is_some()
                            {
                                c["note_count"] = json!(pass.notes().len());
                                c["controller_count"] = json!(pass.controllers().len());
                            }
                        }
                    }
                    for (j, clip) in t
                        .clips
                        .iter()
                        .filter(|c| clip_id.is_none_or(|id| id == c.id))
                        .enumerate()
                    {
                        let c = &mut project["tracks"][i]["clips"][j];
                        if let Some(content) = c["content"].as_object_mut()
                            && content.remove("notes").is_some()
                        {
                            c["note_count"] = json!(clip.notes().len());
                            c["controller_count"] = json!(clip.controllers().len());
                        }
                    }
                }
            }
            return Ok(
                json!({"project":project,"revision":s.revision(),"dirty":s.dirty(),"end":p.end(),"recording":access.recording,"editing":access.editing}),
            );
        }
        ensure!(!access.recording, "recording in progress");
        if access.editing
            && matches!(
                method,
                "apply"
                    | "undo"
                    | "redo"
                    | "import"
                    | "consolidate"
                    | "stretch_audio"
                    | "bounce_track"
            )
        {
            anyhow::bail!("an edit dialog is open in the studio, retry after it closes");
        }
        if method == "apply" {
            let review = args.as_object_mut().unwrap().remove("review");
            if review.is_some() {
                ensure!(
                    self.review.is_some(),
                    "review requires the live desktop editor"
                );
            }
            let review = review
                .map(serde_json::from_value::<bool>)
                .transpose()?
                .unwrap_or(false);
            let b: Batch<V> = serde_json::from_value(args)?;
            if review {
                return self
                    .review
                    .as_mut()
                    .context("requires the live desktop editor")?
                    .propose(s, b);
            }
            let dry_run = b.dry_run;
            let created = s.apply_json(b)?;
            return Ok(json!({"created":created,"dry_run":dry_run,"revision":s.revision()}));
        }
        let guard = args
            .get("if_revision")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?;
        s.check_revision(guard)?;
        let file = || args["file"].as_str().context("missing file name");
        let overwrite = args["overwrite"].as_bool().unwrap_or(false);
        match method {
            "undo" => ensure!(s.undo(), "nothing to undo"),
            "redo" => ensure!(s.redo(), "nothing to redo"),
            "import" => {
                let name = file()?;
                let path = self.path(name, &[AUDIO_EXTS, MIDI_EXTS].concat())?;
                let bytes = storage::read_media(&path)?;
                let beat = args["beat"].as_f64().unwrap_or(0.);
                let track = args["track"].as_u64();
                let ids = s.edit("Import", |p| import_file(p, name, bytes, beat, track))?;
                return Ok(json!({"clips":ids,"revision":s.revision()}));
            }
            "save" => {
                let path = self.path(file()?, &["now"])?;
                storage::save(&path, s.project(), overwrite)?;
                self.saved = Some(path);
                s.mark_saved();
            }
            "consolidate" => {
                let clips: Vec<Id> = serde_json::from_value(args["clips"].clone())?;
                let rate = args["rate"].as_u64().unwrap_or(48000) as u32;
                let ids = s.edit("Consolidate clips", |p| {
                    consolidate(p, &clips, rate, |_| !self.cancel.load(Relaxed))
                })?;
                return Ok(json!({"clips":ids,"revision":s.revision()}));
            }
            "stretch_audio" => {
                let clip = args["clip"].as_u64().context("missing clip")?;
                let length = args["length"]
                    .as_f64()
                    .unwrap_or(s.project().clip(clip)?.length);
                let pitch = args["pitch"].as_f64().unwrap_or(0.);
                let asset = s.edit("Time & pitch", |p| {
                    stretch_audio(p, clip, length, pitch, |_| !self.cancel.load(Relaxed))
                })?;
                return Ok(json!({"asset":asset,"clip":clip,"revision":s.revision()}));
            }
            "bounce_track" => {
                let track = args["track"].as_u64().context("missing track")?;
                let rate = args["rate"].as_u64().unwrap_or(48000) as u32;
                let tail = args["tail"].as_f64().unwrap_or(2.);
                let mut rack = Rack::from_library(access.library.cloned().unwrap_or_default());
                let clip = s.edit("Bounce in place", |p| {
                    bounce_track(
                        p,
                        track,
                        rate,
                        tail,
                        |p, sr| rack.compile(p, sr),
                        |_| !self.cancel.load(Relaxed),
                    )
                })?;
                return Ok(
                    json!({"track":s.project().owner(clip)?,"clip":clip,"revision":s.revision()}),
                );
            }
            "render" | "analyze" => {
                let mut options = Bounce::default();
                if let Some(rate) = args.get("rate") {
                    options.rate = serde_json::from_value(rate.clone())?;
                }
                if let Some(format) = args.get("format") {
                    options.format = serde_json::from_value(format.clone())?;
                }
                if let Some(tail) = args.get("tail") {
                    options.tail = serde_json::from_value(tail.clone())?;
                }
                if let Some(range) = args.get("range") {
                    options.range = serde_json::from_value(range.clone())?;
                }
                let mut preview_created = None;
                let mut p = if let Some(ops) = args["preview_ops"].as_array() {
                    let mut branch = s.fork();
                    preview_created = Some(branch.apply_json(Batch {
                        ops: ops.clone(),
                        if_revision: guard,
                        label: None,
                        dry_run: false,
                    })?);
                    branch.into_project()
                } else {
                    s.project().clone()
                };
                if options.range.is_none() {
                    options.range = Some(Region {
                        start: 0.,
                        end: p.end(),
                    });
                }
                let (_, frames) = options.bounds(&p)?;
                if let Some(track) = args["track"].as_u64() {
                    p.isolate(track, true)?;
                }
                if args["pre_master"] == true {
                    p.master_db = 0.;
                    p.master_fx.clear();
                }
                let mut rack = Rack::from_library(access.library.cloned().unwrap_or_default());
                let mut graph = rack.compile(&p, options.rate)?;
                let progress = |_: f32| !self.cancel.load(Relaxed);
                if method == "analyze" {
                    let target = args["target_lufs"].as_f64().unwrap_or(-14.);
                    let ceiling = args["ceiling_dbtp"].as_f64().unwrap_or(-1.);
                    let analysis = options.analyze(&mut graph, progress)?;
                    let mut result = json!(analysis);
                    result["revision"] = json!(s.revision());
                    if let Some(created) = preview_created {
                        result["preview_created"] = json!(created);
                    }
                    result["max_dbtp"] = json!(analysis.max_dbtp());
                    result["match_gain_db"] = json!(analysis.match_gain(target, ceiling)?);
                    return Ok(result);
                }
                let path = self.path(file()?, &["wav"])?;
                let gain = args["gain_db"].as_f64().unwrap_or(0.);
                storage::bounce(&path, &mut graph, options, gain, overwrite, progress)?;
                let mut result = json!({"file":file()?,"frames":frames,"rate":options.rate,"gain_db":gain,"revision":s.revision()});
                if let Some(created) = preview_created {
                    result["preview_created"] = json!(created);
                }
                return Ok(result);
            }
            "export_midi" => {
                let path = self.path(file()?, MIDI_EXTS)?;
                let data = midi::export(s.project())?;
                storage::atomic(&path, overwrite, |out| Ok(out.write_all(&data)?))?;
            }
            "transport" => {
                let audio = access
                    .audio
                    .as_deref_mut()
                    .context("transport requires desktop --stdio mode")?;
                if args.get("beat").is_some() || args.get("playing").is_some() {
                    let beat = args["beat"].as_f64().unwrap_or_else(|| audio.client.beat());
                    ensure!(beat >= 0., "invalid seek position");
                    let play = args["playing"]
                        .as_bool()
                        .unwrap_or_else(|| audio.client.playing());
                    audio.client.transport(beat, play, None)?;
                }
                return Ok(json!({"beat":audio.client.beat(),"playing":audio.client.playing()}));
            }
            _ => bail!("unknown tool {method}"),
        }
        Ok(json!({"revision":s.revision(),"dirty":s.dirty()}))
    }
    pub fn respond(&mut self, request: V, mut access: Access<'_>) -> Option<V> {
        let id = request.get("id").cloned().unwrap_or(V::Null);
        if request["jsonrpc"] != "2.0" || !(id.is_null() || id.is_string() || id.is_number()) {
            return Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid JSON-RPC request"}}),
            );
        }
        let err = |code: i32, message: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
        let Some(method) = request["method"].as_str() else {
            return Some(err(-32600, "Missing method"));
        };
        let args = request.get("params").cloned().unwrap_or_else(|| json!({}));
        let meta = &args["_meta"];
        let modern = meta
            .get("io.modelcontextprotocol/protocolVersion")
            .and_then(V::as_str);
        let versions = std::iter::once(CURRENT).chain(LEGACY).collect::<Vec<_>>();
        let info = json!({"name":"nowdaw","version":env!("CARGO_PKG_VERSION")});
        if let Some(v) = modern
            && v != CURRENT
        {
            let mut e = err(-32022, "Unsupported protocol version");
            e["error"]["data"] = json!({"supported":versions,"requested":v});
            return Some(e);
        }
        let reply = request.get("id").is_some();
        let live = access.audio.is_some();
        let mut result = match method {
            "initialize" => {
                let requested = args["protocolVersion"].as_str().unwrap_or("");
                let version = if LEGACY.contains(&requested) {
                    requested
                } else {
                    LEGACY[0]
                };
                json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":info,"instructions":INSTRUCTIONS})
            }
            "server/discover" => {
                json!({"supportedVersions":versions,"capabilities":{"tools":{}},"instructions":INSTRUCTIONS})
            }
            "ping" => json!({}),
            "notifications/initialized" | "notifications/cancelled" => return None,
            "tools/list" | "schema" => json!({"tools":tools(live)}),
            "tools/call" => {
                let Some(name) = args["name"].as_str() else {
                    return reply.then(|| err(-32602, "Missing tool name"));
                };
                let params = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match self.execute(name, params, &mut access) {
                    Ok(value) => {
                        json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value,"isError":false})
                    }
                    Err(e) => {
                        json!({"content":[{"type":"text","text":format!("{e:#}")}],"isError":true})
                    }
                }
            }
            "inspect" | "apply" | "undo" | "redo" | "import" | "save" | "render" | "analyze"
            | "export_midi" | "transport" | "selection" | "focus" | "bounce_track"
            | "consolidate" | "stretch_audio" | "review_status" => {
                match self.execute(method, args.clone(), &mut access) {
                    Ok(v) => v,
                    Err(e) => return reply.then(|| err(-32602, &format!("{e:#}"))),
                }
            }
            _ => return reply.then(|| err(-32601, "Method not found")),
        };
        if modern.is_some() || method == "server/discover" {
            result["resultType"] = json!("complete");
            result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":info});
        }
        reply.then(|| json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

pub fn serve(mut respond: impl FnMut(V) -> Option<V>) -> Result<()> {
    serve_stream(io::stdin().lock(), io::stdout().lock(), &mut respond)
}

fn serve_stream(
    mut input: impl BufRead,
    mut output: impl Write,
    mut respond: impl FnMut(V) -> Option<V>,
) -> Result<()> {
    let mut line = Vec::new();
    const MAX: u64 = 8 * 1024 * 1024;
    loop {
        use std::io::Read;
        line.clear();
        let n = (&mut input).take(MAX + 1).read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        let response = if n > MAX as usize {
            if line.last() != Some(&b'\n') {
                input.skip_until(b'\n')?;
            }
            Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Request exceeds 8 MiB"}}),
            )
        } else {
            match serde_json::from_slice(&line) {
                Ok(v) => respond(v),
                Err(_) => Some(
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}}),
                ),
            }
        };
        if let Some(v) = response {
            serde_json::to_writer(&mut output, &v)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}
struct Completed {
    reply: Option<V>,
    saved: Option<PathBuf>,
    imported: Option<Project>,
    proposal: Option<Review>,
}
struct Pending {
    id: V,
    method: String,
    edit_label: Option<String>,
    revision: u64,
    checkpoint: Checkpoint,
    result: mpsc::Receiver<Completed>,
    out: mpsc::SyncSender<Option<V>>,
    cancel: Arc<AtomicBool>,
}
pub struct Live {
    pub agent: Agent,
    requests: mpsc::Receiver<(V, mpsc::SyncSender<Option<V>>)>,
    pending: Option<Pending>,
    ctx: eframe::egui::Context,
}
impl Live {
    #[cfg(test)]
    pub(crate) fn queued(dir: &Path, request: V) -> (Self, mpsc::Receiver<Option<V>>) {
        let (send, requests) = mpsc::sync_channel(1);
        let (out, recv) = mpsc::sync_channel(1);
        send.send((request, out)).unwrap();
        let mut agent = Agent::new(dir).unwrap();
        agent.review = Some(Review::default());
        (
            Self {
                agent,
                requests,
                pending: None,
                ctx: Default::default(),
            },
            recv,
        )
    }
    pub fn start(mut agent: Agent, ctx: eframe::egui::Context) -> Self {
        agent.review = Some(Review::default());
        let (tx, requests) = mpsc::sync_channel::<(V, mpsc::SyncSender<Option<V>>)>(1);
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let _ = serve(|v| {
                let (send, recv) = mpsc::sync_channel(1);
                tx.send((v, send)).ok()?;
                wake.request_repaint();
                recv.recv().ok()?
            });
        });
        Self {
            agent,
            requests,
            pending: None,
            ctx,
        }
    }
    pub fn operation(&self) -> Option<&str> {
        self.pending.as_ref().map(|p| p.method.as_str())
    }
    pub fn cancel_render(&self) {
        if let Some(p) = &self.pending {
            p.cancel.store(true, Relaxed);
        }
    }
    fn finish(&mut self, access: &mut Access<'_>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        let result = match pending.result.try_recv() {
            Ok(completed) => completed,
            Err(mpsc::TryRecvError::Empty) => {
                self.pending = Some(pending);
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                let _=pending.out.send(Some(json!({"jsonrpc":"2.0","id":pending.id,"error":{"code":-32603,"message":"Background job interrupted"}})));
                return;
            }
        };
        let mut reply = result.reply;
        if result.imported.is_some() || result.proposal.is_some() {
            let commit = || -> Result<()> {
                ensure!(!access.recording, "recording in progress");
                ensure!(
                    !access.editing,
                    "an edit dialog is open in the studio, retry after it closes"
                );
                access.session.check_revision(Some(pending.revision))?;
                if let Some(review) = result.proposal {
                    self.agent.review = Some(review);
                    return Ok(());
                }
                let project = result.imported.context("missing completed project")?;
                let label = match pending.method.as_str() {
                    "apply" => pending.edit_label.as_deref().unwrap_or("Agent edit"),
                    "bounce_track" => "Agent bounce",
                    "stretch_audio" => "Agent time & pitch",
                    "consolidate" => "Agent consolidate",
                    _ => "Agent import",
                };
                access.session.edit(label, |p| {
                    *p = project;
                    Ok(())
                })
            };
            if let Err(e) = commit()
                && let Some(r) = &mut reply
            {
                let message = format!("Could not commit {}: {e:#}", pending.method);
                if r["result"].get("content").is_some() {
                    r["result"]
                        .as_object_mut()
                        .unwrap()
                        .remove("structuredContent");
                    r["result"]["isError"] = json!(true);
                    r["result"]["content"] = json!([{"type":"text","text":message}]);
                } else {
                    *r = json!({"jsonrpc":"2.0","id":pending.id,"error":{"code":-32602,"message":message}});
                }
            }
        }
        if let Some(path) = result.saved {
            access.session.saved_checkpoint(pending.checkpoint);
            self.agent.saved = Some(path);
            if let Some(r) = &mut reply {
                if r["result"].get("structuredContent").is_some() {
                    r["result"]["structuredContent"]["dirty"] = json!(access.session.dirty());
                    r["result"]["content"][0]["text"] =
                        json!(r["result"]["structuredContent"].to_string());
                } else {
                    r["result"]["dirty"] = json!(access.session.dirty());
                }
            }
        }
        let _ = pending.out.send(reply);
    }
    pub fn poll(&mut self, mut access: Access<'_>) {
        access.editing |= self.agent.review.as_ref().is_some_and(Review::pending);
        if self.pending.is_some() {
            self.finish(&mut access);
            return;
        }
        let Ok((request, out)) = self.requests.try_recv() else {
            return;
        };
        let name = if request["method"] == "tools/call" {
            &request["params"]["name"]
        } else {
            &request["method"]
        };
        let method = name.as_str().unwrap_or("");
        if !matches!(
            method,
            "inspect"
                | "apply"
                | "analyze"
                | "render"
                | "save"
                | "import"
                | "export_midi"
                | "bounce_track"
                | "consolidate"
                | "stretch_audio"
        ) || (method != "inspect" && (access.recording || access.session.in_gesture()))
        {
            let _ = out.send(self.agent.respond(request, access));
            return;
        }
        let mut session = access.session.fork();
        let args = if request["method"] == "tools/call" {
            &request["params"]["arguments"]
        } else {
            &request["params"]
        };
        let edit_label = args["label"].as_str().map(str::to_owned);
        let recording = access.recording;
        let editing = access.editing;
        let library = access.library.cloned();
        let revision = session.revision();
        let (send, result) = mpsc::sync_channel(1);
        let mut agent = Agent {
            folder: self.agent.folder.clone(),
            saved: None,
            review: self.agent.review.as_ref().map(Review::summary),
            cancel: Default::default(),
        };
        let ctx = self.ctx.clone();
        self.pending = Some(Pending {
            id: request["id"].clone(),
            method: method.to_string(),
            edit_label,
            revision,
            checkpoint: session.checkpoint(),
            result,
            out,
            cancel: agent.cancel.clone(),
        });
        std::thread::spawn(move || {
            let reply = agent.respond(
                request,
                Access {
                    session: &mut session,
                    recording,
                    editing,
                    library: library.as_ref(),
                    audio: None,
                    editor: None,
                },
            );
            let imported = (session.revision() != revision).then(|| session.into_project());
            let _ = send.send(Completed {
                reply,
                saved: agent.saved,
                imported,
                proposal: agent.review.filter(|r| r.draft.is_some()),
            });
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn request(method: &str, params: V) -> V {
        json!({"jsonrpc":"2.0","id":9,"method":method,"params":params})
    }
    fn enqueue(dir: &Path, s: &mut Session, req: V) -> (Live, mpsc::Receiver<Option<V>>) {
        let (mut live, recv) = Live::queued(dir, req);
        live.poll(Access::headless(s));
        assert!(live.operation().is_some());
        (live, recv)
    }
    fn collect((mut live, recv): (Live, mpsc::Receiver<Option<V>>), s: &mut Session) -> V {
        let start = Instant::now();
        while live.operation().is_some() {
            assert!(start.elapsed() < Duration::from_secs(8));
            live.poll(Access::headless(s));
            std::thread::yield_now();
        }
        recv.try_recv().unwrap().unwrap()
    }
    fn rename(s: &mut Session, name: &str) {
        s.edit("Rename", |p| {
            p.name = name.into();
            Ok(())
        })
        .unwrap();
    }
    #[test]
    fn live_linked_edit_checks_its_snapshot_and_retains_the_undo_label() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new(Project::default()).unwrap();
        let args = json!({"label":"Make a track", "ops":[
            {"op":"add_track","voice":"audio","name":"In"},
            {"op":"mix","track":{"created_by":0},"pan":-0.2}
        ]});
        let req = request("tools/call", json!({"name":"apply","arguments":args}));
        let job = enqueue(dir.path(), &mut s, req.clone());
        rename(&mut s, "Newer name");
        let result = collect(job, &mut s);
        assert_eq!(result["result"]["isError"], true);
        assert!(result["result"].get("structuredContent").is_none());
        assert!(s.project().tracks.is_empty());
        let job = enqueue(dir.path(), &mut s, req);
        let result = collect(job, &mut s);
        assert_eq!(result["result"]["structuredContent"]["revision"], 2);
        assert_eq!(s.undo_label(), Some("Make a track"));
        assert_eq!(s.project().tracks[0].pan, -0.2);
        assert!(s.undo() && s.project().tracks.is_empty());
        assert_eq!(s.project().name, "Newer name");
    }

    #[test]
    fn inspect_filters_by_track_or_clip_and_respects_revision() {
        let dir = tempfile::tempdir().unwrap();
        let mut agent = Agent::new(dir.path()).unwrap();
        let mut s = Session::new(starter()).unwrap();
        let track = s.project().tracks[2].id;
        let wrong = s.project().tracks[0].id;
        let clip = s.project().tracks[2].clips.last().unwrap().id;
        let notes = s.project().clip(clip).unwrap().notes().len();
        let mut inspect = |args| {
            agent
                .respond(request("inspect", args), Access::headless(&mut s))
                .unwrap()
        };
        let small = inspect(json!({"clip":clip,"notes":false,"if_revision":0}));
        let tracks = small["result"]["project"]["tracks"].as_array().unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["id"], track);
        assert_eq!(tracks[0]["clips"].as_array().unwrap().len(), 1);
        let c = &tracks[0]["clips"][0];
        assert_eq!(c["id"], clip);
        assert_eq!(c["note_count"], notes);
        assert!(c["content"].get("notes").is_none());
        let all = inspect(json!({"track":track}));
        assert!(
            all["result"]["project"]["tracks"][0]["clips"]
                .as_array()
                .unwrap()
                .len()
                > 1
        );
        for args in [
            json!({"track":wrong,"clip":clip}),
            json!({"if_revision":1}),
            json!({"clip":0}),
        ] {
            assert!(inspect(args)["error"].is_object());
        }
    }

    #[test]
    fn background_save_marks_only_the_snapshot_clean() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new(Project::default()).unwrap();
        rename(&mut s, "First");
        let job = enqueue(
            dir.path(),
            &mut s,
            request("save", json!({"file":"session.now","if_revision":1})),
        );
        rename(&mut s, "Second");
        let r = collect(job, &mut s);
        assert_eq!(r["result"]["dirty"], true);
        assert_eq!(r["result"]["revision"], 1);
        assert_eq!(
            storage::load(&dir.path().join("session.now")).unwrap().name,
            "First"
        );
        assert_eq!(s.project().name, "Second");
        assert!(s.dirty() && s.undo());
        assert!(!s.dirty());
    }
    #[test]
    fn background_import_checks_the_revision_before_commit() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new(Project::default()).unwrap();
        fs::write(
            dir.path().join("keys.mid"),
            midi::export(&starter()).unwrap(),
        )
        .unwrap();
        let req = request(
            "tools/call",
            json!({"name":"import","arguments":{"file":"keys.mid"}}),
        );
        let job = enqueue(dir.path(), &mut s, req.clone());
        rename(&mut s, "Keep me");
        let r = collect(job, &mut s);
        assert_eq!(r["result"]["isError"], true);
        assert!(
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("revision conflict")
        );
        assert!(s.project().tracks.is_empty());
        assert_eq!(s.project().name, "Keep me");
        let job = enqueue(dir.path(), &mut s, req);
        let r = collect(job, &mut s);
        assert_eq!(r["result"]["structuredContent"]["revision"], s.revision());
        assert!(!s.project().tracks.is_empty());
        assert!(s.undo() && s.project().tracks.is_empty());
    }
    #[test]
    fn consolidate_checks_clip_ids_and_replies_with_the_new_selection() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new(starter()).unwrap();
        let track = s.project().tracks[2].id;
        let ids = s
            .project()
            .track(track)
            .unwrap()
            .clips
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>();
        let mut agent = Agent::new(dir.path()).unwrap();
        for bad in [
            json!([]),
            json!(false),
            json!([ids[0], "0"]),
            json!([ids[0], 999999]),
        ] {
            let r = agent
                .respond(
                    request("consolidate", json!({"clips":bad})),
                    Access::headless(&mut s),
                )
                .unwrap();
            assert_eq!(r["error"]["code"], -32602);
            assert_eq!(s.revision(), 0);
        }
        let job = enqueue(
            dir.path(),
            &mut s,
            request("consolidate", json!({"clips":ids})),
        );
        let reply = collect(job, &mut s);
        let id = reply["result"]["clips"][0].as_u64().unwrap();
        assert_eq!(s.project().owner(id).unwrap(), track);
        assert_eq!(s.project().track(track).unwrap().clips.len(), 1);
        assert!(s.undo());
        assert_eq!(s.project().track(track).unwrap().clips.len(), ids.len());
    }
    #[test]
    fn stretch_is_undoable_and_cannot_overwrite_concurrent_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new(starter()).unwrap();
        let clip = s
            .project()
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find(|c| !c.is_midi())
            .unwrap()
            .clone();
        let original = s.project().assets.len();
        let req = request(
            "tools/call",
            json!({"name":"stretch_audio","arguments":{"clip":clip.id,"length":clip.length*1.25}}),
        );
        let job = enqueue(dir.path(), &mut s, req.clone());
        rename(&mut s, "Later edit");
        let r = collect(job, &mut s);
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(s.project().name, "Later edit");
        assert_eq!(s.project().assets.len(), original);
        let job = enqueue(dir.path(), &mut s, req);
        let r = collect(job, &mut s);
        let result = &r["result"]["structuredContent"];
        assert_eq!(result["revision"], s.revision());
        assert_eq!(result["clip"], clip.id);
        assert_eq!(s.project().assets.len(), original + 1);
        assert_eq!(
            s.project().clip(clip.id).unwrap().length,
            clip.length * 1.25
        );
        assert!(s.undo());
        assert_eq!(s.project().assets.len(), original);
        assert_eq!(s.project().clip(clip.id).unwrap().length, clip.length);
        let mut agent = Agent::new(dir.path()).unwrap();
        let r = agent
            .respond(
                request("stretch_audio", json!({"clip":clip.id,"pitch":-0.5})),
                Access::headless(&mut s),
            )
            .unwrap();
        assert_eq!(r["result"]["clip"], clip.id);
        assert_eq!(s.project().clip(clip.id).unwrap().length, clip.length);
    }
    #[test]
    fn analyze_measures_audio_without_changing_the_project_or_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new(starter()).unwrap();
        let args = json!({"name":"analyze","arguments":{"rate":24000,"tail":0,"range":{"start":0,"end":2}}});
        let job = enqueue(dir.path(), &mut s, request("tools/call", args));
        let r = collect(job, &mut s);
        let data = &r["result"]["structuredContent"];
        assert!(data["frames"].as_u64().unwrap() > 0);
        assert_eq!(data["over_range_frames"], 0);
        assert!(data["integrated_lufs"].as_f64().unwrap().is_finite());
        assert!(
            data["max_dbtp"].as_f64().unwrap() + data["match_gain_db"].as_f64().unwrap() <= -0.999
        );
        for i in 0..2 {
            let peak = data["peak"][i].as_f64().unwrap();
            let rms = data["rms"][i].as_f64().unwrap();
            assert!(peak > rms && rms > 0.01 && peak <= 1.);
            assert!(data["true_peak"][i].as_f64().unwrap() >= peak);
            assert!(data["dc"][i].as_f64().unwrap().abs() <= rms);
        }
        assert_eq!(s.revision(), 0);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    #[test]
    fn a_studio_edit_dialog_prevents_a_stale_project_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let mut agent = Agent::new(dir.path()).unwrap();
        let mut s = Session::new(Project::default()).unwrap();
        let mut access = Access::headless(&mut s);
        access.editing = true;
        let r = agent
            .respond(request("inspect", json!({})), access)
            .unwrap();
        assert_eq!(r["result"]["editing"], true);
        let mut access = Access::headless(&mut s);
        access.editing = true;
        let r = agent
            .respond(
                request(
                    "apply",
                    json!({"ops":[{"op":"add_track","name":"Bass","voice":"bass"}]}),
                ),
                access,
            )
            .unwrap();
        assert!(r["error"]["message"].as_str().unwrap().contains("dialog"));
        assert_eq!(s.revision(), 0);
    }
    #[test]
    fn bad_arguments_and_recording_cannot_cause_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut agent = Agent::new(dir.path()).unwrap();
        let mut s = Session::new(Project::default()).unwrap();
        for args in [
            json!({"overwrite":1}),
            json!({"ovewrite":true}),
            json!({"if_revision":-1}),
            json!({"track":0}),
            json!({"track":"1"}),
            json!({"rate":999999}),
        ] {
            let mut req = request("render", args);
            req["params"]["file"] = json!("mix.wav");
            let r = agent.respond(req, Access::headless(&mut s)).unwrap();
            assert_eq!(r["error"]["code"], -32602);
        }
        let mut access = Access::headless(&mut s);
        access.recording = true;
        assert!(
            agent
                .respond(request("save", json!({"file":"x.now"})), access)
                .unwrap()
                .get("error")
                .is_some()
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    #[test]
    fn long_line_does_not_execute_its_suffix_or_stop_stdio() {
        let mut input = vec![b' '; 8 * 1024 * 1024 + 64];
        input.extend_from_slice(b"{}\n{\"id\":12}\n");
        let mut output = vec![];
        serve_stream(&input[..], &mut output, Some).unwrap();
        let out: Vec<V> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["error"]["code"], -32600);
        assert_eq!(out[1]["id"], 12);
    }
}
