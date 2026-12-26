// Feed real pointer and keyboard events to the same panels used on both platforms.
use super::*;

struct Harness {
    ctx: egui::Context,
    studio: Studio,
    time: f64,
}

impl Harness {
    fn new() -> Self {
        let ctx = egui::Context::default();
        let studio = Studio::new(
            &ctx,
            Session::new(starter()).unwrap(),
            Files::new(None),
            None,
        );
        let mut h = Self {
            ctx,
            studio,
            time: 0.,
        };
        h.idle(3);
        h
    }
    fn input(&mut self, events: Vec<Event>) {
        self.time += 1. / 60.;
        let input = RawInput {
            screen_rect: Some(box_at(0., 0., 1440., 920.)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let _ = self.ctx.run(input, |ctx| self.studio.draw(ctx));
    }
    fn idle(&mut self, frames: u32) {
        for _ in 0..frames {
            self.input(vec![])
        }
    }
    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.input(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    fn click(&mut self, x: f32, y: f32) {
        let pos = pos2(x, y);
        self.button(pos, true);
        self.button(pos, false);
        self.idle(1);
    }
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.button(from, true);
        for n in 1..=4 {
            self.input(vec![Event::PointerMoved(from.lerp(to, n as f32 / 4.))]);
        }
        self.button(to, false);
        self.idle(1);
    }
    fn key(&mut self, key: Key, pressed: bool, modifiers: Modifiers) {
        self.input(vec![Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        }])
    }
    fn shortcut(&mut self, key: Key, m: Modifiers) {
        self.key(key, true, m);
        self.key(key, false, m);
    }
    fn press(&mut self, key: Key) {
        self.shortcut(key, Modifiers::NONE)
    }
    fn cmd(&mut self, key: Key) {
        self.shortcut(key, Modifiers::COMMAND)
    }
}
#[test]
fn live_selection_reads_the_editor_and_rejects_stale_or_invalid_focus_requests() {
    use crate::agent::{Access, Agent};
    use serde_json::{Value, json};
    let dir = tempfile::tempdir().unwrap();
    let mut agent = Agent::new(dir.path()).unwrap();
    let mut h = Harness::new();
    let track = h.studio.p().tracks[2].id;
    let clip = h.studio.p().tracks[2].clips[2].id;
    let send = |h: &mut Harness, agent: &mut Agent, name: &str, args: Value, recording: bool| {
        let studio = &mut h.studio;
        let message = json!({"jsonrpc":"2.0","method":"tools/call","id":9,"params":{"name":name,"arguments":args}});
        let access = Access {
            session: &mut studio.session,
            audio: Some(&mut studio.audio),
            editor: Some(&mut studio.view),
            recording,
            editing: false,
            library: None,
        };
        agent.respond(message, access).unwrap()["result"].take()
    };
    let result = send(
        &mut h,
        &mut agent,
        "focus",
        json!({"clip":clip,"notes":[2,0],"if_revision":0}),
        false,
    );
    assert_eq!(result["isError"], false, "{result}");
    h.idle(2);
    let selected =
        send(&mut h, &mut agent, "selection", json!({}), true)["structuredContent"].take();
    assert_eq!(selected["recording"], true);
    assert_eq!(selected["track"], track);
    assert_eq!(selected["clip"], clip);
    assert_eq!(selected["notes"], json!([0, 2]));
    assert_eq!(selected["focus"], "notes");
    assert_eq!(selected["playing"], false);
    let before = h.studio.view.notes.clone();
    for (recording, args) in [
        (false, json!({"track":0,"clip":clip})),
        (false, json!({"clip":clip,"notes":[99999]})),
        (false, json!({"clip":clip,"notes":[-1]})),
        (false, json!({"track":0,"if_revision":1})),
        (true, json!({"track":track})),
    ] {
        assert_eq!(
            send(&mut h, &mut agent, "focus", args, recording)["isError"],
            true
        );
        assert_eq!(h.studio.view.notes, before);
        assert_eq!(h.studio.view.clip, Some(clip));
    }
    let result = send(
        &mut h,
        &mut agent,
        "focus",
        json!({"track":0,"pane":"devices"}),
        false,
    );
    assert_eq!(result["structuredContent"]["track"], 0);
    assert!(h.studio.view.master && h.studio.view.pane == Pane::Devices);
    assert!(!h.studio.session.dirty());
    assert_eq!(h.studio.session.revision(), 0);
}

#[test]
fn quick_search_finds_existing_devices_and_clips_without_dirtying_the_song() {
    let mut h = Harness::new();
    let search = |h: &mut Harness, query: &str| {
        h.cmd(Key::Slash);
        h.idle(2);
        assert!(matches!(h.studio.dialog, Some(Dialog::Find(_))));
        h.input(vec![Event::Text(query.into())]);
        h.press(Key::Enter);
        h.idle(2);
    };
    search(&mut h, "Electric Keys Chorus");
    assert!(h.studio.view.pane == Pane::Devices);
    assert_eq!(h.studio.view.track, h.studio.p().tracks[2].id);
    let i = h.studio.view.fx_index;
    assert_eq!(h.studio.p().tracks[2].effects[i - 1].kind, FxKind::Chorus);
    search(&mut h, "Bassline B");
    assert_eq!(h.studio.selected().unwrap().name, "Bassline B");
    assert!(!h.studio.session.dirty());
    search(&mut h, "add room reverb");
    assert_eq!(
        h.studio.p().tracks[1].effects.last().unwrap().kind,
        FxKind::Reverb
    );
    assert_eq!(h.studio.session.revision(), 1);
    h.cmd(Key::Z);
    assert!(!h.studio.session.dirty());
    search(&mut h, "tempo map");
    assert!(matches!(h.studio.dialog, Some(Dialog::Tempo(_))));
}

#[test]
fn monitoring_shortcuts_never_change_project_history() {
    let mut h = Harness::new();
    for key in [Key::M, Key::D, Key::U] {
        h.shortcut(key, Modifiers::SHIFT);
    }
    assert_eq!(h.studio.monitor.mode, ListenMode::Mono);
    assert!(h.studio.monitor.dim && h.studio.monitor.mute);
    h.studio.monitor.level_db = -12.;
    assert_eq!(h.studio.preferences().monitor_db, -12.);
    assert_eq!(h.studio.session.revision(), 0);
}

#[test]
fn timeline_edits_are_individually_undoable() {
    let mut h = Harness::new();
    let clip = h.studio.p().tracks[0].clips[0].clone();
    h.click(420., 181.);
    assert_eq!(h.studio.view.clip, Some(clip.id));
    h.drag(pos2(400., 181.), pos2(474., 181.));
    assert_eq!(h.studio.selected().unwrap().beat, clip.beat + 4.);
    h.cmd(Key::Z);
    assert_eq!(h.studio.selected().unwrap().beat, clip.beat);
    assert!(!h.studio.session.dirty());
    h.press(Key::Num3);
    h.click(400., 181.);
    let split = h.studio.selected().unwrap();
    assert_ne!(split.id, clip.id);
    assert_eq!(split.beat, 8.);
    assert_eq!(split.end(), clip.end());
    h.cmd(Key::L);
    assert!(h.studio.flags.cycle);
    assert_eq!(h.studio.p().cycle.start, 8.);
    // Audio transport rounds to the nearest sample frame.
    assert!(
        (h.studio.beat() - 8.).abs() < h.studio.p().bpm / (60. * h.studio.audio.client.rate as f64)
    );
    h.cmd(Key::Z);
    h.cmd(Key::Z);
    assert_eq!(h.studio.p().clip(clip.id).unwrap().length, clip.length);
    assert!(!h.studio.session.dirty());
}
#[test]
fn draw_transpose_copy_and_restore_notes() {
    let mut h = Harness::new();
    let initial = h.studio.selected().unwrap().notes().len();
    h.press(Key::Num2);
    h.click(800., 658.);
    assert_eq!(h.studio.selected().unwrap().notes().len(), initial + 1);
    let note = h.studio.selected().unwrap().notes()[initial];
    h.press(Key::ArrowUp);
    assert_eq!(
        h.studio.selected().unwrap().notes()[initial].key,
        note.key + 1
    );
    h.cmd(Key::C);
    h.press(Key::Delete);
    assert_eq!(h.studio.selected().unwrap().notes().len(), initial);
    h.cmd(Key::V);
    let pasted = h.studio.selected().unwrap().notes();
    assert_eq!(pasted.len(), initial + 1);
    assert_eq!(pasted[initial].beat, 0.);
    assert_eq!(pasted[initial].key, note.key + 1);
    for _ in 0..4 {
        h.cmd(Key::Z)
    }
    assert_eq!(h.studio.selected().unwrap().notes().len(), initial);
    assert!(!h.studio.session.dirty());
}
#[test]
fn mixer_controls_and_automation_target_the_right_track() {
    let mut h = Harness::new();
    h.click(178., 605.);
    assert!(h.studio.view.pane == Pane::Mixer);
    h.click(78., 193.);
    h.click(102., 253.);
    h.click(126., 314.);
    assert!(h.studio.p().tracks[0].mute);
    assert!(h.studio.p().tracks[1].solo);
    assert!(h.studio.p().tracks[2].armed);
    h.press(Key::A);
    h.click(400., 181.);
    let points = &h.studio.p().tracks[0].automation[0];
    assert!(points.iter().any(|pt| pt.beat == 8.));
    h.cmd(Key::Z);
    assert!(
        !h.studio.p().tracks[0].automation[0]
            .iter()
            .any(|pt| pt.beat == 8.)
    );
}
#[test]
fn record_keyboard_take_stop_and_release_keys_in_popups() {
    let mut h = Harness::new();
    h.studio.count_in = false;
    let original = h.studio.p().tracks[2].clips.len();
    h.press(Key::R);
    assert!(h.studio.locked());
    assert!(h.studio.view.keyboard);
    h.key(Key::A, true, Modifiers::NONE);
    h.idle(4);
    assert!(h.studio.held[60]);
    h.press(Key::F1);
    assert!(h.studio.dialog.is_some());
    h.key(Key::A, false, Modifiers::NONE);
    assert!(!h.studio.held[60]);
    h.press(Key::Escape);
    h.idle(2);
    h.press(Key::Space);
    h.idle(3);
    assert!(!h.studio.locked());
    let take = h.studio.selected().unwrap();
    assert_eq!(take.notes().len(), 1);
    assert_eq!(take.notes()[0].key, 60);
    assert!(take.notes()[0].length > 0.);
    h.press(Key::Escape);
    assert!(!h.studio.view.keyboard);
    h.cmd(Key::Z);
    assert_eq!(h.studio.p().tracks[2].clips.len(), original);
}

#[test]
fn measurement_is_tied_to_the_exact_mix_and_selection() {
    let mut h = Harness::new();
    let finish = |h: &mut Harness| {
        let start = Instant::now();
        while h.studio.files.busy() && start.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(5));
            h.idle(1);
        }
        assert!(!h.studio.files.busy());
    };
    h.studio.files.mode = files::ExportMode::Loop;
    h.studio
        .session
        .edit("Short range", |p| {
            p.cycle = Region { start: 0., end: 2. };
            Ok(())
        })
        .unwrap();
    h.studio.export.tail = 0.;
    h.studio.analyze_mix().unwrap();
    finish(&mut h);
    assert!(matches!(h.studio.dialog, Some(Dialog::Levels(_))));
    h.press(Key::Escape);
    h.studio.analyze_mix().unwrap();
    h.studio.new_track(Voice::Keys);
    finish(&mut h);
    assert!(h.studio.dialog.is_none());
    h.studio.files.mode = files::ExportMode::Track;
    h.studio
        .view
        .select_track(h.studio.session.project().tracks[0].id);
    let first = h.studio.measurement();
    h.studio
        .view
        .select_track(h.studio.session.project().tracks[1].id);
    assert!(first != h.studio.measurement());
}

