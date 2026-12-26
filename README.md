# NowDAW

NowDAW is a Rust workstation for arranging audio, writing MIDI, recording takes and mixing to stereo. The desktop app and the browser build use the same project format, editor, synthesizers and signal processing. A local agent can also inspect and edit a session through standard input and output.

![NowDAW playing the editable Night Bloom session with its piano roll open](docs/studio.png)

## Start playing

Use stable Rust with the 2024 edition. The workspace was tested with Rust 1.96. On Linux, install the ALSA, XCB, XKB, Wayland and OpenGL development packages and pkg-config. On macOS, install the Xcode command line tools. On Windows, use the MSVC Rust toolchain with the C++ build tools.

```sh
cargo run --locked --release
```

Press **Space** to play the seven-track starter. Everything you hear is editable. Double-click a clip to open its editor. Click the project name to create a blank project or open a saved one. Press **F1** for shortcuts. For an empty studio at launch, use `cargo run --locked --release -- --empty`.

| Task | Where to start |
| --- | --- |
| Find a command or sound | Press Cmd/Ctrl+/ for [Search](docs/search.png). Type an action, clip, track, marker or effect name and press Enter. |
| Write notes | Add an instrument with **+**, draw a clip and open the Piano Roll. Drag note edges for length and edit the velocity bars below. |
| Shape a performance | Click **Vel** to choose [pitch bend](docs/bend.png), modulation or expression. Drag to draw a curve or record the controls from a MIDI keyboard. |
| Work in a key | Press **T** for a scale guide, optional note snapping and MIDI tools including legato, velocity adjustment and humanization. |
| Program a beat | Add a drum kit. Open the [Drum Grid](docs/drum-grid.png), paint hits, hold Shift for accents and use the velocity controls. The grid and piano roll edit the same MIDI notes. |
| Record a performance | Arm the destination tracks, choose **Audio & MIDI**, then press **R**. From stop, a count-in precedes the take. Right-click Record for punch modes. Press Space to end the take. Each take is one undo step. |
| Recover a recording | Desktop keeps one local backup during capture. Open the project menu and choose **Recover last take**. The browser has an opt-in project autosave. |
| Combine performances | Set a loop, enable loop takes with **Shift+P**, then record. In [Takes](docs/comp.png), click a pass or drag over the section to use. |
| Reuse a recording | Open [Project Media](docs/media.png) with Cmd/Ctrl+B. Preview a source, insert it at the playhead or play it through a sampler. |
| Play a recording | Right-click an audio clip for **Create sampler** or **Slice to drum kit**. Trim, pitch and loop each [sample zone](docs/sampler.png). |
| Fit audio to a bar count | In **Time & pitch** enter a length, choose a preset or match the loop length. Adjust pitch separately. |
| Arrange a section | Move or trim clips. Alt-drag to duplicate. Cmd/Ctrl+J joins the selected clips by track. Drag the upper ruler to set the loop. Click a marker to jump to it or drag its name to move it. |
| Restructure the song | Right-click Loop or press Cmd/Ctrl+Shift+D for a [before-and-after preview](docs/section.png). Repeat the range, insert space or delete time across every track. |
| Smooth a cut | Select adjoining audio clips and press Cmd/Ctrl+F, or choose **Blend cuts** in Takes. Preview the [crossfade](docs/crossfade.png) and choose a curve. |
| Change tempo | Right-click BPM to edit a [tempo map](docs/tempo.png). Recordings keep their original playback speed. |
| Change meter | Right-click the signature beside BPM to [place time signature changes](docs/meter.png) at downbeats or create a pickup. |
| Group tracks | Select clips and press Cmd/Ctrl+G. The [Routing tab](docs/routing.png) assigns member tracks to a shared bus. |
| Duck one track under another | Add a compressor to the target track. Choose the trigger in the [Sidechain menu](docs/sidechain.png). |
| Mix | **M** opens the mixer. **V** opens the selected channel’s instrument and insert rack. **A** shows automation for volume, pan and the two sends. Click the curve next to a device control to automate it. |
| Check the stereo image | Click the speaker next to the top meter. Check mono, side, either channel or swapped channels without changing the mix. |
| Render an instrument | Choose **Bounce in place** in the track menu. The new audio track keeps editable mixer controls. The original is muted and can be restored. |
| Check levels | In **Export**, open [Analyze levels](docs/levels.png) to measure integrated loudness, true peak, loudness range and stereo correlation. You can match a target for just this file. |
| Deliver a mix | **Export** writes the full mix, loop range, selected track or Standard MIDI file. The desktop build can also render aligned stems to a folder. |
| Review agent edits | In a live desktop session, [switch between original and proposed audio](docs/review.png), then apply the batch as one undo step or decline it. |

