//! Non-destructive audio joins. Existing overlaps define the full transition.
//! At a butt cut, expose recording handles without moving the audible material.
use crate::{Clip, Content, Id, Project, Timeline};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FadeCurve {
    #[default]
    Linear,
    EqualPower,
}
impl FadeCurve {
    #[inline]
    pub(crate) fn sample(self, i: i64, length: i64) -> f32 {
        self.level(if length <= 1 {
            0.5
        } else {
            i as f32 / (length - 1) as f32
        })
    }
    pub fn defaults(curves: &[Self; 2]) -> bool {
        *curves == [Self::Linear; 2]
    }
    #[inline]
    pub fn level(self, fraction: f32) -> f32 {
        let x = fraction.clamp(0., 1.);
        match self {
            Self::Linear => x,
            Self::EqualPower => (x * std::f32::consts::FRAC_PI_2).sin(),
        }
    }
}

fn handle(p: &Project, c: &Clip, at_end: bool) -> Result<f64> {
    let Content::Audio {
        asset,
        reverse,
        speed,
        ..
    } = c.content
    else {
        bail!("choose audio clips")
    };
    let position = c.audio_time(if at_end { c.length } else { 0. }, p.timeline());
    let duration = p
        .assets
        .get(&asset)
        .ok_or_else(|| anyhow::anyhow!("missing audio"))?
        .seconds();
    let seconds = if reverse == at_end {
        position
    } else {
        duration - position
    };
    Ok(seconds.max(0.) / (speed * 2f64.powf(c.transpose as f64 / 12.)))
}

fn same_signal(a: &Clip, b: &Clip, timeline: Timeline<'_>) -> bool {
    if let (
        Content::Audio {
            asset: x,
            speed: xs,
            reverse: xr,
            channels: xc,
            ..
        },
        Content::Audio {
            asset: y,
            speed: ys,
            reverse: yr,
            channels: yc,
            ..
        },
    ) = (&a.content, &b.content)
    {
        x == y
            && xs == ys
            && xr == yr
            && xc == yc
            && a.transpose == b.transpose
            && (a.audio_time(b.beat - a.beat, timeline) - b.audio_time(0., timeline)).abs() < 1e-8
    } else {
        false
    }
}

impl Project {
    pub fn crossfade(
        &mut self,
        clips: &[Id],
        milliseconds: f64,
        curve: Option<FadeCurve>,
    ) -> Result<()> {
        ensure!(
            clips.len() >= 2,
            "select at least two adjoining audio clips"
        );
        ensure!(
            (0.5..=2000.).contains(&milliseconds),
            "crossfade must be 0.5 to 2000 ms"
        );
        let first = self.owner(clips[0])?;
        ensure!(
            self.track(first)?.is_audio(),
            "choose audio clips on one track"
        );
        let mut selected = clips
            .iter()
            .map(|&id| {
                ensure!(self.owner(id)? == first, "select clips on one audio track");
                let clip = self.clip(id)?;
                ensure!(!clip.muted, "unmute the selected clips first");
                Ok(clip.clone())
            })
            .collect::<Result<Vec<_>>>()?;
        selected.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let timeline = self.timeline();
        for i in 1..selected.len() {
            let (left, right) = selected.split_at_mut(i);
            let a = &mut left[i - 1];
            let b = &mut right[0];
            ensure!(
                a.beat < b.beat && a.end() < b.end() && a.end() + 1e-8 >= b.beat,
                "select adjacent or overlapping clips without gaps or nesting"
            );
            if a.end() <= b.beat + 1e-8 {
                let cut = b.beat;
                let tail = handle(self, a, true)?.min(timeline.duration(b.beat, b.end()) * 0.45);
                let head = handle(self, b, false)?.min(timeline.duration(a.beat, a.end()) * 0.45);
                let duration = (milliseconds * 0.001).min(tail + head);
                ensure!(
                    duration >= 0.00025,
                    "no audio beyond the cut, overlap the clips first"
                );
                let before = (duration / 2.).min(head).max(duration - tail);
                let start = timeline.after(cut, -before);
                let end = timeline.after(cut, duration - before);
                a.trim(a.beat, end, timeline)?;
                b.trim(start, b.end(), timeline)?;
            }
            let overlap = a.end() - b.beat;
            let shape = curve.unwrap_or_else(|| {
                if same_signal(a, b, timeline) {
                    FadeCurve::Linear
                } else {
                    FadeCurve::EqualPower
                }
            });
            a.set_fade(1, overlap);
            b.set_fade(0, overlap);
            a.fade_curves[1] = shape;
            b.fade_curves[0] = shape;
        }
        ensure!(
            !selected.windows(3).any(|w| w[0].end() > w[2].beat + 1e-8),
            "three clips overlap at the same time"
        );
        for c in selected {
            let id = c.id;
            *self.clip_mut(id)? = c;
        }
        Ok(())
    }
}
