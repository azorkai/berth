//! Aggregates the raw layer messages of an image pull into one progress state.

use crate::model::PullEvent;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Layer {
    pub id: String,
    pub status: String,
    pub current: u64,
    pub total: u64,
    pub complete: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PullState {
    pub reference: String,
    pub layers: Vec<Layer>,
    /// Last message that was not about a layer ("Digest: ...", "Status: ...").
    pub status: String,
    pub done: bool,
    pub error: Option<String>,
}

impl PullState {
    pub fn new(reference: &str) -> Self {
        Self {
            reference: reference.to_string(),
            status: "Starting".to_string(),
            ..Default::default()
        }
    }

    pub fn apply(&mut self, e: &PullEvent) {
        if let Some(err) = &e.error {
            self.error = Some(err.clone());
            return;
        }
        // Layer ids are 12 hex chars; "latest" and tag names appear on the first line.
        let layer_id = e.id.as_deref().filter(|id| is_layer_id(id));
        let Some(id) = layer_id else {
            if !e.status.is_empty() {
                self.status = e.status.clone();
            }
            return;
        };
        let pos = match self.layers.iter().position(|l| l.id == id) {
            Some(p) => p,
            None => {
                self.layers.push(Layer {
                    id: id.to_string(),
                    ..Default::default()
                });
                self.layers.len() - 1
            }
        };
        let l = &mut self.layers[pos];
        l.status = e.status.clone();
        if e.total > 0 {
            l.total = e.total;
            l.current = e.current.min(e.total);
        }
        if matches!(
            e.status.as_str(),
            "Pull complete" | "Already exists" | "Download complete"
        ) {
            l.complete = true;
            if l.total > 0 {
                l.current = l.total;
            }
        }
    }

    pub fn finish(&mut self) {
        self.done = true;
        if self.error.is_none() {
            for l in &mut self.layers {
                l.complete = true;
                if l.total > 0 {
                    l.current = l.total;
                }
            }
        }
    }

    /// 0.0..=1.0, by bytes where the engine reported sizes.
    pub fn progress(&self) -> f32 {
        if self.done && self.error.is_none() {
            return 1.0;
        }
        let total: u64 = self.layers.iter().map(|l| l.total).sum();
        if total == 0 {
            let n = self.layers.len();
            if n == 0 {
                return 0.0;
            }
            return self.layers.iter().filter(|l| l.complete).count() as f32 / n as f32;
        }
        let cur: u64 = self.layers.iter().map(|l| l.current).sum();
        (cur as f64 / total as f64).clamp(0.0, 1.0) as f32
    }

    pub fn is_active(&self) -> bool {
        !self.done && self.error.is_none()
    }
}

fn is_layer_id(id: &str) -> bool {
    id.len() >= 8 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, status: &str, cur: u64, total: u64) -> PullEvent {
        PullEvent {
            id: if id.is_empty() { None } else { Some(id.into()) },
            status: status.into(),
            current: cur,
            total,
            error: None,
        }
    }

    #[test]
    fn tracks_layers_and_bytes() {
        let mut p = PullState::new("redis:7");
        p.apply(&ev("7", "Pulling from library/redis", 0, 0));
        assert!(p.layers.is_empty(), "tag line is not a layer");
        p.apply(&ev("a3629ac5b9f4", "Pulling fs layer", 0, 0));
        p.apply(&ev("7c2e1b9d44a1", "Pulling fs layer", 0, 0));
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.progress(), 0.0);
        p.apply(&ev("a3629ac5b9f4", "Downloading", 50, 100));
        p.apply(&ev("7c2e1b9d44a1", "Downloading", 100, 300));
        assert!((p.progress() - 150.0 / 400.0).abs() < 1e-6);
        p.apply(&ev("a3629ac5b9f4", "Pull complete", 0, 0));
        assert!((p.progress() - 200.0 / 400.0).abs() < 1e-6);
        assert!(p.is_active());
    }

    #[test]
    fn finish_completes_everything() {
        let mut p = PullState::new("x");
        p.apply(&ev("a3629ac5b9f4", "Downloading", 10, 100));
        p.apply(&ev("", "Status: Downloaded newer image for x", 0, 0));
        assert_eq!(p.status, "Status: Downloaded newer image for x");
        p.finish();
        assert_eq!(p.progress(), 1.0);
        assert!(!p.is_active());
    }

    #[test]
    fn errors_stop_the_pull() {
        let mut p = PullState::new("nope");
        p.apply(&PullEvent {
            error: Some("pull access denied".into()),
            ..Default::default()
        });
        assert!(!p.is_active());
        p.finish();
        assert!(p.progress() < 1.0);
        assert_eq!(p.error.as_deref(), Some("pull access denied"));
    }

    #[test]
    fn already_exists_counts_without_sizes() {
        let mut p = PullState::new("x");
        p.apply(&ev("a3629ac5b9f4", "Already exists", 0, 0));
        p.apply(&ev("7c2e1b9d44a1", "Pulling fs layer", 0, 0));
        assert!((p.progress() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn progress_never_exceeds_total() {
        let mut p = PullState::new("x");
        p.apply(&ev("a3629ac5b9f4", "Downloading", 500, 100));
        assert_eq!(p.progress(), 1.0);
    }
}