#[test]
fn save_then_continue_checks_the_saved_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.now");
    let mut h = Harness::new();
    h.studio.files.path = Some(path.clone());
    h.studio.new_track(Voice::Keys);
    h.studio.save_then(false, Some(dialogs::Next::New(false)));
    h.studio.new_track(Voice::Pad);
    let finish = |s: &mut Studio| {
        let start = Instant::now();
        while s.files.busy() {
            assert!(start.elapsed().as_secs() < 10);
            s.poll_files(&h.ctx);
            std::thread::yield_now();
        }
    };
    finish(&mut h.studio);
    assert_eq!(crate::storage::load(&path).unwrap().tracks.len(), 8);
    assert_eq!(h.studio.p().tracks.len(), 9);
    assert!(h.studio.session.dirty());
    h.studio.undo(false);
    assert!(!h.studio.session.dirty());
    h.studio.save_then(false, Some(dialogs::Next::New(false)));
    finish(&mut h.studio);
    assert!(h.studio.p().tracks.is_empty());
    assert!(!h.studio.session.dirty());
    assert!(h.studio.files.path.is_none());
}

#[test]
fn drum_grid_writes_midi_paints_and_preserves_free_timing() {
    let mut h = Harness::new();
    h.studio.new_track(Voice::Drums);
    let id = h.studio.new_midi(h.studio.view.track, 0., 8.).unwrap();
    let loose = Note {
        key: 43,
        velocity: 83,
        beat: 0.337,
        length: 0.16,
    };
    h.studio.edit("Test off-grid note", |p| {
        p.clip_mut(id)?.notes_mut()?.push(loose);
        Ok(())
    });
    h.idle(3);
    h.click(288., 668.);
    assert_eq!(h.studio.selected().unwrap().notes()[1].key, 36);
    h.drag(pos2(288., 699.), pos2(511., 699.));
    assert_eq!(
        h.studio
            .selected()
            .unwrap()
            .notes()
            .iter()
            .filter(|n| n.key == 38)
            .count(),
        4
    );
    h.cmd(Key::Z);
    assert_eq!(h.studio.selected().unwrap().notes().len(), 2);
    h.click(1247., 605.);
    h.click(288., 668.);
    assert_eq!(h.studio.selected().unwrap().notes()[2].beat, 4.);
    h.click(1291., 605.);
    assert!(h.studio.view.drums.roll);
    assert_eq!(h.studio.selected().unwrap().notes()[0], loose);
    h.press(Key::K);
    h.key(Key::A, true, Modifiers::NONE);
    assert!(h.studio.held[36]);
    h.key(Key::A, false, Modifiers::NONE);
    assert!(!h.studio.held[36]);
}

