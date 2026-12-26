//! A proposed set of edits is built on a fork. Only the local editor may
//! promote that snapshot to the session, at its original revision.
use super::*;

pub(crate) struct Draft {
    pub label: String,
    pub project: Project,
    pub changes: Vec<Change>,
}
pub(crate) struct Change {
    pub action: String,
    pub object: String,
    pub summary: String,
    pub details: String,
}
fn summary(op: &V) -> String {
    let mut parts = Vec::new();
    for (field, value) in op.as_object().into_iter().flatten() {
        if matches!(field.as_str(), "track" | "clip" | "op") || value.is_null() {
            continue;
        }
        let key = field.replace('_', " ");
        parts.push(match value {
            V::Bool(on) => format!("{key} {}", if *on { "on" } else { "off" }),
            V::Number(number) => {
                let n = number.as_f64().unwrap_or_default();
                match field.as_str() {
                    "volume_db" | "master_db" | "gain_db" => format!("{n:+.1} dB"),
                    "bpm" => format!("{n:.1} BPM"),
                    "pan" if n.abs() < 0.005 => "Center".to_owned(),
                    "pan" => format!(
                        "{:.0}% {}",
                        n.abs() * 100.,
                        if n < 0. { "left" } else { "right" }
                    ),
                    "length" => format!("{number} beats"),
                    "transpose" => format!("{n:+} st"),
                    "reverb" | "delay" => format!("{key} {:.0}%", n * 100.),
                    _ => format!("{key} {number}"),
                }
            }
            V::String(s) => s.chars().take(100).collect::<String>().replace('_', " "),
            V::Array(values) => format!("{} {key}", values.len()),
            V::Object(_) if value["start"].is_number() && value["end"].is_number() => {
                format!("beats {}–{}", value["start"], value["end"])
            }
            _ => key,
        });
    }
    parts.join("  ·  ")
}
fn object(before: &Project, p: &Project, op: &V, created: &[Option<Id>]) -> String {
    let id = |name: &str| {
        let v = &op[name];
        v.as_u64().or_else(|| {
            let at = usize::try_from(v["created_by"].as_u64()?).ok()?;
            created.get(at).copied().flatten()
        })
    };
    if let Some(id) = id("clip") {
        return p
            .clip(id)
            .or_else(|_| before.clip(id))
            .map(|c| c.name.clone())
            .unwrap_or_else(|_| format!("Clip {id}"));
    }
    if let Some(id) = id("track") {
        if id == 0 {
            return "Master".into();
        }
        return p
            .track(id)
            .or_else(|_| before.track(id))
            .map(|t| t.name.clone())
            .unwrap_or_else(|_| format!("Track {id}"));
    }
    op["name"].as_str().unwrap_or(&p.name).to_string()
}

