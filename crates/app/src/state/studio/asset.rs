//! Typed access to the jobs that make 3D models, and the way from each of them back to the
//! picture it began with.

use std::path::Path;

use lp_core::{Job, JobId, JobStatus};

use crate::format;
use crate::state::jobs::Jobs;
use crate::state::made::{self, What, file_of, what};

use super::prepare::{Collision, Prepare};
use super::shape::{Quality, Sculptor};
use super::skeleton::Bend;

pub const CUT_OUT: &str = "cut_out";
/// Files that the user brought along lie here, so no job made them.
const IMPORTED: &str = "inputs";

/// A job after the first step.
#[derive(Clone, Copy)]
pub struct Asset<'a> {
    job: &'a Job,
    pub what: What,
}

impl<'a> Asset<'a> {
    /// `None` for jobs that make ordinary pictures.
    pub fn of(job: &'a Job) -> Option<Self> {
        what(job).filter(|what| *what != What::Picture).map(|what| Self { job, what })
    }

    pub fn text(&self, name: &str) -> Option<&'a str> {
        made::text(self.job, name)
    }

    pub fn whole(&self, name: &str) -> Option<i64> {
        made::whole(self.job, name)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        made::number(self.job, name)
    }

    /// The file it was made from, relative to the library.
    pub fn input(&self) -> &'a str {
        let name = match self.what {
            What::Ready | What::Rigged => "model",
            _ => "image",
        };
        self.text(name).unwrap_or_default()
    }

    /// Has a skeleton.
    pub fn is_rigged(&self) -> bool {
        self.what == What::Rigged
    }

    /// `None` for everything but models from the engine.
    pub fn quality(&self) -> Option<Quality> {
        (self.what == What::Model).then(|| Quality::of(self.job))
    }

    /// `None` for everything but models from the engine.
    pub fn sculptor(&self) -> Option<Sculptor> {
        (self.what == What::Model).then(|| Sculptor::of(self.job))
    }

    /// The word on its tile.
    pub fn tag(&self) -> &'static str {
        match self.quality() {
            Some(quality) => quality.name(),
            None => match self.what {
                What::Rigged => "Character",
                What::Ready => "Ready",
                _ => "Cut-out",
            },
        }
    }

    /// "Draft · TRELLIS.2 · 20 000 triangles · 1K textures"
    pub fn summary(&self) -> String {
        match self.what {
            What::Picture | What::CutOut => "Without background".into(),
            What::Model => {
                let triangles = format::whole(self.whole("faces").unwrap_or(0));
                let texture = self.whole("texture_size").unwrap_or(0) / 1024;
                let sculptor = Sculptor::of(self.job).name();
                format!("{} · {sculptor} · {triangles} triangles · {texture}K textures", self.tag())
            }
            What::Ready => {
                let form = Prepare::from_job(self.job);
                let levels = match form.levels {
                    1 => "1 level".to_owned(),
                    // One that would ruin the model is left out.
                    levels => format!("up to {levels} levels"),
                };
                let collision = match form.collision {
                    Collision::None => "no collision",
                    _ => "with collision",
                };
                format!("Ready for games · {} · {levels} · {collision}", form.size_text())
            }
            What::Rigged => {
                let bends = match Bend::of(self.job) {
                    Bend::Stiff => "bends stiffly",
                    Bend::Normal => "bends normally",
                    Bend::Soft => "bends softly",
                };
                format!("Has a skeleton · {bends}")
            }
        }
    }
}

/// Everything that led to a job, from the first picture on. Parts that were deleted are missing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chain {
    pub picture: Option<String>,
    /// Belongs to all versions of the same object.
    pub cut_out: Option<String>,
    pub model: Option<JobId>,
    pub ready: Option<JobId>,
    pub rigged: Option<JobId>,
}

impl Chain {
    pub fn of(job: &Job, jobs: &Jobs) -> Self {
        let done = job.status == JobStatus::Succeeded;
        let file = || file_of(job).filter(|_| done).map(|file| file.to_string_lossy().into_owned());
        let Some(asset) = Asset::of(job) else {
            return Self { picture: file(), ..Self::default() };
        };
        let input = asset.input();
        match asset.what {
            What::Picture | What::CutOut => {
                Self { picture: Some(input.into()), cut_out: file(), ..Self::default() }
            }
            What::Model => {
                let maker = jobs.maker(Path::new(input)).and_then(Asset::of);
                let picture = match maker {
                    Some(maker) => Some(maker.input().to_owned()),
                    // A picture that had a transparent background from the start.
                    None => Path::new(input).starts_with(IMPORTED).then(|| input.to_owned()),
                };
                let model = done.then_some(job.id);
                Self { picture, cut_out: Some(input.into()), model, ..Self::default() }
            }
            What::Ready | What::Rigged => {
                let source = jobs.maker(Path::new(input));
                let chain = source.map_or(Self::default(), |source| Self::of(source, jobs));
                let id = done.then_some(job.id);
                match asset.what {
                    What::Ready => Self { ready: id, ..chain },
                    _ => Self { rigged: id, ..chain },
                }
            }
        }
    }
}

/// The running or waiting job that makes `what` from this file, otherwise the newest finished one.
pub fn newest<'a>(jobs: &'a Jobs, what: What, input: &str) -> Option<&'a Job> {
    made_from(jobs, what, input).next()
}

pub fn newest_done<'a>(jobs: &'a Jobs, what: What, input: &str) -> Option<&'a Job> {
    made_from(jobs, what, input).find(|job| job.status == JobStatus::Succeeded)
}

pub fn made_from<'a>(
    jobs: &'a Jobs,
    what: What,
    input: &str,
) -> impl Iterator<Item = &'a Job> + use<'a> {
    let input = input.to_owned();
    let fits = move |asset: Asset<'_>| asset.what == what && asset.input() == input;
    jobs.iter().filter(move |job| Asset::of(job).is_some_and(&fits))
}
