use super::*;

/// Print a single track's source and inserts. The destination keeps editable
/// fader, pan, send levels and automation. Master processing and shared
/// returns run once, at playback. The original source remains in the project.
///
/// Run inside a Session edit, or on a background snapshot with a revision
/// guard. No media or project state changes before the render succeeds.
pub fn bounce_track(
    project: &mut Project,
    track: Id,
    rate: u32,
    tail: f64,
    build: impl FnOnce(&Project, u32) -> Result<Graph>,
    progress: impl FnMut(f32) -> bool,
) -> Result<Id> {
    ensure!(project.tracks.len() < MAX_TRACKS, "no room for a new track");
    let source_index = project
        .tracks
        .iter()
        .position(|t| t.id == track)
        .context("track not found")?;
    let source = &project.tracks[source_index];
    let isolated = pre_fader(project, track)?;
    let audible = isolated.audibility();
    let mut start = f64::INFINITY;
    let mut end = 0.0_f64;
    for clip in isolated
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, _)| audible[*i])
        .flat_map(|(_, t)| &t.clips)
        .filter(|c| !c.muted)
    {
        start = start.min(clip.beat);
        end = end.max(clip.end());
    }
    ensure!(start < end, "this track has no unmuted clips");
    let options = Bounce {
        rate,
        range: Some(Region { start, end }),
        tail,
        ..Bounce::default()
    };
    let (_, n) = options.bounds(project)?;
    ensure!(
        n <= project.free_frames() as u64,
        "not enough room for the audio in this project"
    );
    ensure!(
        project.timeline().after(start, n as f64 / rate as f64) <= MAX_BEAT,
        "track would extend beyond the timeline"
    );
    let mut graph = build(&isolated, rate)?;
    let mut frames = Vec::new();
    frames
        .try_reserve_exact(n as usize)
        .context("could not reserve audio memory")?;
    options.stream(&mut graph, progress, |data| {
        frames.extend_from_slice(data);
        Ok(())
    })?;
    let name = format!(
        "{} · Audio",
        source.name.chars().take(180).collect::<String>().trim_end()
    );
    let sample = Sample::new(name.clone(), rate, frames)?;
    let asset = project.add_sample(sample);
    let dest = project.add_track(name, Voice::Audio);
    let clip = project.add_audio(dest, start, asset)?;
    let mut printed = project.tracks.pop().expect("new track");
    let original = &mut project.tracks[source_index];
    printed.output = original.output;
    printed.color = original.color;
    printed.volume_db = original.volume_db;
    printed.pan = original.pan;
    printed.sends = original.sends;
    printed.automation = original.automation.clone();
    printed.mute = original.mute;
    printed.solo = original.solo;
    original.mute = true;
    original.solo = false;
    original.armed = false;
    project.tracks.insert(source_index + 1, printed);
    Ok(clip)
}

fn pre_fader(project: &Project, track: Id) -> Result<Project> {
    let mut isolated = project.clone();
    isolated.master_db = 0.;
    isolated.master_fx.clear();
    isolated.isolate(track, false)?;
    let insert = isolated.track_mut(track)?;
    insert.mute = false;
    insert.solo = false;
    insert.volume_db = 0.;
    insert.pan = 0.;
    insert.sends = [0.; 2];
    insert.automation = Default::default();
    Ok(isolated)
}

/// Replace unmuted selected regions with one clip per track. Audio is
/// printed before all inserts. MIDI retains note data, including unisons
/// and sustained notes crossing a cut. Muted regions are left alone.
/// Prepare the entire result before installing it so cancellation is atomic.
pub fn consolidate(
    project: &mut Project,
    clips: &[Id],
    rate: u32,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Vec<Id>> {
    use std::collections::BTreeSet;
    let selected: BTreeSet<_> = clips.iter().copied().collect();
    ensure!(!selected.is_empty(), "select clips first");
    let mut found = 0;
    let mut tracks = vec![];
    for track in &project.tracks {
        let mut enabled = false;
        for c in track.clips.iter().filter(|c| selected.contains(&c.id)) {
            found += 1;
            enabled |= !c.muted;
        }
        if enabled {
            tracks.push(track.id);
        }
    }
    ensure!(found == selected.len(), "selected clip not found");
    ensure!(!tracks.is_empty(), "select at least one unmuted clip");
    let mut draft = project.clone();
    let mut created = Vec::with_capacity(tracks.len());
    let count = tracks.len() as f32;
    for (index, track) in tracks.into_iter().enumerate() {
        let mut update = |v: f32| progress((index as f32 + v) / count);
        ensure!(update(0.), "consolidation cancelled");
        let mut isolated = pre_fader(project, track)?;
        // Consolidation is before inserts. A sidechain supporting the
        // original chain can precede the selected track in project order.
        isolated.tracks.retain(|t| t.id == track);
        let source = isolated.track_mut(track)?;
        source.effects.clear();
        source
            .clips
            .retain(|c| !c.muted && selected.contains(&c.id));
        let first = source
            .clips
            .iter()
            .min_by(|a, b| a.beat.total_cmp(&b.beat))
            .context("empty selection")?;
        let last = source
            .clips
            .iter()
            .max_by(|a, b| a.end().total_cmp(&b.end()))
            .context("empty selection")?;
        let start = first.beat;
        let end = last.end();
        let name = format!(
            "{} · Joined",
            first.name.chars().take(180).collect::<String>().trim_end()
        );
        let id = draft.id();
        let result = if source.is_audio() {
            let options = Bounce {
                rate,
                range: Some(Region { start, end }),
                tail: 0.,
                ..Default::default()
            };
            let (_, n) = options.bounds(&isolated)?;
            ensure!(
                n <= draft.free_frames() as u64,
                "not enough space for joined audio"
            );
            let mut graph = Graph::new(&isolated, rate)?;
            let mut frames = vec![];
            frames
                .try_reserve_exact(n as usize)
                .context("could not reserve audio memory")?;
            options.stream(&mut graph, &mut update, |data| {
                frames.extend_from_slice(data);
                Ok(())
            })?;
            let asset = draft.add_sample(Sample::new(name.clone(), rate, frames)?);
            Clip::audio(id, name, start, end - start, asset)
        } else {
            let common = source.clips.iter().all(|c| c.gain_db == first.gain_db);
            let mut notes: Vec<_> = midi::played_notes(source, !common)
                .into_iter()
                .map(|n| Note {
                    beat: (n.start - start).max(0.),
                    length: (n.end - n.start).max(MIN_BEAT),
                    key: n.key,
                    velocity: n.velocity,
                })
                .collect();
            notes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            let mut clip = Clip::midi(id, name, start, end - start, notes);
            clip.set_controllers(controller_slice(
                &played_controllers(source),
                start,
                end - start,
            ))?;
            if common {
                clip.gain_db = first.gain_db;
            }
            clip.fades = [first.fades[0], last.fades[1]];
            clip.fade_offsets = [first.fade_offsets[0], last.fade_offsets[1]];
            clip
        };
        let t = draft.track_mut(track)?;
        t.clips.retain(|c| c.muted || !selected.contains(&c.id));
        t.clips.push(result);
        created.push(id);
        ensure!(update(1.), "consolidation cancelled");
    }
    draft.validate()?;
    *project = draft;
    Ok(created)
}
