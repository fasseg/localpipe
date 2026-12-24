//! Carries out what [`State::update`](crate::state::State::update) asks for. All slow work runs on
//! background threads.

pub mod import;
pub mod model;
pub mod surface;

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use iced::widget::image::Handle;
use iced::widget::operation;
use iced::widget::operation::AbsoluteOffset;
use iced::{Task, clipboard, window};
use iced_runtime::image::allocate;
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, ImageResult};
use lp_core::api::Command;
use lp_core::{AddonKind, ProjectPaths};
use tokio::sync::mpsc::UnboundedSender;

use crate::state::export;
use crate::state::images::{Key, Picture, Quality};
use crate::state::materials;
use crate::state::remote_agents;
use crate::state::studio::{self, skeleton::Loaded};
use crate::state::training;
use crate::state::{Effect, Message, Target};
use crate::view;
use crate::widgets::focus;

/// Shorter side. Enough for sharp thumbnails on a display with 200 % scaling.
const THUMBNAIL_SIDE: u32 = 320;
const EXIT_LIMIT: Duration = Duration::from_secs(20);
/// Changes are saved once the user has stopped typing for this long.
const SAVE_DELAY: Duration = Duration::from_millis(800);

pub fn run(
    effect: Effect,
    commands: &UnboundedSender<Command>,
    paths: &ProjectPaths,
) -> Task<Message> {
    let library = paths.library();
    match effect {
        Effect::Send(command) => {
            // If the backend is gone, `BackendClosed` already tells the user.
            let _ = commands.send(command);
            Task::none()
        }
        Effect::LoadImage(key) => {
            let wanted = key.clone();
            decode(move || read(&wanted))
                .map(move |picture| Message::ImageLoaded(key.clone(), picture))
        }
        Effect::DecodePreview(job, bytes) => decode(move || image::load_from_memory(&bytes))
            .map(move |picture| Message::PreviewDecoded(job, picture)),
        Effect::DecodeWeb(url, bytes) => decode(move || from_web(&bytes))
            .map(move |picture| Message::ImageLoaded(Key::Web(url.clone()), picture)),
        Effect::PickPicture(index) => Task::future(picture_dialog().pick_file())
            .and_then(move |file| Task::done(Message::Import(index, file.path().into()))),
        Effect::PickAddon(kind) => {
            let title = match kind {
                AddonKind::Lora => "Choose a LoRA",
                AddonKind::Checkpoint => "Choose a checkpoint",
            };
            let dialog =
                rfd::AsyncFileDialog::new().set_title(title).add_filter("Models", &["safetensors"]);
            Task::future(dialog.pick_file())
                .and_then(move |file| Task::done(Message::ImportAddon(kind, file.path().into())))
        }
        Effect::Import(index, file) => {
            let paths = paths.clone();
            let failed = Err("The picture could not be read.".into());
            background(move || import::picture(&file, &paths), failed)
                .map(move |result| Message::Imported(index, result))
        }
        Effect::PickObject => Task::future(picture_dialog().pick_file()).and_then(|file| {
            Task::done(Message::Studio(studio::Message::Import(file.path().into())))
        }),
        Effect::ImportObject(file) => {
            let paths = paths.clone();
            let failed = Err("The picture could not be read.".into());
            background(move || import::object(&file, &paths), failed)
                .map(|result| Message::Studio(studio::Message::Imported(result)))
        }
        Effect::Inspect(path) => {
            let file = library.join(&path);
            background(move || model::inspect(&file), None)
                .map(move |seen| Message::Studio(studio::Message::Inspected(path.clone(), seen)))
        }
        Effect::LoadModel(path) => {
            let file = path.clone();
            let failed = Err("The 3D model could not be loaded.".into());
            background(move || model::load(&file), failed).map(move |result| {
                Message::Studio(studio::Message::ModelLoaded(path.clone(), result))
            })
        }
        Effect::GuessJoints(Loaded { path, model }) => {
            background(move || model.guess_joints(), None)
                .map(move |guess| Message::Studio(studio::Message::Guessed(path.clone(), guess)))
        }
        Effect::PickPhoto => Task::future(picture_dialog().pick_file()).and_then(|file| {
            Task::done(Message::Materials(materials::Message::Import(file.path().into())))
        }),
        Effect::ImportPhoto(file) => {
            let paths = paths.clone();
            let failed = Err("The picture could not be read.".into());
            background(move || import::picture(&file, &paths), failed)
                .map(|result| Message::Materials(materials::Message::Imported(result)))
        }
        Effect::LoadSolid(solid) => {
            let wanted = solid.clone();
            let failed = Err("It could not be loaded.".into());
            background(move || surface::load(&wanted), failed).map(move |result| {
                Message::Materials(materials::Message::Loaded(solid.clone(), result))
            })
        }
        Effect::DeleteCover(file) => background(move || model::delete_cover(&file), ()).discard(),
        Effect::PickTrainingPictures => {
            let dialog = picture_dialog().set_title("Choose pictures to learn from");
            Task::future(dialog.pick_files()).and_then(|files| {
                let files = files.iter().map(|file| file.path().into()).collect();
                Task::done(Message::Training(training::Message::Import(files)))
            })
        }
        Effect::ImportForTraining(visit, files) => {
            let paths = paths.clone();
            let failed = vec![Err("The pictures could not be read.".into())];
            background(move || import::for_training(&files, &paths), failed)
                .map(move |results| Message::Training(training::Message::Imported(visit, results)))
        }
        Effect::SaveTrainingLater(change) => {
            Task::perform(tokio::time::sleep(SAVE_DELAY), move |()| {
                Message::Training(training::Message::Save(change))
            })
        }
        Effect::RequestAttention => window::latest().and_then(|id| {
            window::request_user_attention(id, Some(window::UserAttention::Informational))
        }),
        Effect::PickFolder(start) => {
            let mut dialog =
                rfd::AsyncFileDialog::new().set_title("Choose a folder for your exports");
            if let Some(start) = start {
                dialog = dialog.set_directory(start);
            }
            Task::future(dialog.pick_folder()).and_then(|folder| {
                Task::done(Message::Export(export::Message::FolderPicked(folder.path().into())))
            })
        }
        Effect::PickAgentsFolder(start) => {
            let mut dialog =
                rfd::AsyncFileDialog::new().set_title("Choose the folder of your project");
            if let Some(start) = start {
                dialog = dialog.set_directory(start);
            }
            Task::future(dialog.pick_folder()).and_then(|folder| {
                let folder = remote_agents::Message::Folder(Some(folder.path().into()));
                Task::done(Message::RemoteAgents(folder))
            })
        }
        Effect::Measure(path) => {
            let file = library.join(&path);
            background(move || image::image_dimensions(file).ok(), None)
                .map(move |size| Message::Measured(path.clone(), size))
        }
        Effect::SaveMask(revision, mask) => {
            let paths = paths.clone();
            let failed = Err("The area could not be saved.".into());
            background(move || import::mask(mask.image(), &paths), failed)
                .map(move |result| Message::MaskSaved(revision, result))
        }
        Effect::LoadMask(path) => {
            let file = library.join(&path);
            let load = move || image::open(file).ok().map(|image| Arc::new(image.into_luma8()));
            background(load, None).map(move |mask| Message::MaskLoaded(path.clone(), mask))
        }
        Effect::OpenFolder(folder) => {
            let shown = folder.to_string_lossy().into_owned();
            let problem = format!("Your file manager could not be opened. The folder is {shown}");
            Task::future(open(shown, problem)).and_then(Task::done)
        }
        Effect::OpenPage(url) if is_web_address(&url) => {
            let problem = format!("Your browser could not be opened. The address is {url}");
            Task::future(open(url, problem)).and_then(Task::done)
        }
        Effect::OpenPage(url) => {
            tracing::warn!("refused to open {url:?}");
            Task::none()
        }
        Effect::Copy(text) => clipboard::write(text),
        Effect::MoveFocus { backwards } => focus::move_focus(backwards),
        Effect::Focus(target) => {
            let id = match target {
                Target::Dialog => view::dialog::SAFE_CHOICE,
                Target::Menu => view::MENU_START,
                Target::MenuButton(menu) => view::button_id(menu),
                Target::KeyField => view::KEY_FIELD,
            };
            operation::focus(id).chain(focus::reveal_focused())
        }
        Effect::ScrollTo(list, y) => {
            operation::scroll_to(view::list_id(list), AbsoluteOffset { x: 0.0, y })
        }
        Effect::StartExitTimer => {
            Task::perform(tokio::time::sleep(EXIT_LIMIT), |()| Message::CloseNow)
        }
        Effect::Exit => iced::exit(),
    }
}

