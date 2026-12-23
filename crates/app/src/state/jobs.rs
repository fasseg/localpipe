//! All known jobs in the order the backend works through them, followed by the finished ones.

use std::collections::HashMap;
use std::path::Path;

use lp_core::asset::is_tool_job;
use lp_core::{Job, JobId, JobStatus};

use super::made::{is_kept, is_result};

/// The library can hold thousands of jobs, so looking one up must not search the list.
#[derive(Default)]
pub struct Jobs {
    order: Vec<JobId>,
    jobs: HashMap<JobId, Job>,
}

fn rank(status: JobStatus) -> u8 {
    match status {
        JobStatus::Running => 0,
        JobStatus::Queued => 1,
        _ => 2,
    }
}

impl Jobs {
    pub fn new(jobs: Vec<Job>) -> Self {
        Self {
            order: jobs.iter().map(|job| job.id).collect(),
            jobs: jobs.into_iter().map(|job| (job.id, job)).collect(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Job> {
        self.order.iter().filter_map(|id| self.jobs.get(id))
    }

    /// What the queue panel lists.
    pub fn queue(&self) -> impl Iterator<Item = &Job> {
        self.iter().filter(|job| job.in_queue)
    }

    /// Finished images, newest first.
    pub fn results(&self) -> impl Iterator<Item = &Job> {
        self.iter().filter(|job| is_result(job))
    }

    /// Everything in the library, newest first.
    pub fn kept(&self) -> impl Iterator<Item = &Job> {
        self.iter().filter(|job| is_kept(job))
    }

    pub fn get(&self, id: JobId) -> Option<&Job> {
        self.jobs.get(&id)
    }

    /// The job that made the file at `path`, which is relative to the library.
    pub fn maker(&self, path: &Path) -> Option<&Job> {
        self.kept().find(|job| job.outputs.iter().any(|file| file == path))
    }

    /// A job on the graphics card and one on the processor can run at the same time.
    pub fn running(&self) -> impl Iterator<Item = &Job> {
        self.iter().take_while(|job| job.status == JobStatus::Running)
    }

    /// The job that the engine works on.
    pub fn on_engine(&self) -> Option<&Job> {
        self.running().find(|job| !is_tool_job(&job.spec.workflow))
    }

    pub fn waiting(&self) -> usize {
        let active = self.iter().take_while(|job| !job.status.is_finished());
        active.filter(|job| job.status == JobStatus::Queued).count()
    }

    /// Finished jobs that are still listed in the queue.
    pub fn finished(&self) -> impl Iterator<Item = &Job> {
        self.queue().filter(|job| job.status.is_finished())
    }

    /// Running, waiting in order, then finished with the newest first.
    pub fn put(&mut self, job: Job) {
        let (id, new) = (job.id, rank(job.status));
        let old = self.jobs.insert(id, job).map(|old| rank(old.status));
        if old == Some(new) {
            return;
        }
        if old.is_some() {
            self.order.retain(|known| *known != id);
        }
        // Everything before the place for the new job is still active, so this ends early.
        let at = self.order.iter().position(|other| {
            let other = self.jobs.get(other).map_or(2, |job| rank(job.status));
            if new == 1 { other > new } else { other >= new }
        });
        self.order.insert(at.unwrap_or(self.order.len()), id);
    }

    pub fn remove(&mut self, id: JobId) -> Option<Job> {
        self.order.retain(|known| *known != id);
        self.jobs.remove(&id)
    }
}
