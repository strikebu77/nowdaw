# The studio

Open NowDAW and press **Space**. The first session, Night Bloom, contains seven editable tracks with drum recordings, synthesized parts and a short sweep. Select a clip to inspect it. Use the lower tabs to move between the editor, mixer and device rack. Drag the divider to resize them. The status strip explains what you can do under the pointer.

Open the menu by the project name to start fresh. Choose **Project settings** for tempo, meter and loop boundaries. The ruler displays bars starting at 1. Numeric editing and agent commands use quarter notes starting at 0. Changing tempo moves the musical grid. Audio regions keep their recorded duration and MIDI follows the tempo.

Press **Cmd/Ctrl+/** or click the magnifying glass to [search the studio](search.png). Use the arrow keys to select a result and press Enter. A track, clip or marker name takes you to the matching item. Type a device name to find an existing instance or choose **Add** to insert a new one on the selected channel. Escape closes search.

### Change tempo during a song

Right-click BPM, choose **Tempo map** from the project menu or press Cmd/Ctrl+Shift+M. Click the [step graph](tempo.png) to add a change at a snapped position. You can also type a beat and use **Add change**. The first field is the tempo at beat zero. Each row shows the bar, pulse and tick alongside numerical beat and BPM controls. Changes last until the next point. **Apply tempo map** is one undo step. The ruler marks changes in amber.

Dragging BPM in the transport changes the active tempo segment. Project settings edit the initial tempo. Audio clips stay anchored to musical start positions, with their durations and fades preserved in seconds. Moving a clip into a different tempo changes its displayed length in beats. Use Time & pitch when you want to fit a recording to a new musical length.

### Change the time signature

Right-click the signature beside BPM or choose **Time signatures** from the project menu. Set a starting meter. In the [signature editor](meter.png), click the preview to choose a downbeat or type the exact beat where the next bar should start. Choose a quick pick or edit the numerator and denominator, then click **Add change**. The orange cursor advances four measures. Edit the listed rows or choose **Remove** to refine the map. **Apply signatures** commits the entire edit as one undo step.

Each change starts a new bar, even partway through a measure. For a one-quarter pickup, add a change at beat 1 using the same signature as the starting meter. The arrangement, piano roll, waveform editor, click and one-bar snap follow the resulting bars. Tempo and recorded sound stay in place. Click the transport position to jump to a bar. A fractional value like 2.5 jumps halfway through bar 2.

## Record a take

1. Open **Audio & MIDI** with the gear or Cmd/Ctrl+comma. Choose the output, input, first input channel and optional MIDI port. A mono input is centered. To use several inputs enable **Stereo / multichannel** on desktop or **Stereo pair** in a browser. Choose **Apply settings**.
2. Add an audio or instrument track with **+** and click the record-arm dot on its header. In **Devices** choose a channel pair and Stereo, Left or Right for each audio track. On each instrument use **MIDI · All** to choose an [input channel](midi-input.png). If no track is armed, Record arms the selected track. An empty project gets an audio track.
3. For software monitoring, use headphones and enable input monitoring. Keep it off if the interface already monitors the input directly. Input is recorded dry. You can change or remove inserts later.
4. Set the start on the ruler. Press **R**. When starting from stop, the one-bar count-in gives you time to prepare. Right-click the metronome for count-in and automatic MIDI quantization. By default, playback continues linearly past the loop boundary.
5. Play the instrument or sing. Press Space, R or Stop to finish. The take becomes a new clip on each matching track. One undo removes the whole take. Existing overlapping clips still play, so mute one if you want to hear just the new take.

### Record several microphones at once

The desktop editor can record up to 16 consecutive channels from one interface, starting with the input channel chosen in settings. For example, set the first channel to 1, select **Inputs 1–2 → Left** for a vocal microphone, **Inputs 1–2 → Right** for a guitar, and **Inputs 3–4 → Stereo** for a keyboard. Arm all three. Every track has its own meter and waveform. Tracks assigned to the same pair share one stereo source. Only armed pairs consume project recording space.

The available channel count depends on the device. Once the input stream opens, unavailable pairs are disabled. The editor checks armed routes before recording. In a browser the first stereo pair is available. If you open a multichannel project on a smaller device, choose a new input for each affected track. Reassignment leaves previous takes intact.

### Punch in a section

Drag the loop ruler over the part you want to record. Press **P** to layer a take within the loop or right-click Record for more choices. **Layer** keeps the existing clips audible. **Replace** silences existing clips on armed tracks during the punch and removes just the newly recorded span from them when the take commits. Tracks with no new notes or audio keep their material. Stop early to keep the remainder. Undo restores the previous arrangement in one step.

Both punch modes begin at the left loop boundary, with an optional count-in, and stop at the right boundary. The red ruler line and record label indicate the active mode. Press P again for normal recording.

### Choose the best parts of several takes

Set the loop on the upper ruler. Press **Shift+P** or choose **Loop takes** by right-clicking Record. Press **R**, play the same part several times and stop when ready. Each pass gets its own lane on the armed track. The arrangement starts with the latest complete performance. You can still use a partial last pass. Empty MIDI passes are skipped. A recording stops at 256 passes or the project audio limit, whichever comes first.

![A comp using the middle of pass two and the beginning and end of pass one](comp.png)

In **Takes**, click a lane to use the whole pass or drag across it to replace a section. The green line marks what you hear. Use **Loop comp** to listen, then try another section. Earlier overdubs on the same track still play. The recording menu lets you revisit other sets of passes. Each choice can be undone. **Keep comp** keeps the chosen clips and releases the alternate lanes. The original audio stays in Project Media. Press **Shift+P** again to return to regular recording.

### Playing a controller

Use a MIDI controller or press **K** to play the computer keyboard. The white keys start on A, S, D, F. The upper row plays the accidentals. Z and X change octave. A through K on the home row trigger the drum kit. Shift accents a drum hit. Escape leaves keyboard mode and releases notes. Starting an instrument-only take enables the keyboard automatically. A connected MIDI keyboard can also audition a selected instrument without arming it.

To record a split keyboard, set each zone to transmit a different channel. Choose the corresponding MIDI channels on two tracks in **Devices** and arm both tracks. **All channels** layers the full incoming performance on a track. The desktop uses one selected MIDI port. Web MIDI combines all available ports. The computer keyboard and onscreen keys play every armed instrument during recording. Replace punch leaves a MIDI track untouched if it received no notes.

The instrument tracks record 14-bit pitch bend, modulation (CC 1) and expression (CC 11) alongside notes. The pitched built-in voices bend by up to two semitones, use modulation for vibrato and use expression for level. Plugin response depends on its event support. Sustain (CC 64) extends recorded note lengths. Held controller values follow a note across a loop take boundary.

![Pitch wheel movements in the lower lane of the Piano Roll](bend.png)

Click **Vel** at the lower left of the Piano Roll to switch lanes. Drag to paint points, hold Alt to ignore the grid, hold Shift to return to the default value, or right-click a point to remove it. Each stroke is one undo step. The lane menu can clear that controller throughout the source clip. Moving or copying a clip includes its controller data. Each track uses one channel for playback. Controller events on overlapping clips share that channel.

The **Recording offset** removes a fixed number of milliseconds from the beginning of recorded audio. If you have a measured round-trip delay, test a short take before using that setting for a session. A missing-frame warning means part of the input did not arrive in time. Check the device, try a larger desktop output buffer and listen back before recording more. The app remembers recording preferences. Monitoring is always off at launch.

If the desktop output disconnects during recording, NowDAW keeps the input already buffered and switches to an offline transport. Save, reconnect the interface and reapply **Audio & MIDI** settings. A capture queue overrun leaves silence in the missing interval so later material keeps its timing.

## Arrange and edit

To smooth a transition, select adjacent or overlapping audio clips on one track and press **Cmd/Ctrl+F**. In the Takes panel **Blend cuts** selects the active audio comp for you. The preview shows the first transition and its actual length. **Auto** uses linear fades for a split in continuous material, and equal-power fades for different signals. You can override that choice for all selected cuts.

![Crossfade controls showing the handover between two takes](crossfade.png)

An existing overlap sets the fade length. At a cut, the app reveals unused source audio around the boundary, starting with 10 ms. If one side has less material, the transition can shift or shorten. If both run out, overlap the regions manually first. Applying the fades leaves the original audio intact. One undo restores every selected cut.

- Double-click an empty instrument lane to create a one-bar clip. An empty audio lane opens the import picker. Drag files over the window to import at the snapped playhead.
- Select an item and use Shift-click or a selection rectangle to extend the selection. Drag the middle of a clip to move it. Hold Alt to copy. Drag the edges to trim. Drag the upper corners for fades. Right-click for clip actions.
- Press Cmd/Ctrl+J or choose **Consolidate clips** to combine the selected unmuted clips into one region per track. Audio includes the clip-level edits and any gaps, before inserts and mixer controls. Original sources remain in Project Media. MIDI keeps visible notes, applies clip transposition and preserves the two outside fades. Different clip gains become velocity changes. Individual internal MIDI fades are lost. Undo restores the original regions.
- Click the lower ruler to seek. Drag across the upper ruler to set the loop. Double-click the top strip to name a marker. Click the marker to jump to it, or drag its name to change the position.
- In the Piano Roll, double-click to add a note or select Draw. Drag notes to change onset and pitch, drag their ends for length, or edit the velocity bars. Set quantization strength and swing in Clip settings. Press Q to apply to the selected notes or the clip.
- Press **T** or open **MIDI tools**. Choose a scale guide and root to highlight playable rows. Enable snapping to constrain newly drawn notes. The guide follows clip transposition. It leaves performances and drum pads untouched. You can also set the guide in Project settings.
- MIDI tools affect selected notes, or all visible notes if the selection is empty. **Fit to scale** with zero steps maps pitches to the closest scale tones. Add steps to move by scale degree. **Legato** extends each group to the next onset. **Reverse** mirrors timing. **Adjust velocity** scales then offsets values. **Humanize** varies timing and velocity while keeping chord onsets together. Reuse a seed to repeat a variation.
- The Audio Editor shows the waveform and fade handles. Click to seek and double-click to split. Reverse, speed and transposition change how the source is read. The **Transpose** control changes playback rate along with pitch. Extending an audio clip beyond the recording adds silence.
- To change duration and pitch independently, use **Time & pitch** in the Audio Editor or the clip menu. For a four-bar part in 4/4, set the length to 16 beats or make a four-bar loop and choose **Fit loop length**. The clip stays at its current start. Set pitch in semitones, down or up one octave. **Apply** creates a source for the visible range with its existing speed and reverse settings baked in. Undo restores the previous clip. The original source also remains accessible in Project Media.
- Time stretching works best on steady sounds. Listen for softened or doubled attacks on percussion. The length and the stretch needed to compensate for pitch are limited to 25–400%. Desktop processing runs in the background and can be cancelled with Esc. Longer clips may briefly pause the web editor.

### Rearrange the song

Drag in the top ruler to mark the part you want to work on. Right-click **Loop** or press **Cmd/Ctrl+Shift+D**. The [section preview](section.png) shows the timeline above and the proposed result below. Adjust Start and End in bars or quarter-note beats. **Use loop** restores the original selection. The end belongs to the following section.

- **Repeat section** places a copy immediately after the source and moves the loop to the copy.
- **Insert silence** opens an empty space of the selected length at Start. Insert tails may still ring into the gap.
- **Delete time** removes the selection and moves later material up to the start.

Changes apply to all tracks, including muted clips, take lanes, markers, mixer and device automation, tempo and meter. Crossings are split at the boundaries. The two sides of a take can be comped independently. Project Media keeps original recordings. Undo restores the previous arrangement in one step.

### Drum Grid

![Eight drum lanes with velocity controls below the arrangement](drum-grid.png)

The kit editor displays sixteen steps at the current grid interval. Toggle a cell, drag horizontally to paint or erase a run, and drag the velocity bars to vary the accents. Page through longer clips or open the piano roll to edit off-grid hits. The sequencer writes ordinary MIDI notes.

### Sample a recording

Right-click an audio clip. **Create sampler** puts its visible recording on a new pitched track. Play it from the keyboard in Devices. The **Root** note plays the zone at its base pitch. **Slice to drum kit** splits the source into eight equal intervals, assigns them to A S D F G H J K, adds editable MIDI triggers and mutes the original clip. The kit follows the clip’s timing, playback rate, channel choice, gain and direction. Track effects, automation and fades stay with the original. Undo removes the new track and restores the original.

![A sample assigned to the first drum pad with a waveform and trim controls](sampler.png)

Right-click a pad in Devices or its row label in the Drum Grid. For a pitched sampler, choose **Edit zone**. Select project audio or use **Load file**. Drag either edge in the waveform or type start and end frames. The end frame is exclusive. Change tuning, gain, pan, channel choice or direction. **Preview** plays the selection at reduced level without affecting the transport or any take.

- **Gate** holds the sound while the key is down and uses the instrument release.
- **One-shot** plays the slice through after key release. Stop or Escape silences live hits. The end of a MIDI clip cuts off scheduled samples.
- **Loop** repeats the range while held. **Blend** crossfades the end with the beginning up to half of the slice length.

Change several pads before **Apply pads** to keep those edits in one undo step. Reset returns a pad to its synthesized sound. All mappings reference the same sources in Project Media.

### Project Media

![Project Media showing the starter session’s reusable sources and cue playback](media.png)

Open **Project Media** with Cmd/Ctrl+B. Search by name and use the play button to preview a source at reduced level. This cue is separate from the arrangement and is excluded from recording and export. Insert uses the selected audio track or creates one. **Use as sampler** loads the selected sampler or adds a sampler track. Set its root note in Devices. Reusing an asset does not duplicate its PCM.

Removing a clip leaves its source available. **Remove unused** prunes sources with no clip, sampler or pending clipboard reference. You can undo that edit. The undo history may still hold the data in memory until older entries expire.

## Mix and print

Each track feeds its inserts, channel gain and pan, then the mix and post-fader sends. The reverb and tempo-synced delay returns feed the master. The master has its own gain and insert chain. A new project includes a limiter. The eight built-in devices are equalizer, compressor, low-pass filter, saturation, stereo delay, reverb, chorus and limiter.

To make a bass part duck under a kick, put a **Compressor** on the bass track in Devices. Open **Sidechain** and choose the kick track. Turn down Threshold until you hear the effect. The detector follows the source after its inserts and before its fader, pan and mute. Muting the kick keeps it available as a silent trigger. A bus can provide the trigger or receive compression. The menu excludes feedback paths. Soloing or printing the bass preserves the compression without adding the kick to the output. Choose **Internal** to return to ordinary compression.

Select clips on tracks sharing one output and press **Cmd/Ctrl+G** to create a unity-gain mix bus. Alternatively choose **Mix bus** under **+**. Open the bus’s [Routing tab](routing.png) to add or remove inputs. You can nest buses and change the output from the mixer or the track menu. The menu excludes feedback paths. A bus has its own sends, inserts, fader and automation. Muting a bus silences its inputs. Soloing one member keeps its parent buses in the signal path. Removing a bus reconnects its members to its output.

Press **A** to show the automation controls. Select Volume, Pan, Reverb or Delay. Click or drag in the lane to draw changes. Right-click a point to remove it. In Trim mode a knob or fader shifts the existing envelope. With Touch enabled, movement writes points at the playhead. Releasing the control ends the undoable gesture.

For [insert automation](automation.png), click the curve icon next to a knob or an automatable plugin parameter in **Devices**. Its lane stays above the track list, even for master inserts. The lane follows the insert when you move it in the chain. Use the same Trim and Touch modes, or draw points directly. The trash icon clears just this parameter’s curve. The close button hides the lane and leaves automation active.

Use the track’s **Bounce in place** command to print its sound through the inserts. Choose how much tail to keep. This creates a stereo audio clip at the first audible region, mutes and disarms the original, and preserves its mixer settings on the new track. A bus print includes member processing and member send returns in the new recording. Its own mixer and downstream buses stay live. Use Undo to return to the original. You can also mute the printed track and unmute the original to revise the performance.

### Check a mix on speakers or headphones

Click the speaker by the top meter to open [Monitor output](monitor.png). **Mono** sums the channels at half level. **Side** plays half the difference between left and right. **Left** and **Right** send a single channel to both ears. **Swap** reverses the image. Choose **Stereo** to hear the normal signal.

The slider changes only the listening volume. **Dim** lowers it by a further 18 dB. Right-click the speaker to mute everything you hear, including the click and media preview. Recording, master metering, exports and the project stay unchanged. The listening level is saved on this device. The channel mode, mute and dim reset on launch.

### Native CLAP and VST3 plugins

On desktop open **Devices → Add device → Load CLAP or VST3**. Choose a trusted .clap library or .vst3 module. On Linux and Windows use the folder option for a VST3 bundle. Plugins run in the same process as NowDAW. Save your work before trying a new plugin.

Effects support one mono or stereo input bus and one mono or stereo output bus. Instruments accept note events, have no audio input and occupy the first slot on an instrument track. A library with several plugin classes adds them to the device menu.

Use the provided controls to edit published parameters, bypass, reorder or remove an insert. When a CLAP plugin supports a floating window, **Open editor** displays its own controls. Apply or close the plugin window to keep the changes as one edit. Cancel restores the prior state. VST3 plugins and CLAP plugins that require embedding use the generic controls. VST3 values are normalized or displayed as discrete step numbers. Reset returns published controls to their declared defaults.

The session retains identifiers, locations, exposed parameter values and optional plugin state snapshots up to 8 MiB each. Opening a project never loads its libraries automatically. Unavailable inserts are flagged. Bypass them or restore them before rendering an affected track.

Choose the missing insert in **Devices**, click **Relink** and locate a trusted copy of the same plugin. By default this updates every insert with the same format, identifier and previous path, including bypassed slots. Clear **Update matching inserts** to relink just this instance. NowDAW checks the saved state and controls before changing any paths. A moved library keeps its settings and automation. Undo restores the previous paths. Loading a trusted library at the original location leaves the project unchanged.

## Save, recover and export

A .now file includes its audio sources. Desktop saves write a temporary file next to the destination and atomically replace it after the write succeeds. A browser save starts a download.

The desktop editor takes a local recovery snapshot about every 30 seconds when changes are pending. To opt in on the web, choose **Audio & MIDI → Keep a recovery copy in this browser → Apply settings**. The browser stores one copy, including audio, in IndexedDB for the current site and browser profile. Turning the option off leaves the last copy available. Clearing site data removes it. Browser storage limits and eviction can affect availability.

The desktop editor also backs up the latest recording as you play. **Project menu → Recover last take** reopens the project as it was at the start of the take and keeps the complete audio and MIDI blocks written before interruption. Save the recovered project under a new name. The editor closes any held notes at the last recovery point. A crash can lose the latest fraction of a take or more if your disk is busy. Keep enough free space for the project and recording. A new recording replaces the previous backup once the first block reaches disk. Empty takes leave it intact.

The take backup is enabled by default on desktop. Turn off **Audio & MIDI → Back up the last take while recording** to stop future writes. Existing copies remain on the device. Both **Recording.take** and **Recovery.now** live in the platform’s local NowDAW data folder. Browser autosave covers committed takes.

Open the project menu and choose **Recover autosave**. This opens an unsaved copy so you can choose where to save it. A snapshot waits for recording, dialogs and active gestures to finish. A failed write is retried and leaves the previous copy intact. Projects share a single recovery slot on each platform. Save important work under its own name before closing.

WAV export supports 44.1, 48, 88.2 and 96 kHz in the editor, with 16-bit or 24-bit PCM or 32-bit float. A loop bounce includes the selected span and the chosen tail. Selected-track export includes master processing. Desktop stems render each source track through its downstream buses and sends, before master processing. **Stems by bus** keeps each top-level group together and writes a separate file for every ungrouped track. Use that mode to preserve the sound of a bus compressor reacting to all its members together. All stems start at time zero. Use an empty folder. Nonlinear master effects mean the sum can differ from the final stereo mix.

Choose **Analyze levels** to check the full mix, loop or selected track with the chosen effects and tail. Press Escape to cancel. The display shows integrated loudness in LUFS, an estimate of peaks between samples in dBTP, loudness range in LU, and RMS and sample peaks in dBFS. A negative stereo correlation is a reason to check how the mix sounds in mono. Very short or silent material can lack a loudness reading.

![Mix levels before export with the peak ceiling limiting the suggested boost](levels.png)

**Match loudness** applies a constant gain after master processing and before conversion to WAV. Drag or type the desired target and peak ceiling. The ceiling has priority, so a loud transient can keep the file below your loudness target. Boost is limited to 36 dB. The estimate assumes a repeatable render. A plugin that changes between passes can produce a different peak. The project and monitor level stay unchanged. Matching resets when you leave this dialog.

MIDI export writes unmuted MIDI clips, velocities, tempo, meter, major or minor key signature and markers at 960 ticks per quarter note. It preserves held notes across adjacent clip splits. Audio and plugin patches require the project or a rendered WAV. Import accepts metrical format 0 and 1 MIDI files. Tempo maps, time signature changes and supported keys are imported into an empty arrangement. Import into an existing arrangement keeps its tempo and meter maps. Sustain-pedal events extend note lengths. Arbitrary controller curves and timecode-based MIDI files are unsupported.

## Keyboard reference

Use Cmd on macOS and Ctrl on Windows or Linux. Browser and system shortcuts may take priority. The menus expose the same actions.

| Keys | Action |
| --- | --- |
| Space, Enter or Home, End | Play or pause, return to start, jump to the end |
| R, P, L, C | Record, toggle punch, loop, click |
| Shift+P | Toggle loop recording with take lanes |
| Shift+M, Shift+D, Shift+U | Toggle mono, dim or mute on the monitor output |
| 1, 2, 3, 4 | Select, draw, split, erase |
| A, G, Q, T | Automation, snap, quantize, MIDI tools |
| E, M, V, Tab | Editor, mixer, devices, collapse or restore the panel |
| K, Cmd/Ctrl+K, Escape | Enter keyboard mode, toggle it, exit or stop a take |
| Cmd/Ctrl+T, Cmd/Ctrl+Shift+T | New audio or instrument track |
| Cmd/Ctrl+D, E, J, L | Duplicate, split at playhead, consolidate, loop selection |
| Cmd/Ctrl+Shift+D | Repeat a section, insert silence or delete time |
| Cmd/Ctrl+/ | Find commands, tracks, clips and markers |
| Cmd/Ctrl+F | Crossfade adjoining audio clips |
| Cmd/Ctrl+A, C, X, V | Select all, copy, cut, paste |
| Cmd/Ctrl+Z, Cmd/Ctrl+Shift+Z | Undo, redo |
| Cursor keys, Shift+cursor keys | Nudge or transpose, use larger intervals |
| Cmd/Ctrl+N, O, S, Shift+S | New, open, save, save as |
| Cmd/Ctrl+I, B, Shift+E | Import, Project Media, export |
| F1 | Show keyboard help |