fn picture_dialog() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_title("Choose a picture")
        .add_filter("Pictures", &["png", "jpg", "jpeg", "webp"])
}

pub fn read(key: &Key) -> ImageResult<DynamicImage> {
    let (path, quality) = match key {
        Key::File(path, quality) => (path, quality),
        Key::Cover { model, file } => return model::cover(model, file),
        Key::Ball { surface, file } => return surface::ball(surface, file),
        Key::Repeated { file, sideways } => return surface::repeated(file, *sideways),
        Key::Web(_) => {
            return Err(image::ImageError::IoError(std::io::ErrorKind::InvalidInput.into()));
        }
    };
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    reader.limits(import::limits());
    let image = reader.decode()?;
    Ok(match quality {
        Quality::Full => image,
        Quality::Thumbnail => thumbnail(image),
    })
}

/// So small that the shorter side still fills a square tile.
fn thumbnail(image: DynamicImage) -> DynamicImage {
    let (width, height) = (image.width(), image.height());
    if width.min(height) <= THUMBNAIL_SIDE {
        // Something as wide as a panorama strip still has to stay small.
        return within(image, 4 * THUMBNAIL_SIDE);
    }
    let scale = f64::from(THUMBNAIL_SIDE) / f64::from(width.min(height));
    let side = |length: u32| (f64::from(length) * scale).round() as u32;
    let (width, height) = (side(width).min(1280), side(height).min(1280));
    image.resize(width, height, FilterType::Triangle)
}

