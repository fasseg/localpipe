//! Typed access to the jobs that make materials and building pieces, and the way from each of
//! them back to the texture it began with.

use std::path::{Path, PathBuf};

use lp_core::material::{
    BASE_COLOR, FINISH, HEIGHT, MAPS, NORMAL, OCCLUSION, ORM, PIECES, ROUGHNESS, TEXTURES, output,
};
use lp_core::{Job, JobId, JobStatus, ParamValue};
use lp_viewport::{MaterialFiles, SurfaceFiles};

use super::Detail;
use super::finish::Finish;
use super::kit::Kit;
use crate::state::jobs::Jobs;
use crate::state::made;

/// What a job adds to the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A square picture whose edges fit together.
    Texture,
    /// How the surface of a texture reflects light, as it was measured.
    Maps,
    /// A finished material.
    Material,
    Pieces,
}

#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub job: &'a Job,
    pub kind: Kind,
}

impl<'a> Item<'a> {
    /// `None` for jobs that have nothing to do with materials.
    pub fn of(job: &'a Job) -> Option<Self> {
        let kind = match job.spec.workflow.as_str() {
            FINISH => Kind::Material,
            PIECES => Kind::Pieces,
            name if TEXTURES.contains(&name) => Kind::Texture,
            name if MAPS.contains(&name) => Kind::Maps,
            _ => return None,
        };
        Some(Self { job, kind })
    }

    pub fn text(&self, name: &str) -> Option<&'a str> {
        made::text(self.job, name)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        made::number(self.job, name)
    }

    /// The upper and lower edge do not fit together.
    pub fn is_sideways(&self) -> bool {
        self.job.spec.params.get("tile_y") == Some(&ParamValue::Bool(false))
    }

    pub fn detail(&self) -> Detail {
        if self.job.spec.workflow == Detail::Double.workflow() {
            Detail::Double
        } else {
            Detail::Single
        }
    }

    /// The file that it was mainly made from, relative to the library.
    pub fn input(&self) -> Option<&'a str> {
        self.text(match self.kind {
            Kind::Texture | Kind::Maps => "image",
            Kind::Material => BASE_COLOR,
            Kind::Pieces => "wall_base_color",
        })
    }

    /// Every file it was made from, relative to the library.
    pub fn inputs(&self) -> impl Iterator<Item = &'a str> {
        let names: &[&str] = match self.kind {
            Kind::Texture | Kind::Maps => &["image"],
            Kind::Material => &[BASE_COLOR, NORMAL, HEIGHT, ROUGHNESS, OCCLUSION],
            Kind::Pieces => &["wall_base_color", "floor_base_color"],
        };
        let job = self.job;
        names.iter().filter_map(move |name| made::text(job, name))
    }

    /// The word on its tile.
    pub fn tag(&self) -> &'static str {
        match self.kind {
            Kind::Texture => "Texture",
            Kind::Maps => match self.detail() {
                Detail::Single => "Maps 1K",
                Detail::Double => "Maps 2K",
            },
            Kind::Material => "Material",
            Kind::Pieces => "Pieces",
        }
    }

    /// "Material · 1.2 m wide · no metal"
    pub fn summary(&self) -> String {
        match self.kind {
            Kind::Texture | Kind::Maps => {
                let repeats = if self.is_sideways() { "sideways" } else { "in all directions" };
                format!("{} · repeats {repeats}", self.tag())
            }
            Kind::Material => {
                let form = Finish::from_job(self.job);
                format!("Material · {} m wide · {}", form.size, form.metal_text())
            }
            Kind::Pieces => {
                let form = Kit::from_job(self.job);
                let count = match form.pieces.len() {
                    1 => "1 piece".to_owned(),
                    count => format!("{count} pieces"),
                };
                format!("{count} · grid {} m · storeys {} m high", form.grid, form.height)
            }
        }
    }
}

/// The pictures of a material as full paths, ready to be shown in 3D.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Surface {
    pub base_color: PathBuf,
    pub normal: PathBuf,
    pub rest: Rest,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Rest {
    Measured { roughness: PathBuf, occlusion: PathBuf },
    Finished { orm: PathBuf },
}

impl Surface {
    /// `None` for anything but finished jobs that made maps or a material.
    pub fn of(job: &Job, library: &Path) -> Option<Self> {
        let file = |name| output(job, name).map(|file| library.join(file));
        let rest = match Item::of(job)?.kind {
            Kind::Maps => {
                Rest::Measured { roughness: file(ROUGHNESS)?, occlusion: file(OCCLUSION)? }
            }
            Kind::Material => Rest::Finished { orm: file(ORM)? },
            Kind::Texture | Kind::Pieces => return None,
        };
        Some(Self { base_color: file(BASE_COLOR)?, normal: file(NORMAL)?, rest })
    }

    pub fn files(&self) -> MaterialFiles {
        let surface = match self.rest.clone() {
            Rest::Measured { roughness, occlusion } => {
                SurfaceFiles::Separate { roughness, occlusion }
            }
            Rest::Finished { orm } => SurfaceFiles::Packed(orm),
        };
        MaterialFiles { base_color: self.base_color.clone(), normal: self.normal.clone(), surface }
    }
}

/// The finished jobs that led to a job, and itself. Parts that were deleted are missing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Chain {
    pub texture: Option<JobId>,
    pub maps: Option<JobId>,
    pub material: Option<JobId>,
}

impl Chain {
    pub fn of(job: &Job, jobs: &Jobs) -> Self {
        let Some(item) = Item::of(job) else { return Self::default() };
        let source = || item.input().and_then(|path| jobs.maker(Path::new(path)));
        let before = || source().map_or(Self::default(), |source| Self::of(source, jobs));
        let own = (job.status == JobStatus::Succeeded).then_some(job.id);
        match item.kind {
            Kind::Texture => Self { texture: own, ..Self::default() },
            Kind::Maps => Self { maps: own, ..before() },
            Kind::Material => Self { material: own, ..before() },
            Kind::Pieces => before(),
        }
    }
}

/// Jobs of this kind that were made from a file, running and waiting ones first, then the newest.
pub fn made_from<'a>(jobs: &'a Jobs, kind: Kind, input: &str) -> impl Iterator<Item = &'a Job> {
    jobs.iter().filter(move |job| {
        Item::of(job).is_some_and(|item| item.kind == kind && item.input() == Some(input))
    })
}

pub fn newest_done<'a>(jobs: &'a Jobs, kind: Kind, input: &str) -> Option<&'a Job> {
    made_from(jobs, kind, input).find(|job| job.status == JobStatus::Succeeded)
}
