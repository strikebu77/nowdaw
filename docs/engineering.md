# Engineering notes

## Workspace map

| Path | Responsibility |
| --- | --- |
| [crates/engine](../crates/engine/src/lib.rs) | Portable Rust model, validation, history, file formats, sequencer, instruments, inserts, latency compensation and offline rendering |
| [src/audio](../src/audio/mod.rs) | Realtime queues, transport, capture, input conversion, MIDI and platform adapters |
| [src/ui](../src/ui/mod.rs) | Shared egui editor, gestures, keyboard input, devices and file operations |
| [src/plugins.rs](../src/plugins.rs) | Native CLAP and VST3 discovery, validation, activation, processing and retirement |
| [src/agent.rs](../src/agent.rs) | Stdio protocol, schema, workspace and live session bridge |
| [web](../web/) | Static launcher, browser permission and file adapters, audio worker and worklet |
| [examples](../examples/) | CLAP effect and instrument, offline benchmark and stdio client |

### Editing and playback

A `Session` owns the current `Project`, up to 96 undo snapshots, redo entries and a saved checkpoint. Copies share sample and note buffers through Arc. Edits validate the candidate before commit. Gestures preview each change relative to the starting snapshot. The final change is a single undo entry. Checkpoints track exactly which state was saved. Revisions continue increasing on undo and redo.

`Graph::new` compiles clip boundaries and note events to frames at a fixed sample rate. Each channel has a sorted event index, insert chain and delay line. The callback locates overlapping events by a prefix maximum of their end frames. Built-in instruments evaluate from the note’s original onset, including after a seek or a split. Audio uses linear resampling. A cut through a fade preserves the existing slope. Plugin instruments and MIDI export join adjacent pieces of sustained notes.

[The tempo map](../crates/engine/src/tempo.rs) stores ordered changes as beat and BPM pairs after the initial tempo. It indexes cumulative seconds for sample addressing and inverse lookup. Each new tempo begins on its rounded sample. Blocks split at the same transition for every unique cumulative insert delay, so processors and post-fader automation receive the right musical position.

The [meter map](../crates/engine/src/meter.rs) indexes signature changes in both quarter-note beats and cumulative bars. Changes close partial measures. The clock rounds each click and signature boundary to a sample, including after plugin latency. Rulers skip straight to visible sections and choose a division for the zoom level.

[Section edits](../crates/engine/src/arrangement.rs) assemble half-open intervals in their new order, preserving sources and reassigning take references within each piece. Each join chases the incoming clock and automation values. Audio clips can retain a sub-tick tail at a cut. MIDI clips and ranges have a one-tick minimum. A bounded manifest writer rejects repeats that would exceed the project format limit.

[Routing](../crates/engine/src/routing.rs) compiles output IDs into a child-first traversal. Every bus has a preallocated stereo summing buffer. At each junction, shorter inputs wait for the latest arrival. Sends have a separate delay to match the master when they bypass a downstream bus. Channel order on screen is independent of audio processing order.

Sidechain dependencies participate in the same traversal. A referenced source has a single pre-fader tap shared across its destinations. Each compressor delays the earlier of its input signal and detector, then applies parameter automation at the compensated time. Muted detector paths can still run, including bus inputs. Their audio and sends stay out of an isolated mix.

Processing uses stereo f32 frames in blocks of at most 256. Track inserts run before balance and post-fader sends. The master receives the dry channels and two shared returns. Plugin delay compensation delays shorter paths, including parallel dry paths. The transport separates the render cursor and audible cursor. Offline rendering removes the initial latency and drains the end without leaking later clips into an exported range. The maximum supported total plugin latency is two seconds, with a separate allocation limit on alignment buffers.

The native audio callback gets graph changes and small controls through bounded single-producer queues. A return queue hands displaced graphs and input queues back for destruction on the control thread. Meters, clock position and transport acknowledgement use atomics. MIDI goes directly from the selected input to the callback. A separate event stream records the performed note lengths including sustain. The take stays outside history until the stop command is acknowledged. Capture buffers hold four seconds between editor drains. Each frame carries a monotonic position. A queue overrun inserts silence for the missing interval and reports the loss. On a fatal desktop output failure the editor closes the streams, drains queued input, commits what it received at the device rate and keeps working with a silent clock. Reapply the device settings to reconnect.