/// `DynamicImage::thumbnail` would also enlarge small pictures.
fn within(image: DynamicImage, side: u32) -> DynamicImage {
    if image.width().max(image.height()) <= side { image } else { image.thumbnail(side, side) }
}

/// Previews come from strangers, so they get tighter limits.
pub fn from_web(bytes: &[u8]) -> ImageResult<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8_192);
    limits.max_image_height = Some(8_192);
    limits.max_alloc = Some(200 << 20);
    reader.limits(limits);
    Ok(within(reader.decode()?, 720))
}

fn background<T: Clone + Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    failed: T,
) -> Task<T> {
    Task::future(async move {
        tokio::task::spawn_blocking(work).await.unwrap_or_else(|error| {
            tracing::error!("a background task failed: {error}");
            failed
        })
    })
}

/// Decodes in the background and uploads the pixels before anything tries to draw them.
fn decode(
    load: impl FnOnce() -> ImageResult<DynamicImage> + Send + 'static,
) -> Task<Option<Picture>> {
    let load = move || match load() {
        Ok(image) => Some(to_handle(image)),
        Err(error) => {
            tracing::warn!("cannot decode image: {error}");
            None
        }
    };
    background(load, None).then(|handle| match handle {
        Some(handle) => allocate(handle.clone()).map(move |allocation| {
            Some(Picture { handle: handle.clone(), _allocation: allocation.ok() })
        }),
        None => Task::done(None),
    })
}

pub fn to_handle(image: DynamicImage) -> Handle {
    let pixels = image.into_rgba8();
    Handle::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
}

/// Addresses can come from search results, and `xdg-open` would also start programs.
pub fn is_web_address(url: &str) -> bool {
    let plain = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '\\' | '`' | '<' | '>');
    url.strip_prefix("https://").is_some_and(|rest| !rest.is_empty()) && url.chars().all(plain)
}

/// Opens a folder or an address with the desktop's default program.
async fn open(what: impl AsRef<std::ffi::OsStr>, problem: String) -> Option<Message> {
    let opened = tokio::process::Command::new("xdg-open").arg(what).status().await;
    let worked = opened.is_ok_and(|status| status.success());
    (!worked).then_some(Message::Problem(problem))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_are_opened() {
        assert!(is_web_address("https://example.org/models/7?modelVersionId=8"));
        for wrong in ["http://example.org", "file:///etc", "https://", "https://a b", "-h", ""] {
            assert!(!is_web_address(wrong), "{wrong}");
        }
    }

    #[test]
    fn thumbnails_fill_a_square_tile() {
        let size = |width, height| {
            let small = thumbnail(DynamicImage::new_rgb8(width, height));
            (small.width(), small.height())
        };
        assert_eq!(size(1360, 768), (567, 320));
        assert_eq!(size(100, 80), (100, 80));
        assert!(size(5000, 400).0 <= 1280);
    }

    #[test]
    fn a_picture_that_unpacks_to_something_huge_is_refused() {
        let mut png = Cursor::new(Vec::new());
        DynamicImage::new_luma8(9_000, 9_000).write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert!(from_web(png.get_ref()).is_err());
        assert!(from_web(b"not a picture").is_err());
    }
}