#[test]
fn automation_touch_leaves_outside_points_and_trims_as_one_gesture() {
    let mut h = Harness::new();
    let track = h.studio.view.track;
    let lane = Lane::Volume;
    let points = vec![
        Point {
            beat: 0.,
            value: -8.,
        },
        Point {
            beat: 2.,
            value: -10.,
        },
        Point {
            beat: 4.,
            value: -12.,
        },
    ];
    h.studio.command(
        "Envelope",
        Edit::Automation {
            track,
            lane,
            points: points.clone(),
        },
    );
    h.studio.view.automation = Some(Target::Mix(lane));
    h.studio.view.touch_write = true;
    for (beat, v) in [(1., -11.), (2., -16.), (3., -17.)] {
        h.studio.seek(beat);
        h.studio.mix_change(track, lane, v);
    }
    h.studio.session.finish();
    let t = h.studio.p().track(track).unwrap();
    assert_eq!(t.value(lane, 2.), -16.);
    assert_eq!(t.value(lane, 0.), -8.);
    assert_eq!(t.value(lane, 4.), -12.);
    h.studio.undo(false);
    assert_eq!(h.studio.p().track(track).unwrap().automation[0], points);
    h.studio.view.touch_write = false;
    h.studio.seek(2.);
    h.studio.mix_change(track, lane, -7.);
    h.studio.session.finish();
    let t = h.studio.p().track(track).unwrap();
    assert_eq!(t.value(lane, 0.), -5.);
    assert_eq!(t.value(lane, 4.), -9.);
}

