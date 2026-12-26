use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Mix(Lane),
    Insert {
        track: Id,
        effect: Id,
        control: ControlId,
    },
}
impl Target {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mix(lane) => lane.label(),
            Self::Insert { .. } => "Insert",
        }
    }
    pub fn range(self) -> [f32; 2] {
        match self {
            Self::Mix(lane) => lane.range(),
            Self::Insert { .. } => [0., 1.],
        }
    }
    pub fn points(self, p: &Project, channel: Id) -> Result<&[Point]> {
        match self {
            Self::Mix(lane) => Ok(&p.track(channel)?.automation[lane as usize]),
            Self::Insert {
                track,
                effect,
                control,
            } => p.effect(track, effect)?.curve(control),
        }
    }
    pub fn points_mut(self, p: &mut Project, channel: Id) -> Result<&mut Vec<Point>> {
        match self {
            Self::Mix(lane) => Ok(&mut p.track_mut(channel)?.automation[lane as usize]),
            Self::Insert {
                track,
                effect,
                control,
            } => p.effect_mut(track, effect)?.curve_mut(control),
        }
    }
    pub fn value(self, p: &Project, channel: Id, beat: f64) -> Result<f32> {
        match self {
            Self::Mix(lane) => Ok(p.track(channel)?.value(lane, beat)),
            Self::Insert {
                track,
                effect,
                control,
            } => p.effect(track, effect)?.control_value(control, beat),
        }
    }
    pub fn set(self, p: &mut Project, channel: Id, v: f32) -> Result<()> {
        match self {
            Self::Mix(lane) => {
                let t = p.track_mut(channel)?;
                match lane {
                    Lane::Volume => t.volume_db = v,
                    Lane::Pan => t.pan = v,
                    Lane::Reverb => t.sends[0] = v,
                    Lane::Delay => t.sends[1] = v,
                }
                Ok(())
            }
            Self::Insert {
                track,
                effect,
                control,
            } => p.effect_mut(track, effect)?.set_control(control, v),
        }
    }
}
impl Studio {
    pub(super) fn clear_curve(&mut self, track: Id, target: Target) {
        self.edit("Clear automation", |p| {
            target.points_mut(p, track)?.clear();
            Ok(())
        });
    }
}