[MIDI input](../src/audio/midi_input.rs) tracks each key and sustained release with channel masks. The audio thread keeps 16 independent controller states plus a merged state. The all-channel route holds a note until the final channel releases it. Each distinct armed route gets one take lane, including its initial pitch and wheel values, pedal timing and recovery data. Tests compare simultaneous same-key recordings against live playback sample by sample.

[Loop recording](../src/audio/take.rs) separates the wrapping playback position from the elapsed capture beat. Notes crossing a loop boundary are split at the common musical position. Audio passes slice one continuous source at integer frame boundaries. The [take archive](../crates/engine/src/takes.rs) owns the alternatives. Playback and export use ordinary clips linked to their source passes. Promoting a range trims only the matching comp, so earlier overdubs survive.

The [recovery writer](../src/ui/files/recovery.rs) tracks the last successfully committed revision separately from the user’s save checkpoint. Desktop copies run on a background thread. In the browser, a new manifest and immutable source blobs form a single portable project. Unchanged PCM buffers reuse blobs by Arc identity. An IndexedDB transaction atomically replaces the previous copy. Both platforms check for concurrent edits before replacing a session during recovery.

The desktop [recording journal](../src/audio/take/journal.rs) is independent of autosave. It sends a snapshot and up to eight pending packets to a disk worker. The UI collects approximately every 250 ms, or sooner for large buffers. Each packet adds raw PCM by active pair, note and controller changes and the held keys needed to close an interrupted MIDI take. The worker atomically publishes the project and first block, then syncs each new block and its completion marker. Recovery ignores an incomplete trailing write and reuses the normal Take commit code for latency alignment, punch, loop comping and quantization. No file I/O or capture serialization runs inside the audio callback.

### Web

The browser loads the Rust module twice, once for the interface and once inside a dedicated worker. The UI sends project metadata on changes and transfers PCM only for new or replaced sources. A MessagePort directly connects the worker and AudioWorklet. Three reusable, transferable 512-frame stereo packets carry output and microphone input. The worklet emits silence on underrun and reports missing frames. No shared-memory browser configuration is required. Transport acknowledgements, captured audio, MIDI and levels return separately from the worker.

Browser input requires a user gesture and permission. Web MIDI is opt-in. A short-lived [offline worker](../web/offline.js) loads a snapshot for analysis or WAV export. It reports progress and can be terminated on cancellation. File decoding, project serialization, stretching and initial PCM transfers still run on the editor thread. Audio exists in each active Rust instance, so memory limits may be reached sooner than on desktop. The playback worker isolates the audio clock from rendering stalls, with a tradeoff in monitoring latency.

### Measuring an export