#[test]
fn markers_seek_to_exact_beats_and_drag_as_a_single_edit() {
    let mut h = Harness::new();
    h.click(582., 118.);
    assert!(
        (h.studio.beat() - 16.).abs() < 0.0001,
        "{}",
        h.studio.beat()
    );
    h.drag(pos2(582., 118.), pos2(656., 118.));
    assert_eq!(h.studio.p().markers[1].beat, 20.);
    assert_eq!(h.studio.p().markers[1].name, "Verse");
    h.cmd(Key::Z);
    assert_eq!(h.studio.p().markers[1].beat, 16.);
    assert!(!h.studio.session.dirty());
}
#[test]
fn project_media_inserts_a_shared_source_and_creates_a_sampler() {
    let mut h = Harness::new();
    let n = h.studio.p().assets.len();
    let id = *h.studio.p().assets.keys().next().unwrap();
    let uses = h.studio.p().asset_usage()[&id];
    h.cmd(Key::B);
    h.idle(3);
    assert!(matches!(h.studio.dialog, Some(Dialog::Media(_))));
    h.press(Key::Escape);
    h.idle(2);
    assert!(h.studio.dialog.is_none());
    h.studio.place_media(id, false);
    assert_eq!(h.studio.p().assets.len(), n);
    assert_eq!(h.studio.p().asset_usage()[&id], uses + 1);
    assert!(matches!(h.studio.selected().unwrap().content,Content::Audio{asset,..} if asset==id));
    h.studio.place_media(id, true);
    let t = h.studio.p().track(h.studio.view.track).unwrap();
    assert_eq!(t.instrument.voice, Voice::Sampler);
    assert_eq!(t.instrument.sample, Some(id));
    assert_eq!(h.studio.p().asset_usage()[&id], uses + 2);
    h.cmd(Key::Z);
    h.cmd(Key::Z);
    assert_eq!(h.studio.p().asset_usage()[&id], uses);
    assert!(!h.studio.session.dirty());
}

