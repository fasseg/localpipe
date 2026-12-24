//! Pictures on their way into a training. Many can be chosen at once, so they are read a few at a
//! time, and what was wrong with some of them is told in one place at the end.

use std::collections::VecDeque;
use std::path::PathBuf;

use iced::widget::text_editor;
use lp_core::training::{MOST_PICTURES, TrainingPicture};

use super::Open;

/// Large photos take a lot of memory while they are read.
const AT_ONCE: usize = 4;
/// Reasons that are told in full.
const SHOWN_PROBLEMS: usize = 3;

/// A picture that is in the library now.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Relative to the library.
    pub file: String,
    pub size: (u32, u32),
    /// From a text file with the same name.
    pub text: Option<String>,
}

#[derive(Debug, Default)]
pub struct Import {
    waiting: VecDeque<PathBuf>,
    busy: usize,
    /// They were in the training already.
    known: usize,
    /// There was no room for them.
    refused: usize,
    /// One sentence for each file that could not be read.
    problems: Vec<String>,
}

impl Import {
    pub fn is_busy(&self) -> bool {
        self.busy > 0
    }

    /// How many files are not read yet.
    pub fn left(&self) -> usize {
        self.busy + self.waiting.len()
    }

    pub(super) fn add(&mut self, files: Vec<PathBuf>) {
        if !self.is_busy() {
            *self = Self::default();
        }
        // Someone who takes all files of a folder has the descriptions among them, which are read
        // together with their pictures.
        let is_text =
            |file: &PathBuf| file.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
        self.waiting.extend(files.into_iter().filter(|file| !is_text(file)));
    }

    /// The files to read next, or none if some are being read already.
    pub(super) fn next(&mut self) -> Vec<PathBuf> {
        if self.is_busy() {
            return Vec::new();
        }
        let next: Vec<PathBuf> = self.waiting.drain(..self.waiting.len().min(AT_ONCE)).collect();
        self.busy = next.len();
        next
    }

    /// What there is to say about pictures that were not added.
    pub fn report(&self) -> Vec<String> {
        let pictures =
            |count| if count == 1 { "1 picture".into() } else { format!("{count} pictures") };
        let mut lines = Vec::new();
        if self.known > 0 {
            let verb = if self.known == 1 { "was" } else { "were" };
            lines.push(format!("{} {verb} here already.", pictures(self.known)));
        }
        if self.refused > 0 {
            let verb = if self.refused == 1 { "was" } else { "were" };
            lines.push(format!(
                "{} {verb} left out, because {MOST_PICTURES} are the most that can be used.",
                pictures(self.refused)
            ));
        }
        lines.extend(self.problems.iter().take(SHOWN_PROBLEMS).cloned());
        match self.problems.len().saturating_sub(SHOWN_PROBLEMS) {
            0 => {}
            1 => lines.push("1 more file could not be used.".into()),
            more => lines.push(format!("{more} more files could not be used.")),
        }
        lines
    }
}

impl Open {
    pub(super) fn imported(&mut self, results: Vec<Result<Found, String>>) {
        self.import.busy = 0;
        for result in results {
            let found = match result {
                Ok(found) => found,
                Err(problem) => {
                    self.import.problems.push(problem);
                    continue;
                }
            };
            // The same picture always gets the same file.
            if self.now.pictures.iter().any(|picture| picture.file == found.file) {
                self.import.known += 1;
            } else if self.now.pictures.len() >= MOST_PICTURES {
                self.import.refused += 1;
            } else {
                let text = found.text.unwrap_or_default();
                let editor = text_editor::Content::with_text(&text);
                self.texts.insert(found.file.clone(), editor);
                let picture = TrainingPicture { file: found.file, text, size: found.size };
                self.now.pictures.push(picture);
            }
        }
    }
}