Read the [studio guide](docs/studio.md) for recording, editing, routing, plugins and recovery. The [agent guide](docs/agents.md) includes runnable JSON-RPC requests and MCP configuration. The [engineering notes](docs/engineering.md) describe the audio path, project format, tests and performance measurements.

## Run on a desktop or in a browser

The macOS script builds a local, ad-hoc signed application in `dist/NowDAW.app`. It includes a microphone usage description and a custom icon. Run it on the Mac that will use the app.

```sh
scripts/package-macos.sh
```

The web package uses WebAssembly, WebGL, a dedicated audio worker and an AudioWorklet. Build it with the version of wasm-bindgen-cli that matches Cargo.lock.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.114 --locked --root target/web-tools
scripts/package-web.sh
python3 -m http.server 8080 --bind 127.0.0.1 --directory dist/web
```

Open [localhost on port 8080](http://127.0.0.1:8080/). Click Play to start the audio context. Serve the whole directory over localhost or HTTPS with the WebAssembly MIME type. Audio and project files stay local. Save downloads a self-contained project. Web MIDI depends on browser support and permission.

## Work from the command line

After a release build, use the binary under `target/release` or the executable in the Mac bundle. Append `.exe` on Windows.

```sh
target/release/nowdaw my-project.now
target/release/nowdaw render my-project.now mix.wav
target/release/nowdaw schema
python3 examples/agent.py
```

The Python example starts an empty headless session, measures a proposed four-note velocity exercise, applies it, checks the mix against the preview and writes a project, WAV and MIDI into a new folder under `target`. It requires only the standard library. The DAW itself has no Python dependency.

## Current scope

This is an early workstation. Projects support step tempo and time signature changes. PCM is held in memory, with a limit of 100 million stereo frames across the project. The desktop supports up to 16 simultaneous input channels on one interface. The browser accepts one mono input or stereo pair. Desktop listens to one MIDI port. Web MIDI combines the enabled browser inputs. Each instrument can listen to [all channels or one of 16](docs/midi-input.png).

Desktop CLAP and VST3 plugins run in the application process. Load only libraries you trust. Both formats have generic controls. CLAP also supports floating editors. Audio Units, embedded plugin windows, real-time warp markers and disk streaming are outside this version. The browser does not load native plugins.

The macOS and browser builds have been exercised locally. The Windows and Linux code paths have been cross-checked with Cargo. Physical recording interfaces, controllers, commercial plugins and performance on other machines need independent testing before production sessions.

## Design and assets

The arrangement, loop ruler and automation workflows draw on the [Ableton arrangement guide](https://www.ableton.com/en/manual/arrangement-view/), [envelope editing guide](https://www.ableton.com/en/manual/automation-and-editing-envelopes/) and [Cubase operation manual](https://archive.steinberg.help/cubase_pro/v11/en/Cubase_Pro_11_Operation_Manual_en.pdf). The Rust implementation, interface and starter are original to this project. The editor uses [Inter](https://github.com/google/fonts/tree/main/ofl/inter) under the [SIL Open Font License](assets/Inter-OFL.txt) and Phosphor icons under the [MIT license](assets/Phosphor-MIT.txt).
