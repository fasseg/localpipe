//! Turns engine messages into [`Progress`] and limits how often the UI hears about it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use lp_core::JobId;
use lp_core::api::Progress;
use serde::Deserialize;
use tokio::time::Instant;

pub const INTERVAL: Duration = Duration::from_millis(100);

/// One entry of the engine's `progress_state` message.
#[derive(Debug, Clone, Deserialize)]
pub struct NodeProgress {
    pub state: String,
    pub value: f64,
    pub max: f64,
}

/// Knows which nodes have finished and which one is running.
pub struct Tracker {
    job: JobId,
    titles: HashMap<String, String>,
    /// Finished in this run or reused from an earlier one.
    done: HashSet<String>,
    current: Option<String>,
}

impl Tracker {
    pub fn new(job: JobId, titles: HashMap<String, String>) -> Self {
        Self { job, titles, done: HashSet::new(), current: None }
    }

    pub fn cached(&mut self, nodes: Vec<String>) {
        self.done.extend(nodes.into_iter().filter(|n| self.titles.contains_key(n)));
    }

    /// Returns the progress of the running node, or of the last one if none is running.
    pub fn update(&mut self, nodes: &BTreeMap<String, NodeProgress>) -> Option<Progress> {
        for (id, node) in nodes.iter().filter(|(id, _)| self.titles.contains_key(*id)) {
            match node.state.as_str() {
                "running" => self.current = Some(id.clone()),
                "finished" => {
                    self.done.insert(id.clone());
                }
                _ => {}
            }
        }
        let current = self.current.as_ref()?;
        let node = nodes.get(current)?;
        Some(Progress {
            job: self.job,
            stage: self.titles[current].clone(),
            // A node that does not report steps has a maximum of 1.
            step: (node.max > 1.0).then_some((node.value as u32, node.max as u32)),
            nodes: (self.done.len() as u32, self.titles.len() as u32),
        })
    }
}

/// Lets one value through per [`INTERVAL`] and keeps the newest of the others.
pub struct Throttle<T> {
    last: Option<Instant>,
    pending: Option<T>,
}

impl<T> Throttle<T> {
    pub fn new() -> Self {
        Self { last: None, pending: None }
    }

    /// Returns the value if it may be sent now.
    pub fn offer(&mut self, value: T, now: Instant) -> Option<T> {
        self.pending = Some(value);
        if self.last.is_some_and(|last| now < last + INTERVAL) {
            return None;
        }
        self.last = Some(now);
        self.pending.take()
    }

    /// When the kept value should be sent.
    pub fn due(&self) -> Option<Instant> {
        self.pending.as_ref().and(self.last).map(|last| last + INTERVAL)
    }

    pub fn flush(&mut self, now: Instant) -> Option<T> {
        let value = self.pending.take()?;
        self.last = Some(now);
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(state: &str, value: f64, max: f64) -> NodeProgress {
        NodeProgress { state: state.into(), value, max }
    }

    #[test]
    fn follows_the_running_node() {
        let titles = ["load", "sample", "save"].map(|n| (n.to_owned(), n.to_uppercase())).into();
        let mut tracker = Tracker::new(1, titles);
        assert_eq!(tracker.update(&BTreeMap::new()), None);
        tracker.cached(vec!["load".into(), "unknown".into()]);
        let mut nodes = BTreeMap::from([("sample".to_owned(), node("running", 3.0, 8.0))]);
        let progress = tracker.update(&nodes).unwrap();
        assert_eq!((progress.stage.as_str(), progress.step), ("SAMPLE", Some((3, 8))));
        assert_eq!(progress.nodes, (1, 3));
        nodes.insert("sample".into(), node("finished", 8.0, 8.0));
        let progress = tracker.update(&nodes).unwrap();
        assert_eq!((progress.step, progress.nodes), (Some((8, 8)), (2, 3)));
        nodes.insert("save".into(), node("running", 0.0, 1.0));
        let progress = tracker.update(&nodes).unwrap();
        assert_eq!((progress.stage.as_str(), progress.step), ("SAVE", None));
    }

    #[test]
    fn the_newest_value_survives_the_limit() {
        let start = Instant::now();
        let mut throttle = Throttle::new();
        assert_eq!(throttle.offer(1, start), Some(1));
        assert_eq!(throttle.due(), None);
        assert_eq!(throttle.offer(2, start), None);
        assert_eq!(throttle.offer(3, start), None);
        assert_eq!(throttle.due(), Some(start + INTERVAL));
        assert_eq!(throttle.flush(start + INTERVAL), Some(3));
        assert_eq!(throttle.offer(4, start + INTERVAL * 2), Some(4));
    }
}