#[test]
fn disconnected_output_releases_recording_and_preserves_a_buffered_take() {
    let mut h = Harness::new();
    let track = h.studio.p().tracks[0].id;
    let original = h.studio.p().tracks[0].clips.len();
    h.studio.edit("Arm", |p| {
        p.track_mut(track)?.armed = true;
        Ok(())
    });
    h.studio.audio.settings.output = "Recover this device".into();
    let (mut client, mut rt) = crate::audio::pair(dsp::Graph::new(h.studio.p(), 44100).unwrap());
    let (mut send, input) = rtrb::RingBuffer::new(700);
    for _ in 0..600 {
        send.push([0.25, -0.5]).unwrap();
    }
    client.input(Some(input)).unwrap();
    client.transport(0., true, Some(0.)).unwrap();
    rt.process(&mut [dsp::SILENCE; 600]);
    h.studio.audio.client = client;
    h.studio.take = Some(Take::new(h.studio.p(), 0.).unwrap());
    h.studio.flags.monitor = true;
    h.studio.stop(false);
    assert!(!h.studio.audio.client.synced());
    drop(rt);
    h.studio.audio.simulate_loss();
    h.idle(3);
    assert!(!h.studio.locked());
    assert!(!h.studio.flags.monitor);
    assert!(!h.studio.playing());
    assert!(
        h.studio
            .audio
            .issue
            .as_ref()
            .unwrap()
            .contains("disconnected")
    );
    assert_eq!(h.studio.audio.settings.output, "Recover this device");
    let p = h.studio.p();
    assert_eq!(p.tracks[0].clips.len(), original + 1);
    let Content::Audio { asset, .. } = p.tracks[0].clips.last().unwrap().content else {
        panic!()
    };
    assert_eq!(p.assets[&asset].frames.as_slice(), &[[0.25, -0.5]; 600]);
    assert_eq!(p.assets[&asset].rate, 44100);
    assert_eq!(h.studio.audio.client.rate, 44100);
    h.cmd(Key::Z);
    assert_eq!(h.studio.p().tracks[0].clips.len(), original);
    h.press(Key::Space);
    h.idle(3);
    assert!(h.studio.playing());
}

#[test]
fn midi_tools_and_scale_snap_audition_transposed_pitch() {
    let mut h = Harness::new();
    h.click(1033., 605.);
    assert!(matches!(h.studio.dialog, Some(Dialog::MidiTools(_))));
    h.press(Key::Escape);
    h.idle(2);
    h.press(Key::T);
    assert!(matches!(h.studio.dialog, Some(Dialog::MidiTools(_))));
    h.press(Key::Escape);
    h.idle(2);
    h.press(Key::Num2);
    h.click(800., 658.);
    let original = h.studio.selected().unwrap().notes().last().unwrap().key;
    h.cmd(Key::Z);
    let id = h.studio.view.clip.unwrap();
    let shift = 2;
    let key = MusicalKey {
        root: (original + 1) % 12,
        scale: Scale::MinorPentatonic,
        snap: true,
    };
    h.studio.edit("Scale", |p| {
        p.key = Some(key);
        p.clip_mut(id)?.transpose = shift;
        Ok(())
    });
    h.idle(1);
    h.click(800., 658.);
    let snapped = h.studio.selected().unwrap().notes().last().unwrap().key;
    assert_eq!(snapped, original - 1);
    assert_eq!(h.studio.audition.unwrap().0, snapped + 2);
    assert!(key.contains(snapped + 2));
    h.cmd(Key::Z);
    h.cmd(Key::Z);
    assert!(h.studio.p().key.is_none());
}

