//! Decides which pictures the current view needs.

use std::path::PathBuf;

use lp_core::Job;
use lp_core::api::Command;

use super::addons::{self, Tab};
use super::create::Shown;
use super::create::Source;
use super::images::{Key, Picture, Quality, Slot};
use super::made::is_model;
use super::materials;
use super::materials::item::{Item, Kind};
use super::materials::texture::From as TextureFrom;
use super::studio::asset::Chain;
use super::studio::{From, Step};
use super::training;
use super::{
    Dialog, Effect, LISTED_JOBS, Menu, OFFERED_RESULTS, Page, RECENT_RESULTS, State, library,
    online,
};

impl State {
    pub(super) fn load_images(&mut self) -> Vec<Effect> {
        let mut keys = Vec::new();
        self.needed_pictures(&mut keys);
        let load = |key| match key {
            Key::Web(url) => Effect::Send(Command::LoadOnlineImage(url)),
            file => Effect::LoadImage(file),
        };
        self.images.need(keys).into_iter().map(load).collect()
    }

    fn needed_pictures(&self, keys: &mut Vec<Key>) {
        let thumbnail = |path: PathBuf| Key::File(path, Quality::Thumbnail);
        let full = |path: PathBuf| Key::File(path, Quality::Full);

        // The most important ones come first, because only a few load at once.
        if let Some(compare) = &self.compare {
            for shot in [&compare.after, &compare.before] {
                keys.push(full(self.absolute(&shot.path)));
            }
            match &compare.among {
                Some(jobs) => {
                    let files = jobs.iter().filter_map(|id| self.output(self.jobs.get(*id)?));
                    keys.extend(files.map(thumbnail));
                }
                None => self.recent_thumbnails(RECENT_RESULTS, keys),
            }
        } else {
            match self.page {
                Page::Create => self.create_pictures(keys),
                Page::Studio => self.studio_pictures(keys),
                Page::Materials => self.materials_pictures(keys),
                Page::Library => self.library_pictures(keys),
                Page::Addons => self.addon_pictures(keys),
                Page::Models | Page::Settings => {}
            }
        }
        if self.queue_open {
            let listed = self.jobs.queue().take(LISTED_JOBS);
            listed.for_each(|job| self.small_pictures(job, keys));
        }
        if matches!(self.dialog, Some(Dialog::ForTraining(_))) {
            self.training_covers(keys);
        }
        if self.is_open(Menu::Lora) {
            keys.extend(self.addons.list.iter().filter_map(|a| a.preview.clone()).map(thumbnail));
        }
    }

    fn recent_thumbnails(&self, count: usize, keys: &mut Vec<Key>) {
        let recent = self.recent().take(count).filter_map(|job| self.output(job));
        keys.extend(recent.map(|path| Key::File(path, Quality::Thumbnail)));
    }

    fn create_pictures(&self, keys: &mut Vec<Key>) {
        let create = &self.create;
        if create.shown == Shown::Mask {
            let picture = create.sources.first();
            keys.extend(picture.map(|s| Key::File(self.absolute(&s.path), Quality::Full)));
        }
        let shown = self.shown_job().and_then(|job| self.output(job));
        keys.extend(shown.map(|path| Key::File(path, Quality::Full)));
        let sources = create.used_sources().iter().map(|source| self.absolute(&source.path));
        keys.extend(sources.map(|path| Key::File(path, Quality::Thumbnail)));
        self.recent_thumbnails(RECENT_RESULTS.max(OFFERED_RESULTS), keys);
    }

    fn library_pictures(&self, keys: &mut Vec<Key>) {
        let library = &self.library;
        if let [only] = library.selected[..] {
            let picture = self.jobs.get(only).filter(|job| self.cover_key(job).is_none());
            let path = picture.and_then(|job| self.output(job));
            keys.extend(path.map(|path| Key::File(path, Quality::Full)));
        }
        let count = library.shown.len();
        let visible = library.grid.slice(count, library::CELLS).items(count);
        let jobs = library.shown[visible].iter().filter_map(|id| self.jobs.get(*id));
        jobs.for_each(|job| self.small_pictures(job, keys));
    }

    fn studio_pictures(&self, keys: &mut Vec<Key>) {
        let studio = &self.studio;
        let full = |path: &str| Key::File(self.absolute(path), Quality::Full);
        if studio.step == Step::Picture && studio.from == From::Words {
            let paths = self.studio_batch().into_iter().filter_map(|job| self.output(job));
            keys.extend(paths.map(|path| Key::File(path, Quality::Full)));
        } else if self.studio.shown.is_none() || studio.step < Step::Model {
            let inputs = [&studio.cut_out, &studio.picture].into_iter().flatten();
            keys.extend(inputs.map(|input| full(&input.path)));
        }
        if studio.step == Step::Picture && studio.from == From::Picture {
            self.recent_thumbnails(OFFERED_RESULTS, keys);
        }
        self.studio_models().take(RECENT_RESULTS).for_each(|job| self.small_pictures(job, keys));
    }