#[derive(Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    #[default]
    Idle,
    Pending,
    Accepted,
    Declined,
    Expired,
}
#[derive(Default)]
pub(crate) struct Review {
    number: u64,
    revision: u64,
    state: State,
    pub draft: Option<Draft>,
}
impl Review {
    pub fn status(&self, current: u64) -> V {
        json!({"review_id":self.number,"status":self.state,"base_revision":self.revision,"revision":current})
    }
    pub fn summary(&self) -> Self {
        Self {
            number: self.number,
            revision: self.revision,
            state: self.state,
            draft: None,
        }
    }
    pub fn pending(&self) -> bool {
        self.state == State::Pending
    }
    pub fn propose(&mut self, s: &Session, b: Batch<V>) -> Result<V> {
        ensure!(!self.pending(), "a review is already pending");
        ensure!(!b.dry_run, "choose either review or dry_run");
        s.check_revision(b.if_revision)?;
        let label = b
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Agent edit")
            .to_owned();
        ensure!(
            label.chars().count() <= 200 && !label.chars().any(char::is_control),
            "use a short, single-line review label"
        );
        let operations = b.ops.clone();
        let mut branch = s.fork();
        let created = branch.apply_json(b)?;
        let project = branch.into_project();
        let changes = operations
            .into_iter()
            .map(|op| {
                let object = object(s.project(), &project, &op, &created);
                let name = &op["op"];
                let mut action = name.as_str().unwrap_or("edit").replace('_', " ");
                if let Some(initial) = action.get_mut(0..1) {
                    initial.make_ascii_uppercase();
                }
                let details = op.to_string();
                Change {
                    action,
                    object,
                    summary: summary(&op),
                    details,
                }
            })
            .collect();
        self.number += 1;
        self.revision = s.revision();
        self.state = State::Pending;
        self.draft = Some(Draft {
            label,
            project,
            changes,
        });
        let mut reply = self.status(s.revision());
        reply["created"] = json!(created);
        Ok(reply)
    }
    pub fn decide(&mut self, s: &mut Session, accept: bool) -> Result<()> {
        let draft = self.draft.take().context("no pending review")?;
        self.state = State::Expired;
        s.check_revision(Some(self.revision))?;
        if accept {
            s.edit(draft.label, |p| {
                *p = draft.project;
                Ok(())
            })?;
            self.state = State::Accepted;
        } else {
            self.state = State::Declined;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(a: &mut Agent, s: &mut Session, name: &str, args: V) -> V {
        a.respond(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":name,"arguments":args}}),Access::headless(s)).unwrap()["result"].clone()
    }
    fn batch() -> V {
        json!({"review":true,"label":"Add lead","ops":[
            {"op":"add_track","voice":"lead","name":"Lead"},
            {"op":"midi","name":"Line","track":{"created_by":0},"beat":0.0,"length":4.0}
        ]})
    }
    #[test]
    fn only_a_local_decision_can_commit_a_review_at_the_same_revision() {
        let folder = tempfile::tempdir().unwrap();
        let mut a = Agent::new(folder.path()).unwrap();
        let mut s = Session::new(Project::default()).unwrap();
        assert_eq!(call(&mut a, &mut s, "apply", batch())["isError"], true);
        assert_eq!(
            call(&mut a, &mut s, "review_status", json!({}))["isError"],
            true
        );
        a.review = Some(Review::default());
        let reply = call(&mut a, &mut s, "apply", batch());
        assert_eq!(reply["structuredContent"]["created"], json!([2, 3]));
        assert_eq!(reply["structuredContent"]["review_id"], 1);
        assert_eq!(s.revision(), 0);
        assert!(!s.dirty());
        assert!(s.project().tracks.is_empty());
        assert_eq!(call(&mut a, &mut s, "apply", batch())["isError"], true);
        assert_eq!(
            call(&mut a, &mut s, "review_status", json!({"accept":true}))["isError"],
            true
        );
        assert_eq!(
            call(&mut a, &mut s, "review_status", json!({}))["structuredContent"]["status"],
            "pending"
        );
        a.review.as_mut().unwrap().decide(&mut s, false).unwrap();
        assert_eq!(
            call(&mut a, &mut s, "review_status", json!({}))["structuredContent"]["status"],
            "declined"
        );
        assert!(s.undo_label().is_none());
        let reply = call(&mut a, &mut s, "apply", batch());
        assert_eq!(reply["structuredContent"]["review_id"], 2);
        a.review.as_mut().unwrap().decide(&mut s, true).unwrap();
        assert_eq!(
            call(&mut a, &mut s, "review_status", json!({}))["structuredContent"]["status"],
            "accepted"
        );
        assert!(s.project().clip(3).is_ok());
        assert_eq!(s.undo_label(), Some("Add lead"));
        assert!(s.undo());
        assert!(!s.dirty());
        assert_eq!(call(&mut a, &mut s, "apply", batch())["isError"], false);
        s.edit("Local change", |p| {
            p.name = "Changed".into();
            Ok(())
        })
        .unwrap();
        assert!(a.review.as_mut().unwrap().decide(&mut s, true).is_err());
        assert_eq!(
            call(&mut a, &mut s, "review_status", json!({}))["structuredContent"]["status"],
            "expired"
        );
        assert!(s.project().tracks.is_empty());
        assert_eq!(s.project().name, "Changed");
    }
    #[test]
    fn review_never_overwrites_a_newer_snapshot_when_the_worker_finishes() {
        let folder = tempfile::tempdir().unwrap();
        let mut s = Session::new(Project::default()).unwrap();
        let (mut live, replies) = Live::queued(
            folder.path(),
            json!({"jsonrpc":"2.0","id":7,"method":"apply","params":batch()}),
        );
        live.poll(Access::headless(&mut s));
        assert_eq!(live.operation(), Some("apply"));
        s.edit("Rename", |p| {
            p.name = "Artist".into();
            Ok(())
        })
        .unwrap();
        let start = std::time::Instant::now();
        while live.operation().is_some() {
            assert!(start.elapsed().as_secs() < 5);
            live.poll(Access::headless(&mut s));
            std::thread::yield_now();
        }
        let reply = replies.try_recv().unwrap().unwrap();
        assert!(
            reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("revision conflict")
        );
        assert!(!live.agent.review.as_ref().unwrap().pending());
        assert_eq!(s.project().name, "Artist");
    }
}