#[test]
fn command_j_joins_selected_regions_in_one_undo_step() {
    let mut h = Harness::new();
    let track = h.studio.view.track;
    let original = &h.studio.p().track(track).unwrap().clips;
    let count = original.len();
    let first = original[0].id;
    let second = original[1].id;
    let beat = original[0].beat;
    let end = original[1].end();
    h.studio.view.clips.insert(second);
    h.cmd(Key::J);
    let at = Instant::now();
    while h.studio.files.busy() && at.elapsed() < Duration::from_secs(5) {
        h.idle(1);
    }
    assert!(!h.studio.files.busy());
    assert_eq!(h.studio.p().track(track).unwrap().clips.len(), count - 1);
    let c = h.studio.selected().unwrap();
    assert_eq!((c.beat, c.end()), (beat, end));
    assert_ne!(c.id, first);
    assert_eq!(h.studio.view.clips.len(), 1);
    h.cmd(Key::Z);
    assert_eq!(h.studio.p().track(track).unwrap().clips.len(), count);
    assert!(h.studio.p().clip(first).is_ok() && h.studio.p().clip(second).is_ok());
}

#[test]
fn edit_an_insert_curve_from_its_knob_and_remove_it_by_id() {
    let mut h = Harness::new();
    h.press(Key::V);
    h.idle(2);
    h.click(90., 710.);
    assert_eq!(h.studio.view.fx_index, 1);
    let track = h.studio.view.track;
    let effect = h.studio.p().track(track).unwrap().effects[0].id;
    let control = ControlId::Knob(0);
    h.click(433., 692.);
    let target = Target::Insert {
        track,
        effect,
        control,
    };
    assert!(h.studio.view.automation == Some(target));
    h.click(400., 220.);
    h.click(695., 170.);
    let curve = target.points(h.studio.p(), track).unwrap().to_vec();
    assert_eq!(curve.len(), 2);
    assert_eq!(curve[0].beat, 8.);
    assert!(curve[1].value > curve[0].value);
    h.drag(pos2(400., 220.), pos2(474., 180.));
    let moved = target.points(h.studio.p(), track).unwrap();
    assert_eq!(moved[0].beat, 12.);
    assert!(moved[0].value > curve[0].value);
    h.cmd(Key::Z);
    assert_eq!(target.points(h.studio.p(), track).unwrap(), curve);
    h.studio.view.touch_write = true;
    h.studio.seek(10.);
    h.studio.control_change(track, target, 0.65);
    h.studio.session.finish();
    assert_eq!(target.value(h.studio.p(), track, 10.).unwrap(), 0.65);
    h.cmd(Key::Z);
    h.studio.clear_curve(track, target);
    assert!(target.points(h.studio.p(), track).unwrap().is_empty());
    h.cmd(Key::Z);
    assert_eq!(target.points(h.studio.p(), track).unwrap(), curve);
    h.studio
        .command("Remove insert", Edit::DeleteEffect { track, effect });
    h.idle(1);
    assert!(h.studio.view.automation.is_none());
}

#[test]
fn grouping_and_clicking_bus_members_changes_only_the_output_path() {
    let mut h = Harness::new();
    let source = h.studio.view.track;
    let drums = h.studio.p().tracks[0].id;
    let before = h.studio.p().tracks.len();
    h.cmd(Key::G);
    h.idle(4);
    let bus = h.studio.view.track;
    assert!(h.studio.p().track(bus).unwrap().is_bus());
    assert_eq!(h.studio.p().track(source).unwrap().output, bus);
    assert_eq!(h.studio.p().track(drums).unwrap().output, 0);
    h.click(80., 729.);
    assert_eq!(h.studio.p().track(drums).unwrap().output, bus);
    h.click(80., 729.);
    assert_eq!(h.studio.p().track(drums).unwrap().output, 0);
    h.press(Key::R);
    assert!(!h.studio.locked());
    assert!(!h.studio.p().tracks.iter().any(|t| t.armed));
    for _ in 0..3 {
        h.cmd(Key::Z);
    }
    assert_eq!(h.studio.p().tracks.len(), before);
    assert_eq!(h.studio.p().track(source).unwrap().output, 0);
    assert!(!h.studio.session.dirty());
}

