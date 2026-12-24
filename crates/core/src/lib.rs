//! Shared types: project paths, model catalogue, jobs, settings, storage, and the
//! command/event interface between the UI and the engine side.

pub mod addon;
pub mod agent;
pub mod api;
pub mod asset;
pub mod catalog;
pub mod error;
pub mod job;
pub mod material;
pub mod movement;
pub mod online;
pub mod paths;
pub mod preset;
pub mod rig;
pub mod settings;
pub mod store;
pub mod training;

pub use addon::{Addon, AddonKind, AddonSource, Family, Fit};
pub use asset::ExportProfile;
pub use catalog::{Catalog, Model, ModelFile};
pub use error::{Error, Result};
pub use job::{ErrorKind, Job, JobError, JobId, JobSpec, JobStatus, LoraUse, ParamValue};
pub use movement::Movement;
pub use online::{HostInfo, HostSetting, OnlineModel, OnlineVersion, Secret};
pub use paths::ProjectPaths;
pub use preset::Preset;
pub use settings::{RemoteAgents, Settings};
pub use store::{Dismissed, Store, Submitted};
pub use training::{Training, TrainingId};
