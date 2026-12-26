use super::*;
use crate::agent::EditorView;
use anyhow::ensure;
use serde_json::{Value, json};

impl EditorView for View {
    fn selection(&self) -> Value {
        let pane = match self.pane {
            Pane::Editor => "editor",
            Pane::Mixer => "mixer",
            Pane::Devices => "devices",
            Pane::Takes => "takes",
        };
        let focus = match self.focus {
            Focus::Notes => "notes",
            Focus::Clip => "clip",
            Focus::Track => "track",
        };
        json!({
            "track":if self.master {0} else {self.track},
            "master": self.master,
            "clip":self.clip, "clips":self.clips, "notes":self.notes, "focus":focus,
            "pane":pane, "collapsed":self.collapsed, "snap":self.snap, "grid":self.grid,
            "bar_grid": self.bar_grid,
            "visible":{"start":self.arrangement.start,"end":self.arrangement.start+self.arrangement.span}
        })
    }

    fn focus(&mut self, p: &Project, target: &Value) -> Result<()> {
        // Validate the entire target before moving any part of the editor.
        let track = target["track"].as_u64();
        let clip = target["clip"].as_u64().map(|id| p.clip(id)).transpose()?;
        ensure!(
            track.is_some() || clip.is_some(),
            "provide a track or clip ID"
        );
        let owner = clip.map(|c| p.owner(c.id)).transpose()?;
        let id = track.or(owner).context("missing target")?;
        ensure!(
            owner.is_none_or(|t| t == id),
            "clip belongs to another track"
        );
        if id != 0 {
            p.track(id)?;
        }
        let notes = if let Some(raw) = target.get("notes") {
            let c = clip
                .filter(|c| c.is_midi())
                .context("note selection requires a MIDI clip")?;
            let indices: BTreeSet<usize> = serde_json::from_value(raw.clone())?;
            ensure!(
                indices.last().is_none_or(|&i| i < c.notes().len()),
                "note index out of bounds"
            );
            indices
        } else {
            BTreeSet::new()
        };
        let pane = match target["pane"].as_str() {
            Some("mixer") => Pane::Mixer,
            Some("devices") => Pane::Devices,
            Some("editor") if id != 0 => Pane::Editor,
            Some(_) => anyhow::bail!("choose mixer or devices for the master"),
            None if clip.is_some() => Pane::Editor,
            None => Pane::Mixer,
        };
        if let Some(c) = clip {
            self.select_clip(p, c.id, false);
            self.editor.fit(Some(c));
            let view = &mut self.arrangement;
            if c.beat < view.start || c.end() > view.start + view.span {
                view.start = (c.beat - view.span * 0.1).max(0.);
            }
            if !notes.is_empty() {
                self.notes = notes;
                self.focus = Focus::Notes;
            }
        } else {
            self.select_track(if id == 0 { self.track } else { id });
            self.master = id == 0;
        }
        self.arrangement.scroll_to = id;
        self.pane(pane);
        Ok(())
    }
}