#[test]
fn choose_a_pass_and_drag_a_comp_section_from_an_alternate() {
    let mut h = Harness::new();
    let track = h.studio.view.track;
    let active = h
        .studio
        .edit("Test passes", |p| {
            let passes = (0..3)
                .map(|i| {
                    Clip::midi(
                        0,
                        format!("Pass {}", i + 1),
                        0.,
                        4.,
                        vec![Note {
                            beat: 0.,
                            length: 4.,
                            key: 48 + i,
                            velocity: 85,
                        }],
                    )
                })
                .collect();
            p.add_takes(track, passes, 2)
        })
        .unwrap();
    h.studio.select(active);
    h.studio.view.pane(Pane::Takes);
    h.idle(5);
    let source = h.studio.p().track(track).unwrap().takes[0].passes.clone();
    h.click(650., 724.);
    assert_eq!(h.studio.selected().unwrap().take, Some(source[0].id));
    h.drag(pos2(480., 780.), pos2(1100., 780.));
    let comp = h.studio.selected().unwrap();
    assert_eq!(comp.take, Some(source[1].id));
    assert_eq!((comp.beat, comp.length), (1., 2.));
    let linked = |h: &Harness| {
        h.studio
            .p()
            .track(track)
            .unwrap()
            .clips
            .iter()
            .filter(|c| c.take.is_some())
            .count()
    };
    assert_eq!(linked(&h), 3);
    h.click(1350., 647.);
    assert_eq!(linked(&h), 0);
    h.cmd(Key::Z);
    assert_eq!(linked(&h), 3);
    h.cmd(Key::Z);
    assert_eq!(linked(&h), 1);
}

#[test]
fn recover_last_take_opens_an_unsaved_snapshot_and_checks_for_newer_edits() {
    use crate::audio::journal::Journal;
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new();
    h.studio.journal = Journal::new(Some(dir.path().join("Recording.take")), true);
    h.studio.count_in = false;
    h.press(Key::R);
    h.key(Key::A, true, Modifiers::NONE);
    h.idle(5);
    h.key(Key::A, false, Modifiers::NONE);
    h.press(Key::Space);
    h.idle(3);
    let expected = project_header(h.studio.p()).unwrap();
    assert_eq!(h.studio.selected().unwrap().notes().len(), 1);
    let deadline = Instant::now() + Duration::from_secs(8);
    while h.studio.journal.available().is_none() {
        assert!(Instant::now() < deadline);
        h.idle(1);
    }
    h.studio.request(dialogs::Next::RecoverTake);
    assert!(matches!(
        h.studio.dialog,
        Some(Dialog::Confirm(dialogs::Next::RecoverTake))
    ));
    h.studio.dialog = None;
    h.studio.session.replace(Project::default()).unwrap();
    h.studio.request(dialogs::Next::RecoverTake);
    h.studio
        .session
        .edit("Newer", |p| {
            p.name = "Keep me".into();
            Ok(())
        })
        .unwrap();
    while h.studio.files.busy() {
        assert!(Instant::now() < deadline);
        h.idle(1);
    }
    assert_eq!(h.studio.p().name, "Keep me");
    h.studio.proceed(dialogs::Next::RecoverTake);
    while h.studio.files.busy() {
        assert!(Instant::now() < deadline);
        h.idle(1);
    }
    assert!(project_header(h.studio.p()).unwrap() == expected);
    assert!(h.studio.session.dirty());
    assert!(h.studio.files.path.is_none());
}

#[test]
fn hardware_key_highlights_follow_the_displayed_instrument_route() {
    let mut h = Harness::new();
    h.studio.edit("Split inputs", |p| {
        p.tracks[1].midi_channel = 10;
        p.tracks[2].midi_channel = 1;
        Ok(())
    });
    let bass = h.studio.p().tracks[1].id;
    let keys = h.studio.p().tracks[2].id;
    let omni = h.studio.p().tracks[3].id;
    let note = |channel, velocity| crate::audio::MidiActivity {
        channel,
        key: 60,
        velocity,
        controller: None,
        beat: 0.,
        recording: false,
    };
    for ch in [0, 1, 0, 10] {
        h.studio.hardware(note(ch, 100));
    }
    h.studio.hardware(note(10, 0));
    h.studio.view.select_track(bass);
    assert!(!h.studio.key_down(60));
    h.studio.view.select_track(keys);
    assert!(h.studio.key_down(60));
    h.studio.view.select_track(omni);
    assert!(h.studio.key_down(60));
    h.studio.hardware(note(0, 0));
    assert!(!h.studio.key_down(60));
    h.studio.view.select_track(keys);
    assert!(!h.studio.key_down(60));
}

