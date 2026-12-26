# Connect a local agent

NowDAW exposes the editor’s transactions and renderer through a stdio process. There is no network listener, embedded model or API key. Start the server only for clients you want to grant access to this project and its working folder.

## Choose a session

```sh
mkdir -p target/agent-work
target/release/nowdaw agent --dir target/agent-work
```

This starts an empty, headless project. Use `agent --demo` for the starter or `agent song.now` to open a project. The project argument is resolved from the process working directory. Tool inputs and outputs are resolved inside `--dir`, which defaults to the current directory and must exist.

To let an agent work alongside the user, launch the desktop with `nowdaw song.now --stdio --dir target/agent-work`. This opens a new GUI process with the bridge enabled. Each process owns its own session. The user can hear playback, see edits and undo changes.

A conventional MCP client configuration looks like this. Substitute the absolute paths on the machine running the client.

```json
{
  "mcpServers": {
    "nowdaw": {
      "command": "/absolute/path/to/target/release/nowdaw",
      "args": ["agent", "--dir", "/absolute/path/to/agent-work"]
    }
  }
}
```

The server supports [MCP tool discovery and invocation](https://modelcontextprotocol.io/specification/2026-07-28/server/tools) and [server discovery](https://modelcontextprotocol.io/specification/2026-07-28/server/discover). It also implements the older initialization handshake for clients using 2025-11-25, 2025-06-18, 2025-03-26 and 2024-11-05. Use `tools/list` for the actual session. Running `nowdaw schema` prints the full tool catalog, including the desktop transport.

## Try a transaction

Run `python3 examples/agent.py` from the repository after a release build for a complete [example client](../examples/agent.py) with no dependencies. For a smaller test, send these requests to an empty server, one JSON object per line. Use a fresh output folder.

```jsonl
{"jsonrpc":"2.0","id":1,"method":"inspect","params":{"notes":false}}
{"jsonrpc":"2.0","id":2,"method":"apply","params":{"if_revision":0,"dry_run":true,"ops":[{"op":"add_track","voice":"keys","name":"Piano"}]}}
{"jsonrpc":"2.0","id":3,"method":"apply","params":{"if_revision":0,"label":"Add piano","ops":[{"op":"add_track","voice":"keys","name":"Piano"}]}}
{"jsonrpc":"2.0","id":4,"method":"apply","params":{"if_revision":1,"label":"Check dynamics","ops":[{"op":"midi","name":"Test","track":2,"beat":0,"length":4,"notes":[{"key":60,"velocity":92,"beat":0,"length":1}]},{"op":"mix","track":2,"volume_db":-9,"pan":0.1}]}}
{"jsonrpc":"2.0","id":5,"method":"analyze","params":{"if_revision":2,"tail":0}}
{"jsonrpc":"2.0","id":6,"method":"save","params":{"if_revision":2,"file":"Piano.now"}}
{"jsonrpc":"2.0","id":7,"method":"render","params":{"if_revision":2,"file":"Piano.wav","rate":48000,"format":"pcm24"}}
```

In this fresh session the master limiter already has ID 1. The first track receives ID 2. In general read the returned `created` entries. There is one entry per operation, with `null` for operations that did not create an object.

You can create and configure several objects in a single undo step. Use `{"created_by":0}` to reference the first operation’s result. Count all operations starting at zero, even those that return null. An ID reference is valid only for an earlier operation in the same batch that created an object. This works in `track`, `clip`, `output`, `effect`, `source` and entries in `clips` or `tracks`. For example, this request creates an audio channel, adds a compressor to it and bypasses the new insert.

```json
{"jsonrpc":"2.0","id":9,"method":"apply","params":{"label":"Set up vocal input","ops":[
  {"op":"add_track","voice":"audio","name":"Vocal"},
  {"op":"add_effect","track":{"created_by":0},"kind":"compressor"},
  {"op":"effect","track":{"created_by":0},"effect":{"created_by":1},"enabled":false}
]}}
```

For MCP use `tools/call` and wrap the parameters as arguments. Inspect `result.isError` on every tool call. Successful calls include `structuredContent` and a JSON text representation. Direct RPC errors use the JSON-RPC error object.

```json
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"inspect","arguments":{"notes":false}}}
```

## Preview an edit

Both headless and live agents can pass `preview_ops` to `analyze` or `render`. Use the same array of operations as `apply.ops`, including references to earlier results. NowDAW validates a temporary copy and uses that copy’s tempo, duration, routing and effects. The response includes `preview_created` and the original revision. The session, undo history and saved state stay unchanged. A render still writes its requested WAV. The example below measures a master trim on the current session.

```json
{"jsonrpc":"2.0","id":9,"method":"analyze","params":{"preview_ops":[{"op":"project","master_db":-3}],"tail":0}}
```

In the desktop editor started with `--stdio`, use `apply` with `review: true` for a listening decision. The following example uses the unedited demo session. Read the actual IDs and revision with `inspect` for other projects.

```jsonl
{"jsonrpc":"2.0","id":10,"method":"apply","params":{"review":true,"if_revision":0,"label":"Try a quieter rhythm section","ops":[{"op":"mix","track":2,"volume_db":-10},{"op":"mix","track":3,"volume_db":-12},{"op":"mix","track":4,"pan":0.16}]}}
{"jsonrpc":"2.0","id":11,"method":"review_status","params":{}}
```

![Desktop A/B review with three proposed mixer changes](review.png)

Select **A** or **B** to switch between the current session and the proposed sound. Space toggles playback. Click a timeline to seek. Hover over a row to inspect its arguments or click to copy the full operation. Input monitoring pauses during review. **Apply** commits the transaction as one undo step. **Decline** and Escape leave the original intact.

The initial reply has `status: "pending"`, a `review_id`, a `base_revision` and the potential `created` IDs. Only the local user can decide. `review_status` returns the latest ID, status and current revision. Check the ID before using a decision. A proposal can become `accepted`, `declined` or `expired`. A conflicting change during preparation rejects the proposal. While a proposal is open, `inspect` and normal file tools use the committed project, and other edits wait for a decision or return an error. Read the revision again after acceptance. Only one proposal can be pending. Omit `review` to keep using direct edits. Use `dry_run` separately to check IDs.

## Editing contract

For a live request such as “edit these selected notes”, call `selection` to read the current `clip`, zero-based `notes` indices, grid and revision. Read that clip with `inspect` and pass the same `if_revision`. Use the indices in `transform_notes`. Check for an empty selection first, since omitting indices transforms the visible notes. Use `focus` to show an arrangement clip or a channel after an edit. Selecting a different object leaves the timeline position and history untouched.

- Inspect first. Time is measured in quarter-note beats from zero, including projects whose time signature uses another pulse. MIDI note positions are local to the source. A trimmed MIDI clip plays source positions from `content.offset` to `offset + length`. The user-facing bar counter starts at one.
- Use `if_revision` on edits and file operations. A conflict means another change landed. Read the current state and reconsider the edit. Undo and redo advance the revision. A dry run leaves it unchanged.
- A batch contains from 1 to 4,096 operations. Validation runs on a private candidate. One invalid operation discards the entire batch. One accepted batch creates a single undo entry with the provided label.
- IDs identify tracks, clips, audio assets and inserts. Track 0 addresses the master insert chain. Use the `project` operation for the master level. The schema describes the exact fields for each tagged operation. Times and normalized effect controls are numbers. Pitches are 0–127, velocities are 1–127 and pan is −1 to +1. On an audio track the mix field `input` selects `stereo`, `left` or `right` for monitoring and new takes. An audio clip’s `channels` field selects its playback channels independently.
- Use `{"op":"tempo_map","bpm":120,"changes":[{"beat":16,"bpm":92}]}` to replace the tempo map. Points are strictly increasing, after beat zero, from 20 to 400 BPM. An empty list clears the changes. The `project` operation’s `bpm` field changes only the initial tempo.
- Use `{"op":"meter_map","meter":{"beats":4,"unit":4},"changes":[{"beat":16,"meter":{"beats":7,"unit":8}}]}` to replace the signature map. Each change starts a new measure at an increasing positive quarter-note position. Numerators range from 1 through 32 and denominators are powers of two from 1 through 32. The `project` operation’s `meter` field changes only the initial signature. A live selection with `bar_grid` enabled snaps arrangement edits to actual downbeats.
- `{"op":"arrange","range":{"start":16,"end":32},"action":"repeat"}` repeats a section across every track and selects the copy with the loop. Use `insert` to open a gap of that length at its start or `delete` to remove it and close the gap. These operations move automation, tempo, meter, markers and take lanes with the clips. The end is exclusive. Inspect again for the IDs of split or copied clips.
- `{"op":"sample_clip","clip":7,"kit":true}` creates a drum track from eight even slices of an audio clip. It creates a trigger pattern, mutes the original clip and returns the new track ID. Omit `kit` for a pitched sampler without a trigger clip. `{"op":"map_sample","track":8,"key":36,"asset":3,"zone":{"start":120,"end":9600,"mode":"one_shot","tune":-2}}` assigns a drum pad. Omit `key` for a pitched sampler. Omit `asset` to clear the mapping. Native source frames are zero-based, end-exclusive. Other modes are `gate` and `loop`. Zone controls include `channels`, `reverse`, `gain_db`, `pan` and `crossfade_ms`.
- Each entry in a track’s `takes` array holds one loop recording. Its `passes` have their own IDs. The arrangement clips refer to those IDs through `take`. Apply `{"op":"promote_take","track":2,"take":9,"range":{"start":8,"end":10}}` to replace that section of the recording with pass 9. Omit `range` to use the complete pass. The region uses project beats. Material outside the range and independent overdubs remain intact. Use `{"op":"keep_comp","track":2,"set":7}` to release the alternate passes for set 7.
- Use `{"op":"midi_controllers","clip":4,"events":[{"beat":0.5,"controller":"pitch_bend","value":4096},{"beat":1,"controller":"pitch_bend","value":0}]}` to replace a clip’s controller events. Preserve the other lanes from `content.controllers` when editing just one. Source beats use the same coordinates as notes. Signed pitch bends run from −8192 to 8191. `modulation` and `expression` use integers 0–127. An empty array clears all lanes. Compact inspection returns `controller_count` in place of these events.
- Apply `{"op":"crossfade","clips":[5,8,11],"milliseconds":12,"curve":"equal_power"}` to adjoining unmuted audio clips on one track. Existing overlaps determine the transition. The duration at a cut defaults to 10 ms, with a range of 0.5 to 2,000 ms subject to available source handles. A `linear` curve keeps the sum of the two gains constant. Omit `curve` to choose automatically based on the source, channels, position and rate.
- Use `{"op":"group","tracks":[2,3],"name":"Rhythm"}` with sibling tracks to insert a bus and return its ID. To assign one output use `{"op":"route","track":2,"output":5}` with an existing bus ID, or zero to return to master. Buses are tracks with voice `bus`. They can have inserts and automation, but cannot contain clips or be armed. Rendering a track keeps its downstream buses. Rendering a bus includes its input subtree.
- For a built-in compressor, `{"op":"sidechain","track":2,"effect":7,"source":3}` uses track 3 as the detector after inserts and before its fader and mute. The target can be master (track 0). A null `source` restores internal detection. Feedback through outputs and detectors is rejected.
- The `key_signature` operation takes `key` with `root` from 0 (C) through 11 (B), a `scale` name and optional `snap`. Set `key` to null to clear the guide. The `transform_notes` operation takes a `clip`, optional zero-based `indices` and a `transform` object. Its `kind` is `transpose`, `scale`, `legato`, `reverse`, `velocity` or `humanize`. A `scale` transform with zero `degrees` fits notes to the current key. An omitted selection affects the visible notes. Humanization accepts a repeatable integer seed.
- The `effect_automation` operation replaces one insert curve. Provide `track`, `effect`, `control` and `points`. A control is `{"knob":0}` through `{"knob":3}` for a built-in insert. For CLAP or VST3 use `{"plugin":7}` with the actual automatable parameter ID from inspection, or `{"knob":3}` for the host’s mix or level. Supply ordered points such as `[{"beat":0,"value":0.2},{"beat":4,"value":0.8}]`. Values are normalized to 0–1. An empty list clears the curve.
- The GUI owns recording and plugin loading. During a take the agent can inspect the project. Edits are rejected during recording, an active editing gesture or an open project edit dialog. The live inspection response reports `recording` and `editing`. Stop recording in the editor before issuing further changes.

| Method | Effect |
| --- | --- |
| `inspect` | Read project state, end beat, revision, dirty flag and recording state. Filter with `track` or `clip` for the relevant track or arrangement clip. A clip filter omits archived passes. Set `notes` to false for counts. PCM, waveform caches and opaque plugin state are excluded. |
| `apply` | Change project settings, markers, tracks, instruments, clips, notes, automation, inserts or known plugin parameters. See `tools/list` for the generated batch schema. |
| `review_status` | Live editor only. Check the latest optional listening decision for a proposed transaction. |
| `undo`, `redo` | Move one step in the same history the editor uses. |
| `import` | Read an audio or MIDI file. Optional `beat` sets the insertion point. Audio can target a compatible `track`. MIDI creates tracks by channel. |
| `consolidate` | Supply an array of `clips`, optional `rate` for audio and optional `if_revision`. Joins selected unmuted clips per track and returns the new IDs in track order. Audio is rendered before inserts. MIDI retains visible notes and outside fades. |
| `stretch_audio` | Pass `clip`, optional `length` in beats, optional relative `pitch` in semitones (−12 to 12) and optional `if_revision`. The current duration is the default. Returns the new `asset`, unchanged `clip` ID and updated `revision`. The original source is retained. |
| `bounce_track` | Render one track’s instrument and insert chain into the session. Return new track and clip IDs. The source stays muted and the fader, sends and automation remain editable. |
| `analyze` | Measure integrated loudness, loudness range, stereo correlation, per-channel sample peak, true peak, RMS, DC offset and frames over full scale. The `peak`, `true_peak`, `rms` and `dc` arrays are linear. A peak of 1 is 0 dBFS. |
| `render` | Stream a stereo WAV. The defaults are 48 kHz, 24-bit PCM and a 1.5-second tail. Formats are `pcm16`, `pcm24` and `float32`. Optional `gain_db` applies a constant −96 to +36 dB after the master, default 0. |
| `save`, `export_midi` | Write a self-contained .now project or a Standard MIDI file. A successful live save becomes the GUI’s active path. |
| `transport` | In a live desktop session only, get the current beat and playing state or set `beat` and/or `playing`. |
| `selection` | Live read-only view of the current track, clip, selected clip IDs, note indices, grid, visible range, pane, transport and project revision. Available while recording. |
| `focus` | Live editor only. Provide `track` or `clip`, optionally a `pane` of `editor`, `mixer` or `devices`, and optional `if_revision`. Provide `notes` as an array of indices with a MIDI clip. Track 0 addresses the master. |

For analysis or rendering, set `range` to `{"start":0,"end":16}` for the first four 4/4 bars. Set `track` to isolate one track, including its sends. The default timeline stays aligned to the full project. Set `pre_master` to true to bypass master gain and inserts. `tail` is in seconds.

The analysis reply includes `integrated_lufs`, `loudness_range_lu`, `max_dbtp`, `correlation` and `match_gain_db`. Unavailable values are null, including loudness for gated silence and range for signals shorter than three seconds. Pass `target_lufs` (−36 to −5, default −14) and `ceiling_dbtp` (−24 to 0, default −1) to customize the suggestion. To match, pass the returned `match_gain_db` number as `gain_db` to `render`. Keep the same revision, rate, range, routing and tail. The gain suggestion respects the estimated true peak first. An analysis alone changes neither the project nor later exports.

## File and process boundaries

For audio tracks, the `mix` operation accepts `input_pair` from 0 to 7, relative to the machine’s first configured input, and `input` of `stereo`, `left` or `right`. For instruments use `midi_channel` with 1 through 16 for a specific external input channel or 0 for all channels. These fields edit the track’s routing for future takes. Recording always starts from the user interface.

Use plain file names with supported extensions. The bridge rejects subdirectories, path separators, leading dots and symbolic links. Existing outputs require `overwrite: true`. Work in a dedicated directory. These checks do not isolate an untrusted process from the operating system. Access to the bridge exposes project data including names and plugin metadata.

Requests and responses use UTF-8 JSON, one message per line. Each request is limited to 8 MiB. The server processes requests in order. The desktop runs file operations and analysis on snapshots. Edits made while a save runs stay dirty. Import and bounce results are discarded if the project changed before commit. The user can cancel a live render or analysis with Escape.

Headless sessions do not load external code from projects. Use a previously bounced track, bypass the plugin or authorize its library in a live desktop session. If a necessary processor is unavailable the render returns an error. The agent cannot turn on a microphone, open a hardware device, run a shell command or authorize a new plugin through any tool.