[Analysis](../crates/engine/src/dsp/analysis.rs) consumes the same post-master frames as WAV output. It uses the [Rust ebur128 meter](https://docs.rs/ebur128/0.1.11/ebur128/struct.EbuR128.html) in histogram mode for bounded memory. It tracks integrated loudness, loudness range and true peak, the descriptors used in [EBU R 128](https://tech.ebu.ch/publications/r128). The interpolator drains after measuring duration and loudness. Tests cover a transient at the final samples, gated silence, channel polarity, three sample rates, peak-constrained matching and decoding the adjusted WAV. Match is a single gain applied to a second render. The defaults in the editor are adjustable working values. They are independent of any distribution platform.

### Project and media

[MIDI controls](../crates/engine/src/performance.rs) use source-relative beats. The engine compiles the playback curve with accumulated phase offsets for continuous bends and repeatable seeks. MIDI import, export, loop recording and joining clips use the same event types. CLAP instruments receive [native note expression](https://github.com/free-audio/clap/blob/main/include/clap/events.h) or raw MIDI according to their selected port. VST3 uses the runner’s [MIDI events](https://docs.rs/vst3-host/latest/vst3_host/enum.MidiEvent.html). Plugin support varies. The test CLAP instrument verifies exact sample offsets for expression changes, including a nonzero plugin latency.

The version 1 file begins with the eight bytes `NOWDAW\0\x01`, then a little-endian u32 byte count and a UTF-8 JSON manifest. Each asset in ascending numeric ID order contributes a u32 frame count followed by interleaved little-endian stereo f32 frames. There is no dependency on the original media paths. Loading validates the manifest, identifiers, controls and PCM and rebuilds waveform peaks. The manifest is limited to 64 MiB. The project limit is 96 tracks, 16 inserts per channel and 100 million source frames, about 763 MiB of raw PCM before waveform caches, history and working buffers.

Import uses Symphonia for WAV, AIFF, FLAC, MP3, Vorbis in Ogg, AAC and supported MP4/M4A audio. Decoder support depends on the codec inside a container. MIDI uses midly. The WAV writer streams RIFF data with optional integer conversion and dither. WAV files are subject to the 32-bit RIFF size limit. Native saves and bounces use a temporary file in the destination directory. The GUI’s recovery and preferences files use the platform-local application data directory.

The offline [time and pitch processor](../crates/engine/src/dsp/stretch.rs) uses a 32-tap polyphase windowed-sinc resampler and waveform-similarity overlap-add. Both channels use the same alignment. Output length comes from the difference between rounded timeline endpoints. Samples outside the visible source range are excluded from interpolation. Processing creates a new asset and changes one clip in a single transaction. It can introduce artifacts on sharp transients and extreme ratios.

The [sample reader](../crates/engine/src/sampler.rs) serves live playing, scheduled voices and zone audition. Regions address native frames and clamp interpolation to the selected source. Loops can overlap the head and tail, advancing past the overlap on each wrap. Pad and keyboard mappings retain assets through media cleanup, track duplication, undo, serialization and worker synchronization.

Recorded and imported audio use a [multiresolution peak cache](../crates/engine/src/waveform.rs). Each minimum and maximum is stereo. The base level covers 128 frames per block and each subsequent level aggregates eight blocks. A growing take adds complete blocks incrementally. Partial blocks use the raw samples. The display queries visible columns only.

### Native plugins

The host follows the [CLAP lifecycle](https://github.com/free-audio/clap/blob/main/include/clap/plugin.h) through [clack-host](https://docs.rs/clack-host/latest/clack_host/). A project stores an identifier, parameter data and optional opaque state from the plugin. State is base64 in the project manifest and omitted from inspection replies. A native editor transaction captures state and published parameters together. The host advertises thread checks, GUI, latency and parameter callbacks. Parameter flushes also run when playback is stopped. Loading an executable library requires a trusted file selection. The engine trait separates the DSP graph from the native ABI. Generation tokens allow graph swaps to inherit an existing processor and its state. Processing errors set a visible fault. Export stops on a required missing or failed processor.

[The VST3 adapter](../src/plugins/vst.rs) uses [vst3-host](https://docs.rs/vst3-host/0.12.0/vst3_host/) for class discovery, activation, MIDI, transport and normalized parameters. Both module path and class identifier have to match the private list built from user selections. The processor and its bounded control queue move with the audio graph. Retired graphs return for control-thread teardown. The [upstream host](https://github.com/HelgeSverre/rust-vst3-host) has its own internal synchronization. The built-in callback allocation test and benchmark exclude all external code.

The engine evaluates built-in controls and host mix automation per sample. CLAP and VST3 share a 32-frame control interval aligned with absolute song frames. Each sub-block carries the changed parameters and rebased note offsets. Curves use normalized values and stable parameter IDs. Changing block size or seeking into a control interval keeps the same target value for the same song frame.

The dynamic CLAP tests use two Rust cdylibs built from this repository. The effect checks parameter changes and wet/dry processing. The instrument exercises timed note input, mono output and declared latency. The VST3 test script builds the gain example from the pinned [Rust bindings](https://docs.rs/vst3/0.3.0/vst3/), correcting the capitalization of its two macOS bundle entry points in a temporary build copy. It checks authorization, project reload, half gain, automation at irregular block boundaries and bypass. These fixtures exercise real loading, state and lifecycle boundaries. A simulated floating editor tests Apply and Cancel without opening a native window. Compatibility still depends on the behavior, port layout and threading requirements of a particular third-party library. The relink tests exercise both formats with a moved library, a second bypassed instance, invalid parameters, a mismatched class, an unauthorized path, single and project-wide scope, unchanged-path reload and undo. The host offers no crash sandbox.

## Agent previews

The [review state](../src/agent/review.rs) holds a validated snapshot separately from the editor session. The live bridge checks the revision when the worker returns and again on acceptance. Only the local [comparison dialog](../src/ui/dialogs/review.rs) can promote the snapshot. Its version switch changes which project feeds the audio graph. Saving, inspection and history continue to use the committed version. The UI test routes both versions through the offline audio callback and measures the output before switching, declining, accepting and undoing. A separate integration test renders a proposed two-beat clip at a changed tempo, decodes the WAV and verifies the unchanged original session.

## Verification

[GitHub Actions](../.github/workflows/ci.yml) runs on pull requests, pushes to `main` and manual dispatches. Linux, macOS and Windows run `scripts/check.sh` with Rust 1.96.0. Linux also builds the WebAssembly package and runs the browser suite against `dist/web`. If a browser check fails, the workflow saves available screenshots for seven days.

```sh
scripts/check.sh
cargo run --locked --release --example profile
cargo run --locked --release --example profile -- --callbacks
```

The check script runs formatting, strict Clippy, workspace tests, the dynamic CLAP and VST3 fixtures (requires Python 3), and WebAssembly Clippy when the target is installed. The ignored loader tests are executed by `scripts/check-plugins.sh` after building the fixtures. The allocator probe in [tests/callback.rs](../tests/callback.rs) counts allocations and deallocations on the callback thread with the built-in graph. Drivers and third-party processors are outside that probe.

For the browser integration check, install the WebAssembly tools in the [README](../README.md) and Node.js 24. Install the locked Playwright dependency and its matching Chromium build from the repository root.

```sh
npm ci --prefix scripts --ignore-scripts
scripts/node_modules/.bin/playwright-core install --only-shell chromium
scripts/check.sh --web
```

The browser script serves the local build on a temporary loopback port and closes Chromium and the server when finished. It checks audio packets during a forced UI stall, tempo and meter changes, section edits, sampling, command search, preview playback, scale snapping, automation, stretching, comping and undo. Recording checks use the computer keyboard, Web MIDI messages with separate controllers and pedal releases on two channels, and a synthetic microphone via MediaStream. Other scenarios verify microphone release, recovery, WAV and MIDI downloads, loudness matching, monitor routing and drum editing. Screenshots are written to `target/screens`.

To repeat just the browser checks against the packaged site, run `scripts/package-web.sh` after the workspace tests, then run `WEB_ROOT=dist/web scripts/check-web.sh`. Run `node scripts/check-worklet.cjs` separately to test the packet pool, stereo ordering and underruns without launching a browser.

The `--portable` scenario uses the desktop binary under `target/debug` or the path in `NOWDAW_BIN`. It creates a project with time signature and tempo changes, MIDI routing, recorded audio and pan automation. The browser must reopen it and return identical bytes. After a browser edit, the desktop must read the change. The local Apple silicon and Chromium release builds each rendered 2,425,879 stereo frames at 48 kHz and 24 bits. The largest absolute sample difference was 0.000000716 on a full scale of 1, with an RMS difference of 0.0000000204. This compares the built-in instruments and effects.

### Reproducing the performance check

The [profile example](../examples/profile.rs) renders the 48 kHz starter and two larger arrangements built from copies of its tracks. It measures the signal path through the mixer and effects, including finite-sample and peak checks. The benchmark excludes file encoding, device drivers and display. The table shows medians of three release runs on an Apple M1 Pro with Rust 1.96 and the built-in devices. The larger arrangements share the same source recordings.

| Tracks | Audio duration | Render time | Speed relative to realtime |
| ---: | ---: | ---: | ---: |
| 7 | 52.93 s | 0.980 s | 54.0× |
| 28 | 52.93 s | 3.760 s | 14.1× |
| 56 | 52.93 s | 7.481 s | 7.1× |

Building a two-minute stereo waveform cache in 800-frame increments took a median of 6.14 ms. Querying the peaks for 1,440 visible columns took 0.127 ms, excluding painting. The last run of the benchmark process reached a maximum resident size of 56.8 MiB according to macOS `/usr/bin/time -l`. This includes the waveform fixture. The editor, recording buffers and third-party plugins have separate memory costs.

The `--callbacks` run feeds 128-frame buffers through the transport and audio callback on an ordinary process thread. It times each call using a wall clock without sleeping between buffers. The nominal period is 2.667 ms at 48 kHz. Each row covers three runs of 19,849 calls. The p50 and p99 columns give the median of the three per-run percentiles. The maximum and over-budget count include every call.

| Tracks | p50 | p99 | Maximum | Over budget |
| ---: | ---: | ---: | ---: | ---: |
| 7 | 0.049 ms | 0.085 ms | 0.202 ms | 0 / 59,547 |
| 28 | 0.185 ms | 0.325 ms | 5.587 ms | 1 / 59,547 |
| 56 | 0.361 ms | 0.636 ms | 2.360 ms | 0 / 59,547 |

One 28-track call exceeded the nominal period. These measurements include any thread preemption during a call. They do not establish its cause or predict dropouts on a particular interface.

Adding different effects or dense polyphony changes the workload. For a live session also check device buffer size, dropout warnings, DSP load and an actual recorded take.