#[test]
fn missing_insert_opens_explicit_relink_dialog_even_when_bypassed() {
    let mut h = Harness::new();
    let track = h.studio.view.track;
    let id = h
        .studio
        .edit("Test unresolved processor", |p| {
            let id = p.id();
            let mut fx = Effect::new(id, FxKind::Clap);
            fx.enabled = false;
            fx.external = Some(Box::new(External {
                path: "/moved/fixture.clap".to_owned(),
                identifier: "fixture".to_owned(),
                name: "Missing processor".to_owned(),
                instrument: false,
                state: None,
                params: vec![],
            }));
            p.fx_mut(track)?.push(fx);
            Ok(id)
        })
        .unwrap();
    let revision = h.studio.session.revision();
    h.studio.view.pane(Pane::Devices);
    h.studio.view.fx_index = h.studio.p().fx(track).unwrap().len();
    h.idle(3);
    h.click(1200., 651.);
    assert!(
        matches!(h.studio.dialog,Some(Dialog::Relink{track:t,id:slot,all:true}) if t==track && slot==id)
    );
    h.press(Key::Escape);
    assert!(h.studio.dialog.is_none());
    assert_eq!(h.studio.session.revision(), revision);
    assert!(h.studio.rack.library.descriptors().is_empty());
}

#[test]
fn desktop_review_auditions_each_graph_and_commits_only_on_apply() {
    use serde_json::json;
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let submit = |h: &mut Harness| {
        let request = json!({"jsonrpc":"2.0","id":9,"method":"apply","params":{"review":true,"if_revision":0,
            "label":"Compare at low level","ops":[{"op":"project","master_db":-72.}]
        }});
        let (live, recv) = crate::agent::Live::queued(dir.path(), request);
        h.studio.live = Some(live);
        for _ in 0..200 {
            h.idle(1);
            if matches!(h.studio.dialog, Some(Dialog::Review { .. })) {
                break;
            }
        }
        let reply = recv.try_recv().unwrap().unwrap();
        assert_eq!(reply["result"]["status"], "pending", "{reply}");
        h.idle(4);
        let dialog = h.studio.dialog.as_ref().unwrap();
        let id = egui::Id::new(("studio dialog", std::mem::discriminant(dialog), false));
        h.ctx.memory(|m| m.area_rect(id)).unwrap()
    };
    let peak = |h: &mut Harness| {
        let mut data = [[0.; 2]; 1024];
        let a = &mut h.studio.audio;
        a.client.transport(0., true, None).unwrap();
        a.render_test_block(&mut data);
        a.client.transport(0., false, None).unwrap();
        a.render_test_block(&mut [[0.; 2]; 16]);
        data.into_iter().flatten().map(f32::abs).fold(0., f32::max)
    };
    let rect = submit(&mut h);
    let initial = peak(&mut h);
    assert!(initial > 0.01);
    let x = rect.left() + 74.;
    h.click(x, rect.top() + 184.);
    assert!(
        matches!(
            h.studio.dialog,
            Some(Dialog::Review {
                alternate: true,
                ..
            })
        ),
        "{rect:?}"
    );
    assert!(peak(&mut h) < 0.001);
    assert!(!h.studio.session.dirty());
    assert_eq!(h.studio.session.revision(), 0);
    h.click(x, rect.top() + 108.);
    assert!((peak(&mut h) - initial).abs() < 0.0001);
    h.click(x, rect.top() + 184.);
    h.press(Key::Escape);
    assert!(h.studio.dialog.is_none());
    assert!(!h.studio.session.dirty());
    assert!((peak(&mut h) - initial).abs() < 0.0001);
    let rect = submit(&mut h);
    h.click(rect.right() - 48., rect.bottom() - 36.);
    assert!(h.studio.dialog.is_none());
    assert_eq!(h.studio.session.revision(), 1);
    assert_eq!(h.studio.session.undo_label(), Some("Compare at low level"));
    assert!(peak(&mut h) < 0.001);
    h.cmd(Key::Z);
    assert!(!h.studio.session.dirty());
    assert!((peak(&mut h) - initial).abs() < 0.0001);
}
