//! Native recording recovery. The UI publishes bounded chunks from audio
//! already collected into the take. The callback never opens or writes a file.
//! One worker serializes all takes, so a slow disk cannot reorder snapshots.
use super::*;
use anyhow::{Context, Result, bail, ensure};
use nowdaw_engine::{MAX_BEAT, MAX_INPUT_PAIRS, read_project, write_project};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;

const MAGIC: &[u8; 8] = b"NOWTAKE\x01";
const COMMIT: &[u8; 4] = b"DONE";
const MAX_CHUNK: usize = 32768;
const MAX_DELTA: usize = 8 * 1024 * 1024;
const INTERVAL: Duration = Duration::from_millis(250);

#[derive(Serialize, Deserialize)]
struct Setup {
    start: f64,
    rate: u32,
    latency_ms: u32,
    punch: Option<(f64, bool)>,
    repeats: Option<Region>,
}
struct Base {
    project: Project,
    setup: Setup,
}
#[derive(Serialize, Deserialize)]
struct Delta {
    beat: f64,
    frames: usize,
    lanes: Vec<LaneDelta>,
    quantize: Option<f64>,
    limited: bool,
}
#[derive(Serialize, Deserialize)]
struct LaneDelta {
    channel: u8,
    notes: Vec<Note>,
    control_start: usize,
    controls: Vec<ControlChange>,
    held: Vec<(u8, f64, u8)>,
}
struct Packet {
    base: Option<Box<Base>>,
    delta: Delta,
    streams: Vec<Vec<Frame>>,
}
struct Progress {
    base: Option<Box<Base>>,
    skip: usize,
    at: Instant,
    frames: usize,
    notes: [usize; 17],
    controls: [usize; 17],
}
struct Worker {
    tx: Option<mpsc::SyncSender<Packet>>,
    busy: Arc<AtomicUsize>,
    issue: mpsc::Receiver<anyhow::Error>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.handle.take() {
            let _ = thread.join();
        }
    }
}
impl Worker {
    fn new(path: PathBuf) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Packet>(8);
        let (send, issue) = mpsc::channel();
        let busy = Arc::new(AtomicUsize::new(0));
        let queued = busy.clone();
        let handle = thread::Builder::new()
            .name("take-recovery".into())
            .spawn(move || {
                let mut active = None;
                for packet in rx {
                    if let Err(e) = append(&path, &mut active, packet) {
                        active = None;
                        let _ = send.send(e.context("recording backup failed"));
                    }
                    queued.fetch_sub(1, Ordering::Release);
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            busy,
            issue,
            handle: Some(handle),
        })
    }
}
pub(crate) struct Journal {
    pub enabled: bool,
    path: Option<PathBuf>,
    worker: Option<Worker>,
    progress: Option<Progress>,
}
impl Journal {
    pub fn new(path: Option<PathBuf>, enabled: bool) -> Self {
        Self {
            path,
            enabled,
            worker: None,
            progress: None,
        }
    }
    pub fn available(&self) -> Option<&Path> {
        if self.progress.is_some()
            || self
                .worker
                .as_ref()
                .is_some_and(|w| w.busy.load(Ordering::Acquire) > 0)
        {
            return None;
        }
        self.path.as_deref().filter(|p| p.is_file())
    }
    pub fn error(&self) -> Option<anyhow::Error> {
        self.worker.as_ref()?.issue.try_recv().ok()
    }
    pub fn begin(&mut self, p: &Project, t: &Take, rate: u32, latency_ms: u32) -> Result<()> {
        self.progress = None;
        if !self.enabled {
            return Ok(());
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.worker.is_none() {
            self.worker = Some(Worker::new(path.clone())?);
        }
        let setup = Setup {
            start: t.start,
            rate,
            latency_ms,
            punch: t.punch,
            repeats: t.repeats,
        };
        self.progress = Some(Progress {
            base: Some(Box::new(Base {
                project: p.clone(),
                setup,
            })),
            skip: (latency_ms as u64 * rate as u64 / 1000) as usize,
            at: Instant::now(),
            frames: 0,
            notes: [0; 17],
            controls: [0; 17],
        });
        Ok(())
    }
    pub fn collect(
        &mut self,
        take: &Take,
        beat: f64,
        quantize: Option<f64>,
        finished: bool,
    ) -> Result<()> {
        let (Some(worker), Some(mut state)) = (&self.worker, self.progress.take()) else {
            return Ok(());
        };
        let now = Instant::now();
        if !finished
            && now.duration_since(state.at) < INTERVAL
            && take.frames.len() - state.frames < MAX_CHUNK
        {
            self.progress = Some(state);
            return Ok(());
        }
        let beat = take.stop.unwrap_or(beat);
        let played = take
            .lanes
            .values()
            .any(|lane| !lane.notes.is_empty() || lane.held.iter().any(Option::is_some));
        if state.base.is_some()
            && take.frames.len() <= state.skip
            && (!played || beat <= take.start)
        {
            if !finished {
                self.progress = Some(state);
            }
            return Ok(());
        }
        loop {
            let at = (state.frames + MAX_CHUNK).min(take.frames.len());
            // The final few controller values can still be coalesced at the
            // same beat. Re-send this small suffix until it is immutable.
            let lanes = take
                .lanes
                .iter()
                .map(|(&channel, lane)| {
                    let i = channel as usize;
                    let control_start = state.controls[i].saturating_sub(Controller::ALL.len());
                    LaneDelta {
                        channel,
                        notes: lane.notes[state.notes[i]..].to_vec(),
                        control_start,
                        controls: lane.controllers[control_start..].to_vec(),
                        held: lane
                            .held
                            .iter()
                            .enumerate()
                            .filter_map(|(i, h)| h.map(|(at, v)| (i as u8, at, v)))
                            .collect(),
                    }
                })
                .collect();
            let packet = Packet {
                base: state.base.take(),
                delta: Delta {
                    beat,
                    frames: at - state.frames,
                    lanes,
                    quantize,
                    limited: take.limit_reached || at < take.frames.len(),
                },
                streams: take
                    .pairs
                    .iter()
                    .map(|&pair| take.audio(pair).unwrap().0[state.frames..at].to_vec())
                    .collect(),
            };
            worker.busy.fetch_add(1, Ordering::Release);
            let result = worker.tx.as_ref().unwrap().try_send(packet);
            state.at = now;
            match result {
                Ok(()) => {
                    state.frames = at;
                    for (&channel, lane) in &take.lanes {
                        state.notes[channel as usize] = lane.notes.len();
                        state.controls[channel as usize] = lane.controllers.len();
                    }
                }
                Err(e) => {
                    worker.busy.fetch_sub(1, Ordering::Release);
                    match e {
                        mpsc::TrySendError::Full(p) if !finished => {
                            state.base = p.base;
                            self.progress = Some(state);
                            return Ok(());
                        }
                        mpsc::TrySendError::Full(_) => {
                            bail!("disk is behind, the last recording backup is partial")
                        }
                        _ => bail!("recording backup worker is unavailable"),
                    }
                }
            }
            if !finished {
                self.progress = Some(state);
                return Ok(());
            }
            if at == take.frames.len() {
                return Ok(());
            }
        }
    }
}

fn write_json(out: &mut impl Write, data: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(data)?;
    ensure!(bytes.len() <= MAX_DELTA, "recording event block too large");
    out.write_all(&(bytes.len() as u32).to_le_bytes())?;
    out.write_all(&bytes)?;
    Ok(())
}
fn write_block(file: &mut File, delta: &Delta, streams: &[Vec<Frame>]) -> Result<()> {
    let mut out = BufWriter::with_capacity(65536, file);
    write_json(&mut out, delta)?;
    let mut buffer = [0; 8192];
    for stream in streams {
        for chunk in stream.chunks(1024) {
            for (dst, sample) in buffer.chunks_exact_mut(8).zip(chunk) {
                dst[..4].copy_from_slice(&sample[0].to_le_bytes());
                dst[4..].copy_from_slice(&sample[1].to_le_bytes());
            }
            out.write_all(&buffer[..chunk.len() * 8])?;
        }
    }
    out.write_all(COMMIT)?;
    out.flush()?;
    out.get_ref().sync_data()?;
    Ok(())
}
fn append(path: &Path, active: &mut Option<File>, packet: Packet) -> Result<()> {
    if let Some(base) = packet.base {
        let mut temp = NamedTempFile::new_in(path.parent().context("missing recovery directory")?)?;
        {
            let mut out = BufWriter::new(temp.as_file_mut());
            out.write_all(MAGIC)?;
            out.write_all(&0u64.to_le_bytes())?;
            write_project(&base.project, &mut out)?;
            let end = out.stream_position()?;
            out.seek(SeekFrom::Start(MAGIC.len() as u64))?;
            out.write_all(&(end - 16).to_le_bytes())?;
            out.seek(SeekFrom::Start(end))?;
            write_json(&mut out, &base.setup)?;
            out.flush()?;
        }
        write_block(temp.as_file_mut(), &packet.delta, &packet.streams)?;
        *active = None;
        *active = Some(temp.persist(path)?);
        #[cfg(unix)]
        if let Some(dir) = path.parent().and_then(|d| File::open(d).ok()) {
            let _ = dir.sync_all();
        }
    } else if let Some(file) = active {
        write_block(file, &packet.delta, &packet.streams)?;
    }
    Ok(())
}

fn exact<const N: usize>(input: &mut impl Read) -> std::io::Result<[u8; N]> {
    let mut buffer = [0; N];
    input.read_exact(&mut buffer)?;
    Ok(buffer)
}
fn read_json<T: serde::de::DeserializeOwned>(input: &mut impl Read) -> Result<T> {
    let n = u32::from_le_bytes(exact(input)?) as usize;
    ensure!(n <= MAX_DELTA, "oversized recording entry");
    let mut body = vec![0; n];
    input.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}
fn read_block(input: &mut impl Read, pairs: usize) -> Result<(Delta, Vec<u8>)> {
    let delta: Delta = read_json(input)?;
    ensure!(
        delta.frames <= MAX_CHUNK && pairs <= MAX_INPUT_PAIRS,
        "invalid capture length"
    );
    let mut pcm = vec![0; delta.frames * pairs * 8];
    input.read_exact(&mut pcm)?;
    ensure!(&exact::<4>(input)? == COMMIT, "invalid recording entry");
    Ok((delta, pcm))
}
fn restore_delta(t: &mut Take, delta: &Delta, pcm: &[u8], skip: usize) -> Result<()> {
    ensure!(
        delta.beat.is_finite()
            && delta.beat >= t.start
            && delta.beat <= MAX_BEAT * (MAX_PASSES + 1) as f64,
        "invalid recorded position"
    );
    ensure!(
        delta
            .quantize
            .is_none_or(|q| (MIN_BEAT..=128.).contains(&q)),
        "invalid recording grid"
    );
    ensure!(
        t.frames.len() + delta.frames <= t.capacity + skip && delta.lanes.len() == t.lanes.len(),
        "invalid recording block size"
    );
    for ((&channel, lane), recorded) in t.lanes.iter_mut().zip(&delta.lanes) {
        ensure!(
            recorded.channel == channel
                && lane.notes.len() + recorded.notes.len() <= 1_000_000
                && recorded.control_start <= lane.controllers.len()
                && recorded.control_start + recorded.controls.len() <= 1_000_000
                && recorded.held.len() <= 128,
            "invalid recorded MIDI block"
        );
        for n in &recorded.notes {
            n.validate()?;
        }
        for e in &recorded.controls {
            e.validate()?;
        }
        lane.notes.extend_from_slice(&recorded.notes);
        lane.controllers.truncate(recorded.control_start);
        lane.controllers.extend_from_slice(&recorded.controls);
        lane.held.fill(None);
        for &(key, at, v) in &recorded.held {
            ensure!(
                key <= 127
                    && at.is_finite()
                    && (1..=127).contains(&v)
                    && lane.held[key as usize].is_none(),
                "invalid held note"
            );
            lane.held[key as usize] = Some((at, v));
        }
    }
    t.limit_reached = delta.limited;
    if delta.frames != 0 {
        let targets =
            std::iter::once(&mut t.frames).chain(t.additional.iter_mut().map(|r| &mut r.frames));
        for (samples, bytes) in targets.zip(pcm.chunks_exact(delta.frames * 8)) {
            samples.extend(bytes.chunks_exact(8).map(|pair| {
                [
                    f32::from_le_bytes(pair[..4].try_into().unwrap()),
                    f32::from_le_bytes(pair[4..].try_into().unwrap()),
                ]
            }));
        }
    }
    Ok(())
}
pub(crate) fn recover(path: &Path) -> Result<Project> {
    let mut input = BufReader::new(File::open(path)?);
    ensure!(
        &exact::<8>(&mut input)? == MAGIC,
        "expected a NowDAW recording backup"
    );
    let len = u64::from_le_bytes(exact(&mut input)?);
    let mut base = input.by_ref().take(len);
    let p = read_project(&mut base)?;
    ensure!(base.limit() == 0, "incomplete recording header");
    let setup: Setup = read_json(&mut input)?;
    ensure!(
        (8000..=384000).contains(&setup.rate)
            && (0.0..MAX_BEAT).contains(&setup.start)
            && setup.latency_ms <= 400,
        "invalid recording settings"
    );
    if let Some((end, _)) = setup.punch {
        Region {
            start: setup.start,
            end,
        }
        .validate()?;
    }
    if let Some(region) = setup.repeats {
        region.validate()?;
        ensure!(
            region.start == setup.start && setup.punch.is_none(),
            "invalid loop"
        );
    }
    let skip = (setup.latency_ms as u64 * setup.rate as u64 / 1000) as usize;
    let mut t = Take::new(&p, setup.start)?;
    t.repeats = setup.repeats;
    t.punch = setup.punch;
    let mut last = None;
    loop {
        match read_block(&mut input, t.pairs.len()) {
            Ok((delta, pcm)) => {
                restore_delta(&mut t, &delta, &pcm, skip)?;
                last = Some((delta.beat, delta.quantize));
            }
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof) =>
            {
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let (end, grid) = last.context("no complete recording blocks")?;
    t.stop(end);
    let mut session = Session::new(p)?;
    let ids = t.commit(&mut session, setup.rate, setup.latency_ms, grid)?;
    ensure!(!ids.is_empty(), "no complete audio or MIDI in backup");
    Ok(session.project().clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nowdaw_engine::{Voice, write_project};
    use std::fs;

    fn project() -> Project {
        let mut p = Project::default();
        p.name = "Capture".into();
        let original = p.add_track("Original", Voice::Audio);
        let sample =
            p.add_sample(Sample::new("Older audio".into(), 8000, vec![[0.01; 2]; 31]).unwrap());
        p.add_audio(original, 0., sample).unwrap();
        for pair in [0, 2] {
            let id = p.add_track("Mic", Voice::Audio);
            p.track_mut(id).unwrap().input_pair = pair;
            p.track_mut(id).unwrap().armed = true;
        }
        let id = p.add_track("Keyboard", Voice::Keys);
        p.track_mut(id).unwrap().armed = true;
        let pads = p.add_track("Pads", Voice::Drums);
        p.track_mut(pads).unwrap().armed = true;
        p.track_mut(pads).unwrap().midi_channel = 10;
        p
    }
    fn setup(p: &Project) -> Take {
        let mut t = Take::new(p, 1.).unwrap();
        t.repeats = Some(Region {
            start: 1.,
            end: 1.25,
        });
        t
    }
    fn add(t: &mut Take, stage: usize) {
        let n = t.frames.len();
        for i in n..n + 809 {
            let x = (i % 2000) as f32 / 2000.;
            t.frames.push([x, 0.2]);
            t.additional[0].frames.push([0.3, -x]);
        }
        match stage {
            0 => {
                t.midi(1.05, 64, 100);
                t.hardware(MidiActivity {
                    channel: 10,
                    controller: None,
                    key: 36,
                    velocity: 91,
                    beat: 1.04,
                    recording: true,
                });
                t.hardware(MidiActivity {
                    channel: 10,
                    controller: Some((Controller::PitchBend, 152)),
                    key: 0,
                    velocity: 0,
                    beat: 1.05,
                    recording: true,
                });
                for i in 0..10 {
                    t.control(1.055 + i as f64 / 100., Controller::Expression, 95 + i);
                }
                t.control(1.15, Controller::Modulation, 42);
            }
            1 => {
                t.control(1.15, Controller::Modulation, 117);
                t.midi(1.32, 64, 0);
                t.midi(1.37, 66, 119);
            }
            _ => {
                t.control(1.43, Controller::PitchBend, -2000);
            }
        }
    }
    fn flush(journal: &Journal) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while journal
            .worker
            .as_ref()
            .is_some_and(|w| w.busy.load(Ordering::Acquire) > 0)
        {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    }
    fn bytes(p: &Project) -> Vec<u8> {
        let mut data = vec![];
        write_project(p, &mut data).unwrap();
        data
    }
    fn compare(p: &Project, file: &Path, stages: usize) {
        let mut take = setup(p);
        for i in 0..stages {
            add(&mut take, i);
        }
        take.stop(1. + 0.2 * stages as f64);
        let mut s = Session::new(p.clone()).unwrap();
        take.commit(&mut s, 8000, 2, None).unwrap();
        let stored = recover(file).unwrap();
        let expected = bytes(s.project());
        let got = bytes(&stored);
        assert!(
            expected == got,
            "restore differs from a normal stop at stage {stages}"
        );
    }
    #[test]
    fn recovers_each_durable_block_with_held_midi_loops_and_all_input_pairs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Recording.take");
        let p = project();
        let mut journal = Journal::new(Some(path.clone()), true);
        let mut t = setup(&p);
        journal.begin(&p, &t, 8000, 2).unwrap();
        let mut previous = 0;
        for i in 0..3 {
            add(&mut t, i);
            let end = 1. + 0.2 * (i + 1) as f64;
            journal.progress.as_mut().unwrap().at = Instant::now() - INTERVAL;
            if i == 2 {
                t.stop(end);
            }
            journal.collect(&t, end, None, i == 2).unwrap();
            flush(&journal);
            assert!(journal.error().is_none());
            compare(&p, &path, i + 1);
            let data = fs::read(&path).unwrap();
            if i > 0 {
                for len in [
                    previous,
                    previous + 1,
                    previous + 81,
                    previous + 4039,
                    data.len() - 1,
                ] {
                    let copy = dir.path().join("Interrupted.take");
                    fs::write(&copy, &data[..len]).unwrap();
                    compare(&p, &copy, i);
                }
            }
            previous = data.len();
        }
        assert_eq!(journal.available(), Some(path.as_path()));
    }

    #[test]
    fn disabled_or_empty_recordings_leave_the_last_recoverable_take_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Recording.take");
        let mut p = Project::default();
        let id = p.add_track("Keys", Voice::Keys);
        p.track_mut(id).unwrap().armed = true;
        let mut journal = Journal::new(Some(path.clone()), true);
        for n in 0..3 {
            let mut t = Take::new(&p, 0.).unwrap();
            journal.enabled = n != 2;
            journal.begin(&p, &t, 48000, 0).unwrap();
            if n != 1 {
                t.midi(0.24, 60 + n, 101);
            }
            t.stop(1.);
            journal.collect(&t, 1., Some(0.25), true).unwrap();
            flush(&journal);
            let q = recover(&path).unwrap();
            let note = q.tracks[0].clips[0].notes()[0];
            assert_eq!(note.key, 60);
            assert_eq!(note.beat, 0.25);
        }
    }
    #[test]
    fn missing_disk_reports_an_error_without_blocking_a_later_recording() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("later");
        let path = parent.join("Recording.take");
        let p = project();
        let mut journal = Journal::new(Some(path.clone()), true);
        for retry in [false, true] {
            if retry {
                fs::create_dir(&parent).unwrap();
            }
            let mut t = setup(&p);
            journal.begin(&p, &t, 8000, 2).unwrap();
            add(&mut t, 0);
            t.stop(1.2);
            journal.collect(&t, 1.2, None, true).unwrap();
            flush(&journal);
            assert_eq!(journal.error().is_none(), retry);
            if retry {
                compare(&p, &path, 1);
            }
        }
    }
}