    fn materials_pictures(&self, keys: &mut Vec<Key>) {
        let page = &self.materials;
        keys.extend(self.stage_key());
        if page.tab == materials::Tab::Material && page.step == materials::Step::Texture {
            let textures = self.textures().into_iter().filter_map(|job| self.output(job));
            keys.extend(textures.map(|path| Key::File(path, Quality::Full)));
            if page.form.from == TextureFrom::Photo {
                let photo = page.form.photo.as_ref();
                let full = |photo: &Source| Key::File(self.absolute(&photo.path), Quality::Full);
                keys.extend(photo.map(full));
                self.recent_thumbnails(OFFERED_RESULTS, keys);
            }
        }
        let small = |jobs: Vec<&Job>, keys: &mut Vec<Key>| {
            jobs.into_iter().take(RECENT_RESULTS).for_each(|job| self.small_pictures(job, keys));
        };
        match page.tab {
            materials::Tab::Material => small(self.material_ends(), keys),
            materials::Tab::Pieces => {
                small(self.finished_materials().collect(), keys);
                small(self.kits().collect(), keys);
            }
        }
    }

    /// The flat picture on the stage of the Materials page.
    pub fn stage_key(&self) -> Option<Key> {
        let file = self.stage_picture()?;
        Some(if self.materials.once {
            Key::File(file, Quality::Full)
        } else {
            Key::Repeated { file, sideways: self.is_sideways() }
        })
    }

    /// `None` for pictures, which need no picture of themselves.
    fn cover_key(&self, job: &Job) -> Option<Key> {
        let file = self.cover_file(job)?;
        if let Some(surface) = self.surface_of(job) {
            return Some(Key::Ball { surface, file });
        }
        let is_kit = Item::of(job).is_some_and(|item| item.kind == Kind::Pieces);
        (is_kit || is_model(job)).then_some(Key::Cover { model: self.output(job)?, file })
    }

    /// The cut-out stands in for a model that has no picture of its own, and the flat colours for
    /// a material.
    fn stand_in(&self, job: &Job) -> Option<Key> {
        let path = match self.surface_of(job) {
            Some(surface) => surface.base_color,
            None => self.absolute(Chain::of(job, &self.jobs).cut_out?),
        };
        Some(Key::File(path, Quality::Thumbnail))
    }

    /// What [`State::small_picture`] needs.
    fn small_pictures(&self, job: &Job, keys: &mut Vec<Key>) {
        let Some(cover) = self.cover_key(job) else {
            keys.extend(self.output(job).map(|path| Key::File(path, Quality::Thumbnail)));
            return;
        };
        let failed = matches!(self.images.get(&cover), Some(Slot::Failed));
        keys.push(cover);
        if failed {
            keys.extend(self.stand_in(job));
        }
    }

    /// A picture of what the job made, for tiles and lists.
    pub fn small_picture(&self, job: &Job) -> Option<&Picture> {
        let Some(cover) = self.cover_key(job) else {
            return self.images.ready(&self.output(job)?, Quality::Thumbnail);
        };
        self.images.picture(&cover).or_else(|| self.images.picture(&self.stand_in(job)?))
    }

    /// One picture for each training.
    fn training_covers(&self, keys: &mut Vec<Key>) {
        let first = self.training.list.iter().filter_map(|training| training.pictures.first());
        let files = first.map(|picture| self.absolute(&picture.file));
        keys.extend(files.map(|file| Key::File(file, Quality::Thumbnail)));
    }

    fn training_pictures(&self, keys: &mut Vec<Key>) {
        let Some(open) = &self.training.open else { return self.training_covers(keys) };
        let small = |file: PathBuf| Key::File(file, Quality::Thumbnail);
        if open.step != training::Step::Compare {
            let files = open.now.pictures.iter().map(|picture| self.absolute(&picture.file));
            keys.extend(files.map(small));
            return;
        }
        let large = open.large.and_then(|id| self.output(self.jobs.get(id)?));
        keys.extend(large.map(|file| Key::File(file, Quality::Full)));
        let versions = self.versions();
        for row in self.test_rows() {
            let cells = self.test_cells(&row, &versions).into_iter().flatten();
            keys.extend(cells.filter_map(|job| self.output(job)).map(small));
        }
    }

    fn addon_pictures(&self, keys: &mut Vec<Key>) {
        let addons = &self.addons;
        if addons.tab == Tab::Own {
            self.training_pictures(keys);
            return;
        }
        if addons.tab == Tab::Installed {
            let open = addons.open().and_then(|addon| addon.preview.clone());
            keys.extend(open.map(|path| Key::File(path, Quality::Full)));
            let shown = addons.shown();
            let visible = addons.grid.slice(shown.len(), addons::CELLS).items(shown.len());
            let previews = shown[visible].iter().filter_map(|addon| addon.preview.clone());
            keys.extend(previews.map(|path| Key::File(path, Quality::Thumbnail)));
            return;
        }
        let online = &addons.online;
        let open = online.open().and_then(|(_, version)| version.previews.first());
        keys.extend(open.map(|image| Key::Web(image.url.clone())));
        let count = online.models.len();
        let visible = online.grid.slice(count, online::CELLS).items(count);
        let previews = online.models[visible].iter().filter_map(|model| cover(model));
        keys.extend(previews.map(|url| Key::Web(url.to_owned())));
    }
}

/// Address of the picture on a result's card.
pub fn cover(model: &lp_core::OnlineModel) -> Option<&str> {
    let mut previews = model.versions.iter().flat_map(|version| &version.previews);
    previews.next().map(|image| image.url.as_str())
}
