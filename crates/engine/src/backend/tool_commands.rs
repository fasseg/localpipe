//! 3D models, materials and pieces: the queue of jobs for the tools, and exports.

use std::path::PathBuf;

use lp_core::agent::Answer;
use lp_core::api::{Event, Export, Reply};
use lp_core::{ExportProfile, Job, JobId, JobStatus, ParamValue, Settings, asset, material, rig};

use super::{AfterStop, Backend, Message};
use crate::export::{Exporter, Movements, Source};
use crate::outputs;
use crate::tool_job::ToolRunner;
use crate::tools::Tools;

impl Backend {
    /// Runs next to a job of the engine, which these jobs do not need.
    pub(super) fn start_next_tool_job(&mut self) {
        // The setup may be replacing the tools.
        let in_setup = self.setup.is_some() || self.after_stop == AfterStop::RunSetup;
        if self.running_tool.is_some() || in_setup {
            return;
        }
        let next = self.store.next_tool_job();
        let Some(job) = self.start_job(next) else { return };
        self.running_tool = Some(self.run_job(job.id, |backend, cancelled| {
            let runner = ToolRunner {
                paths: backend.paths.clone(),
                tools: Tools::new(&backend.paths, &backend.options),
                events: backend.events.clone(),
                job,
                cancelled,
            };
            runner.run()
        }));
    }

    pub(super) fn export(
        &mut self,
        job: JobId,
        profile: ExportProfile,
        folder: PathBuf,
        movements: Vec<String>,
        replace: bool,
        reply: Option<Reply>,
    ) {
        let (source, name) = match self.exportable(job, &movements) {
            Ok(found) => found,
            Err(message) => {
                let result = Export::Failed(message);
                return match reply {
                    Some(reply) => reply.send(Answer::Exported(result)),
                    None => self.send(Event::Exported { job, profile, result }),
                };
            }
        };
        let exporter = Exporter {
            paths: self.paths.clone(),
            tools: Tools::new(&self.paths, &self.options),
            source,
            name,
            profile,
            folder: folder.clone(),
            replace,
            turn: self.export_turn.clone(),
            stop: self.stop_tasks.subscribe(),
        };
        let inbox = self.inbox.clone();
        while self.exports.try_join_next().is_some() {}
        self.exports.spawn(async move {
            if let Some(result) = exporter.run().await {
                let _ = inbox.send(Message::Exported {
                    job,
                    profile,
                    folder,
                    movements,
                    result,
                    reply,
                });
            }
        });
    }

    /// The files of a finished job and the name for its export.
    fn exportable(&self, id: JobId, moves: &[String]) -> Result<(Source, String), String> {
        if self.setup.is_some() {
            return Err("The setup is still running. Export again when it has finished.".into());
        }
        let job = self.store.job(id).map_err(|_| "This result no longer exists.")?;
        let mut source = self.source_of(&job)?;
        if let Source::Character { movements, .. } = &mut source {
            *movements = Movements::new(&self.paths, moves)
                .map_err(|id| format!("There is no movement called {id:?}."))?;
        }
        let name = match job.spec.params.get("name") {
            Some(ParamValue::Text(name)) => asset::file_name(name),
            _ => asset::file_name(&job.spec.title),
        };
        Ok((source, name))
    }

    fn source_of(&self, job: &Job) -> Result<Source, &'static str> {
        let library = self.paths.library();
        let succeeded = job.status == JobStatus::Succeeded;
        let existing = |output: Option<&std::path::Path>, missing| {
            output.and_then(|o| outputs::file_inside(&library, o).ok()).ok_or(missing)
        };
        let number = |name| match job.spec.params.get(name) {
            Some(ParamValue::Float(value)) => Some(*value),
            Some(ParamValue::Int(value)) => Some(*value as f64),
            _ => None,
        };
        let workflow = job.spec.workflow.as_str();
        match workflow {
            material::FINISH if succeeded => {
                let missing = "A file of this material is missing. Finish the material again.";
                let map = |name| existing(material::output(job, name), missing);
                Ok(Source::Material {
                    base_color: map(material::BASE_COLOR)?,
                    normal: map(material::NORMAL)?,
                    orm: map(material::ORM)?,
                    height: map(material::HEIGHT)?,
                    size: number("size").ok_or(missing)?,
                })
            }
            material::PIECES if succeeded => {
                let missing = "The file of these pieces is missing. Build the pieces again.";
                Ok(Source::Pieces {
                    model: existing(material::output(job, "pieces"), missing)?,
                    grid: number("grid").ok_or(missing)?,
                })
            }
            asset::PREPARE if succeeded => {
                let missing = "The file of this model is missing. Make it ready for games again.";
                let first = job.outputs.first().map(PathBuf::as_path);
                Ok(Source::Model { model: existing(first, missing)? })
            }
            rig::RIG if succeeded => {
                let missing = "The file of this character is missing. Make its skeleton again.";
                let first = job.outputs.first().map(PathBuf::as_path);
                Ok(Source::Character { model: existing(first, missing)?, movements: None })
            }
            rig::RIG => Err("Make the skeleton first, then export the character."),
            material::PIECES => Err("Build the pieces first, then export them."),
            material::FINISH => Err("Finish the material first, then export it."),
            _ if material::TEXTURES.contains(&workflow) || material::MAPS.contains(&workflow) => {
                Err("Finish the material first, then export it.")
            }
            _ => Err("Make the model ready for games first, then export it."),
        }
    }

    pub(super) fn exported(
        &mut self,
        job: JobId,
        profile: ExportProfile,
        folder: PathBuf,
        movements: Vec<String>,
        result: Export,
    ) {
        if matches!(result, Export::Done { .. }) {
            // Other things have none, which says nothing about the next character.
            let is_character = self.store.job(job).is_ok_and(|job| job.spec.workflow == rig::RIG);
            let settings = &self.settings;
            let export_movements =
                if is_character { movements } else { settings.export_movements.clone() };
            self.save_settings(Settings {
                export_profile: profile,
                export_folder: Some(folder),
                export_movements,
                ..self.settings.clone()
            });
        }
        self.send(Event::Exported { job, profile, result });
    }
}
