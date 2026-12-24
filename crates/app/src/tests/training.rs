//! Making LoRAs from the user's own pictures, from choosing them to the Create page.

use std::path::PathBuf;

use iced::widget::text_editor::{Action, Edit as Typed};

use lp_core::api::{Event, Progress};
use lp_core::training::{
    DESCRIBE, Kept, Stage, Subject, TEST, TRAIN, TrainingPicture, TrainingSettings,
};
use lp_core::{AddonKind, Family, Training, TrainingId};

use super::*;
use crate::demo::training::example;
use crate::state::actions::{Action as Act, On};
use crate::state::training::{Blocked, Found, Main, Message as Edit, Standing, Step};
use crate::state::{Dialog, Page, addons, library};

pub const MIRA: TrainingId = 1;
pub const RUN: JobId = 100;

/// Mira as the backend knows her, with some of her pictures.
pub fn mira(pictures: usize) -> Training {
    let mut mira = Training { id: MIRA, ..example() };
    mira.pictures.truncate(pictures);
    mira
}

pub fn without_texts(mut training: Training) -> Training {
    training.pictures.iter_mut().for_each(|picture| picture.text.clear());
    training
}

/// With the stages that a run has saved after this many steps.
pub fn learned(mut training: Training, run: JobId, steps: u32) -> Training {
    let every = training.settings.save_every();
    let steps = (1..=steps).filter(|step| step.is_multiple_of(every));
    training.stages.extend(steps.map(|step| Stage { run, step }));
    training
}

pub fn run(training: &Training, status: JobStatus) -> Job {
    Job { outputs: Vec::new(), ..job(RUN, status, training.train().unwrap()) }
}

/// All test pictures of the run. The first ones are ready.
pub fn tested(training: &Training, ready: usize) -> Vec<Job> {
    let ids = RUN + 1..;
    let status = |index| match index {
        index if index < ready => JobStatus::Succeeded,
        index if index == ready => JobStatus::Running,
        _ => JobStatus::Queued,
    };
    let tests = training.tests(RUN).into_iter().enumerate().zip(ids);
    tests.map(|((index, spec), id)| job(id, status(index), spec)).collect()
}

/// The list on the LoRAs page.
pub fn own(trainings: Vec<Training>, mut jobs: Vec<Job>) -> Ui {
    let mut ui = Ui::new();
    // In the order of the backend.
    jobs.sort_by_key(|job| match job.status {
        JobStatus::Running => 0,
        JobStatus::Queued => 1,
        _ => 2,
    });
    let models = ui.state.catalog.models.iter();
    let models = models.map(|m| (m.id.clone(), ModelState::Installed)).collect();
    let snapshot = snapshot(EngineState::Ready, models, jobs, addons());
    ui.event(Event::Snapshot(Box::new(Snapshot { trainings, ..snapshot })));
    ui.send(Message::Go(Page::Addons));
    ui.send(Message::Addons(addons::Message::Tab(addons::Tab::Own)));
    ui
}

pub fn opened(training: Training, jobs: Vec<Job>) -> Ui {
    let id = training.id;
    let mut ui = own(vec![training], jobs);
    ui.train(Edit::Open(id));
    ui
}

/// A run that has ended, with all its test pictures.
pub fn finished() -> Ui {
    let training = learned(mira(12), RUN, 600);
    let mut jobs = vec![run(&training, JobStatus::Succeeded)];
    jobs.extend(tested(&training, usize::MAX));
    opened(training, jobs)
}

impl Ui {
    pub fn train(&mut self, message: Edit) -> Vec<Effect> {
        self.send(Message::Training(message))
    }

    fn step(&self) -> Step {
        self.state.training.open.as_ref().unwrap().step
    }

    fn now(&self) -> &Training {
        &self.state.training.open.as_ref().unwrap().now
    }

    pub fn write(&mut self, picture: usize, text: &str) -> Vec<Effect> {
        let file = self.now().pictures[picture].file.clone();
        self.train(Edit::Text(file.clone(), Action::SelectAll));
        let paste = Action::Edit(Typed::Paste(std::sync::Arc::new(text.to_owned())));
        self.train(Edit::Text(file, paste))
    }

    fn shown_text(&self, picture: usize) -> String {
        let open = self.state.training.open.as_ref().unwrap();
        open.texts[&open.now.pictures[picture].file].text().trim().to_owned()
    }

    /// Reads the files that the page asks for, all of them as if they were these.
    pub fn import(&mut self, found: impl Fn(&PathBuf) -> Result<Found, String>, files: Vec<&str>) {
        let mut effects = self.train(Edit::Import(files.into_iter().map(PathBuf::from).collect()));
        loop {
            let reads = effects.into_iter().find_map(|effect| match effect {
                Effect::ImportForTraining(visit, files) => Some((visit, files)),
                _ => None,
            });
            let Some((visit, files)) = reads else { return };
            effects = self.train(Edit::Imported(visit, files.iter().map(&found).collect()));
        }
    }
}

pub fn found(file: &PathBuf) -> Result<Found, String> {
    let name = file.file_stem().unwrap().to_string_lossy();
    Ok(Found { file: format!("inputs/{name}.png"), size: (900, 1200), text: None })
}

fn saved(effects: Vec<Effect>) -> Vec<Training> {
    let trainings = commands(effects).into_iter().filter_map(|command| match command {
        Command::SaveTraining(training) => Some(training),
        _ => None,
    });
    trainings.collect()
}

/// What the timer for the last change does.
fn wait(ui: &mut Ui, effects: Vec<Effect>) -> Vec<Training> {
    let later = effects.into_iter().filter_map(|effect| match effect {
        Effect::SaveTrainingLater(change) => Some(change),
        _ => None,
    });
    later.collect::<Vec<_>>().into_iter().flat_map(|it| saved(ui.train(Edit::Save(it)))).collect()
}

fn blocked(ui: &Ui) -> Option<Blocked> {
    ui.state.training_main().unwrap().1
}

fn main(ui: &Ui) -> Main {
    ui.state.training_main().unwrap().0
}

fn progress(step: u32) -> Event {
    let step = Some((step, 600));
    Event::Progress(Progress { job: RUN, stage: "Train".into(), step, nodes: (3, 4) })
}

#[test]
fn a_new_training_is_saved_once_and_nothing_typed_meanwhile_is_lost() {
    let mut ui = own(vec![], vec![]);
    assert!(ui.shows("Teach it something of your own"));
    ui.click("New LoRA");
    assert_eq!((ui.step(), ui.now().name.as_str()), (Step::Pictures, "My LoRA"));
    let first = ui.train(Edit::Name("Mira".into()));
    let first = wait(&mut ui, first);
    assert_eq!((first.len(), first[0].id), (1, 0));

    // The answer is still on its way.
    let second = ui.train(Edit::Trigger("miraxo".into()));
    assert_eq!(wait(&mut ui, second), [], "there would be two of it");
    let effects = ui.event(Event::Training(Training { id: 7, ..first[0].clone() }));
    assert_eq!((ui.now().id, ui.now().trigger.as_str()), (7, "miraxo"));
    let rest = wait(&mut ui, effects);
    assert_eq!((rest.len(), rest[0].id, rest[0].trigger.as_str()), (1, 7, "miraxo"));

    assert_eq!(saved(ui.train(Edit::Close)), [], "nothing has changed since");
    assert_eq!(ui.state.training.list.len(), 1);
}

#[test]
fn a_new_training_can_be_left_before_its_id_is_known() {
    let mut ui = own(vec![], vec![]);
    ui.train(Edit::New);
    let first = ui.train(Edit::Name("Mira".into()));
    let first = wait(&mut ui, first).remove(0);
    ui.train(Edit::Trigger("miraxo".into()));
    assert_eq!(saved(ui.train(Edit::Close)), []);
    let rest = saved(ui.event(Event::Training(Training { id: 7, ..first })));
    assert_eq!((rest.len(), rest[0].id, rest[0].trigger.as_str()), (1, 7, "miraxo"));
    assert!(ui.state.training.open.is_none());
}

#[test]
fn a_training_that_nobody_changed_is_not_kept() {
    let mut ui = own(vec![], vec![]);
    ui.train(Edit::New);
    assert_eq!(saved(ui.send(Message::Go(Page::Create))), []);
}

#[test]
fn changes_are_saved_before_the_page_or_the_app_is_left() {
    let leave = [
        Message::Go(Page::Create),
        Message::Training(Edit::Close),
        Message::Training(Edit::Show(Step::Pictures)),
        Message::Addons(addons::Message::Tab(addons::Tab::Installed)),
        Message::CloseRequested,
    ];
    for leave in leave {
        let mut ui = opened(mira(6), vec![]);
        ui.write(0, "on a bridge");
        let sent = saved(ui.send(leave.clone()));
        assert_eq!(sent.len(), 1, "{leave:?}");
        assert_eq!(sent[0].pictures[0].text, "on a bridge");
    }
}

#[test]
fn an_empty_name_is_never_saved() {
    let mut ui = opened(mira(6), vec![]);
    let effects = ui.train(Edit::Name("  ".into()));
    assert!(wait(&mut ui, effects).is_empty());
    assert_eq!(ui.now().name, "  ", "the field stays as it was typed");
}

#[test]
fn files_become_pictures_and_what_is_wrong_with_some_is_told_once() {
    let mut ui = own(vec![], vec![]);
    ui.train(Edit::New);
    let read = |file: &PathBuf| match file.file_stem().unwrap().to_str().unwrap() {
        "film" => Err("film.mov is not a picture that localpipe can read.".into()),
        "again" => found(&"a.png".into()),
        "b" => Ok(Found { text: Some("on a bridge".into()), ..found(file)? }),
        "tiny" => Ok(Found { size: (300, 900), ..found(file)? }),
        _ => found(file),
    };
    let files =
        vec!["a.png", "b.png", "b.txt", "film.mov", "again.png", "c.png", "tiny.png", "B.TXT"];
    ui.import(read, files);
    let files: Vec<&str> = ui.now().pictures.iter().map(|it| it.file.as_str()).collect();
    assert_eq!(files, ["inputs/a.png", "inputs/b.png", "inputs/c.png", "inputs/tiny.png"]);
    assert_eq!(
        (ui.now().pictures[1].text.as_str(), ui.shown_text(1)),
        ("on a bridge", "on a bridge".into())
    );
    assert!(ui.shows("1 picture was here already."));
    assert!(ui.shows("film.mov is not a picture that localpipe can read."));
    assert!(ui.shows("Small, 300 × 900") && ui.shows("1 is small and gives less detail"));
    assert_eq!(blocked(&ui), Some(Blocked::Pictures(1)));
    assert!(ui.shows("One more picture is needed"));

    ui.train(Edit::CloseReport);
    assert!(!ui.shows("1 picture was here already."));
    ui.train(Edit::RemovePicture("inputs/tiny.png".into()));
    assert_eq!(blocked(&ui), Some(Blocked::Pictures(2)));
    ui.import(found, vec!["d.png", "e.png"]);
    assert_eq!((main(&ui), blocked(&ui)), (Main::Show(Step::Texts), None));
}

#[test]
fn more_than_a_hundred_pictures_are_refused() {
    let mut ui = own(vec![], vec![]);
    ui.train(Edit::New);
    let names: Vec<String> = (0..103).map(|i| format!("{i}.png")).collect();
    ui.import(found, names.iter().map(String::as_str).collect());
    assert_eq!(ui.now().pictures.len(), 100);
    assert!(ui.shows("3 pictures were left out, because 100 are the most that can be used."));
}

#[test]
fn pictures_that_arrive_after_leaving_go_nowhere_else() {
    let mut ui = own(vec![mira(6)], vec![]);
    ui.train(Edit::New);
    let effects = ui.train(Edit::Import(vec!["a.png".into()]));
    let Some(Effect::ImportForTraining(visit, _)) = effects.into_iter().next_back() else {
        panic!("nothing is read")
    };
    ui.train(Edit::Open(MIRA));
    assert!(ui.state.toasts.iter().any(|it| it.text.contains("1 picture was not added")));
    ui.train(Edit::Imported(visit, vec![found(&"a.png".into())]));
    assert_eq!(ui.now().pictures.len(), 6);
}

#[test]
fn a_dropped_file_is_added_wherever_the_training_is() {
    let mut ui = opened(mira(6), vec![]);
    ui.train(Edit::Show(Step::Texts));
    let effects = ui.send(Message::Dropped("/home/me/new.png".into()));
    let reads = |effect: &Effect| {
        matches!(effect, Effect::ImportForTraining(_, files)
            if *files == [PathBuf::from("/home/me/new.png")])
    };
    assert!(effects.iter().any(reads), "{effects:?}");
    assert_eq!(ui.step(), Step::Pictures);
}

#[test]
fn pictures_of_the_library_are_copied_into_the_chosen_training() {
    let pictures = (1..=3).map(|id| job(id, JobStatus::Succeeded, spec("a", (512, 512), id)));
    let mut ui = own(vec![mira(6)], pictures.collect());
    ui.send(Message::Go(Page::Library));
    ui.send(Message::Library(library::Message::Click(1)));
    ui.send(Message::Act(On { action: Act::UseForTraining, job: 1 }));
    assert_eq!(ui.state.dialog, Some(Dialog::ForTraining(vec![1])));
    assert!(ui.shows("Which LoRA is this picture for?"));
    let effects = ui.train(Edit::Take(Some(MIRA), vec![1, 3]));
    let library = ui.state.paths.library();
    let wanted = [library.join("images/1.png"), library.join("images/3.png")];
    let reads =
        |effect: &Effect| matches!(effect, Effect::ImportForTraining(_, files) if *files == wanted);
    assert!(effects.iter().any(reads), "{effects:?}");
    assert_eq!((ui.state.page, ui.step(), ui.now().id), (Page::Addons, Step::Pictures, MIRA));
    assert_eq!(ui.state.dialog, None);
}

#[test]
fn nothing_can_start_before_it_is_ready() {
    let mut half = mira(6);
    half.pictures[2].text.clear();
    let mut nameless = mira(6);
    nameless.trigger.clear();
    let cases = [
        (half, Blocked::Texts(1), "Some pictures have no description yet."),
        (nameless, Blocked::Trigger, "The trigger word is missing."),
    ];
    for (training, reason, text) in cases {
        let mut ui = opened(training, vec![]);
        ui.train(Edit::Show(Step::Train));
        assert_eq!((main(&ui), blocked(&ui)), (Main::Start, Some(reason)));
        assert!(ui.shows("Not ready yet") && ui.shows(text));
        assert_eq!(enqueued(ui.send(Message::Generate)), []);
        assert_eq!(enqueued(ui.train(Edit::Start)), []);
        ui.click("Go there");
        assert_eq!(ui.step(), Step::Texts);
    }
    let mut ui = opened(mira(3), vec![]);
    ui.train(Edit::Show(Step::Train));
    assert_eq!(ui.step(), Step::Pictures, "it cannot be reached yet");
    assert_eq!(blocked(&ui), Some(Blocked::Pictures(2)));
}

#[test]
fn missing_models_are_offered_and_texts_can_be_written_without_one() {
    let mut ui = opened(without_texts(mira(6)), vec![]);
    let model = |id: &str, state| Event::Model { id: id.into(), state };
    ui.event(model("qwen3-vl-8b-int8", ModelState::Missing));
    ui.event(model("z-image-base-int8", ModelState::Missing));
    assert_eq!(ui.step(), Step::Texts);
    assert_eq!((main(&ui), blocked(&ui)), (Main::Describe(6), Some(Blocked::Models(DESCRIBE))));
    assert!(ui.shows("You can also write the descriptions yourself."));
    let ask = commands(ui.send(Message::DownloadMissing));
    assert!(matches!(&ask[..], [Command::DownloadModel(id)] if id == "qwen3-vl-8b-int8"));
    for picture in 0..6 {
        ui.write(picture, "on a bridge");
    }
    assert_eq!((main(&ui), blocked(&ui)), (Main::Show(Step::Train), None));
    ui.train(Edit::Show(Step::Train));
    assert_eq!(blocked(&ui), Some(Blocked::Models(TRAIN)));
    let ask = commands(ui.send(Message::DownloadMissing));
    assert!(matches!(&ask[..], [Command::DownloadModel(id)] if id == "z-image-base-int8"));
}

#[test]
fn written_texts_arrive_but_never_replace_what_the_user_typed() {
    let mut ui = opened(without_texts(mira(6)), vec![]);
    ui.write(0, "my own words");
    let effects = ui.send(Message::Generate);
    let orders = commands(effects);
    let [Command::SaveTraining(sent), Command::Enqueue(spec)] = &orders[..] else {
        panic!("it is saved before the job is ordered: {orders:?}")
    };
    assert_eq!((spec.workflow.as_str(), spec.training), (DESCRIBE, Some(MIRA)));
    let sent = sent.clone();
    ui.event(Event::Training(sent.clone()));
    ui.event(Event::Job(job(5, JobStatus::Running, spec.clone())));
    assert_eq!(blocked(&ui), Some(Blocked::Describing));

    // Typed while the job runs, and not saved yet when the answers come.
    ui.write(1, "also mine");
    let mut answer = sent;
    for picture in &mut answer.pictures[1..] {
        picture.text = "written by the model".into();
    }
    ui.event(Event::Training(answer));
    let texts: Vec<String> = (0..4).map(|picture| ui.shown_text(picture)).collect();
    let model = "written by the model";
    assert_eq!(texts, ["my own words", "also mine", model, model]);
    let effects = ui.train(Edit::Show(Step::Texts));
    let sent = saved(effects).remove(0);
    assert_eq!(
        (sent.pictures[1].text.as_str(), sent.pictures[2].text.as_str()),
        ("also mine", model)
    );
}

#[test]
fn an_outdated_answer_does_not_take_back_name_word_or_settings() {
    let mut ui = opened(mira(6), vec![]);
    ui.train(Edit::Name("Mira 2".into()));
    ui.train(Edit::Trigger("miraya".into()));
    ui.train(Edit::Subject(Subject::Style));
    ui.train(Edit::RemovePicture(mira(6).pictures[5].file.clone()));
    ui.event(Event::Training(learned(mira(6), RUN, 300)));
    let now = ui.now();
    assert_eq!((now.name.as_str(), now.trigger.as_str()), ("Mira 2", "miraya"));
    assert_eq!((now.subject, now.pictures.len()), (Subject::Style, 5));
    assert_eq!(now.stages.len(), 3, "only the backend knows them");
}

#[test]
fn writing_all_again_needs_a_yes() {
    let mut ui = opened(mira(6), vec![]);
    ui.train(Edit::Show(Step::Texts));
    ui.click("Write all again");
    assert_eq!(ui.state.dialog, Some(Dialog::DescribeAgain));
    let spec = enqueued(ui.send(Message::Confirm)).remove(0);
    assert_eq!(
        crate::state::training::summary(&job(5, JobStatus::Queued, spec)).unwrap(),
        "6 pictures"
    );
}

#[test]
fn a_run_is_paused_and_goes_on_where_it_was() {
    let mut ui = opened(mira(6), vec![]);
    assert_eq!(ui.step(), Step::Train);
    assert!(ui.shows("Ready to train") && ui.shows("6 pictures, 600 steps, about 13 min"));
    ui.click("Thorough");
    assert!(ui.shows("6 pictures, 900 steps, about 43 min"));
    ui.click("Normal");
    let spec = enqueued(ui.send(Message::Generate)).remove(0);
    assert_eq!((spec.workflow.as_str(), spec.training), (TRAIN, Some(MIRA)));

    let at = |status| Event::Job(Job { outputs: vec![], ..job(RUN, status, spec.clone()) });
    ui.event(at(JobStatus::Queued));
    ui.event(at(JobStatus::Running));
    assert!(ui.shows("It is learning"));
    assert!(ui.shows("waits until the training is finished or paused"));
    ui.event(progress(0));
    assert!(ui.shows("13 min left"), "from experience");
    ui.state.now += 100;
    ui.event(progress(50));
    assert!(ui.shows("Step 50 of 600"));
    assert!(ui.shows("19 min left"), "measured: 2 seconds for each step");
    assert_eq!(enqueued(ui.train(Edit::Start)), [], "it runs already");

    assert_eq!(commands(ui.click("Pause")), [Command::Cancel(RUN)]);
    ui.event(at(JobStatus::Cancelled));
    ui.event(Event::Training(mira(6)));
    assert!(ui.shows("Paused") && ui.shows("Step 50 of 600"));
    assert!(ui.state.training.news.is_empty() && ui.state.toasts.is_empty());
    assert_eq!(main(&ui), Main::GoOn(RUN));
    let go_on = Command::Retry { job: RUN, low_memory: false };
    assert_eq!(commands(ui.send(Message::Generate)), [go_on]);

    // The time in between does not count.
    ui.event(at(JobStatus::Queued));
    ui.state.now += 5000;
    ui.event(at(JobStatus::Running));
    ui.event(progress(50));
    ui.state.now += 10;
    ui.event(progress(60));
    assert!(ui.shows("9 min left"));
}

#[test]
fn after_a_start_of_the_app_the_saved_stages_say_how_far_it_was() {
    let training = learned(mira(6), RUN, 300);
    let run = run(&training, JobStatus::Interrupted);
    let mut ui = own(vec![training], vec![run]);
    assert!(ui.shows("Paused at step 300 of 600"));
    ui.event(Event::Engine(EngineState::Stopped));
    ui.train(Edit::Open(MIRA));
    assert_eq!(ui.step(), Step::Train);
    let sent = commands(ui.click("Go on"));
    let go_on = Command::Retry { job: RUN, low_memory: false };
    assert_eq!(sent, [Command::StartEngine, go_on]);
}

#[test]
fn a_finished_training_is_noticed_until_it_is_opened() {
    let training = mira(6);
    let mut ui = own(vec![training.clone()], vec![run(&training, JobStatus::Running)]);
    ui.send(Message::Go(Page::Create));
    let effects = ui.event(Event::Job(run(&training, JobStatus::Succeeded)));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::RequestAttention)));
    ui.event(Event::Training(learned(training, RUN, 600)));
    assert!(ui.state.training.news.contains(&MIRA));
    assert!(ui.state.toasts.iter().any(|it| it.text.starts_with("Mira is trained.")));
    ui.send(Message::Go(Page::Addons));
    assert!(ui.state.training.news.contains(&MIRA), "the list does not count");
    assert!(ui.shows("Ready to compare"));
    ui.train(Edit::Open(MIRA));
    assert!(ui.state.training.news.is_empty());
    assert_eq!(ui.step(), Step::Compare);
}

#[test]
fn a_run_that_ends_in_front_of_the_user_leads_to_the_comparison() {
    let training = mira(6);
    let mut ui = opened(training.clone(), vec![run(&training, JobStatus::Running)]);
    ui.event(Event::Job(run(&training, JobStatus::Succeeded)));
    ui.event(Event::Training(learned(training, RUN, 600)));
    assert_eq!(ui.step(), Step::Compare);
    assert!(ui.state.training.news.is_empty() && ui.state.toasts.is_empty());
}

#[test]
fn all_versions_of_a_prompt_are_in_one_row() {
    let mut ui = finished();
    let versions = ui.state.versions();
    assert_eq!(versions.first(), Some(&None));
    let steps: Vec<u32> = versions.iter().flatten().map(|stage| stage.step).collect();
    assert_eq!(steps, [100, 200, 300, 400, 500, 600]);
    let rows = ui.state.test_rows();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert!(ui.state.test_cells(row, &versions).iter().all(Option::is_some));
    }
    assert_eq!(ui.state.missing_tests(), []);
    assert_eq!((main(&ui), blocked(&ui)), (Main::Keep(None), Some(Blocked::NothingChosen)));

    // Other prompts add rows and leave the old ones.
    ui.train(Edit::TogglePrompts);
    ui.train(Edit::Prompt(0, "miraxo on a horse".into()));
    ui.train(Edit::AddPrompt);
    assert_eq!(ui.now().prompts.last().unwrap(), "miraxo, ");
    ui.train(Edit::RemovePrompt(2));
    let effects = ui.click("Make 7 pictures");
    let orders = commands(effects);
    assert!(matches!(orders[0], Command::SaveTraining(_)), "{orders:?}");
    assert_eq!(orders.len(), 1 + 7);
    for (id, order) in (300..).zip(&orders[1..]) {
        let Command::Enqueue(spec) = order else { panic!("{order:?}") };
        ui.event(Event::Job(job(id, JobStatus::Queued, spec.clone())));
    }
    assert_eq!(ui.state.test_rows().len(), 3);
    assert_eq!(ui.state.test_rows()[0].prompt, "miraxo on a horse");
}

#[test]
fn a_kept_version_opens_the_create_page_with_its_word() {
    let mut ui = finished();
    let last = Stage { run: RUN, step: 600 };
    let shown = ui.state.test_cells(&ui.state.test_rows()[0], &[Some(last)])[0].unwrap().id;
    ui.train(Edit::Large(Some(shown)));
    assert!(ui.shows("After 600 steps"));
    assert_eq!(main(&ui), Main::Keep(Some(last)));
    let effects = ui.click("Keep this one");
    let preview = Some(PathBuf::from(format!("images/{shown}.png")));
    let keep = Command::KeepStage { training: MIRA, stage: last, preview };
    assert_eq!(commands(effects), [keep]);
    assert_eq!(blocked(&ui), Some(Blocked::Keeping));

    let file = "mira.safetensors".to_owned();
    ui.event(Event::Addon(Addon {
        file: file.clone(),
        name: "Mira".into(),
        family: Some(Family::ZImage),
        trigger_words: vec!["miraxo".into()],
        ..addons().remove(0)
    }));
    let kept = vec![Kept { stage: last, file: file.clone() }];
    ui.event(Event::Training(Training { kept, ..learned(mira(12), RUN, 600) }));
    assert_eq!((main(&ui), blocked(&ui)), (Main::Use(last), None));
    ui.send(Message::Generate);
    assert_eq!(ui.state.page, Page::Create);
    assert_eq!(ui.state.create.loras.last().unwrap().file, file);
    assert!(ui.state.create.prompt_text().contains("miraxo"));

    // Without the LoRA, it can be kept again.
    ui.event(Event::AddonRemoved { kind: AddonKind::Lora, file });
    ui.train(Edit::Open(MIRA));
    assert_eq!(main(&ui), Main::Keep(Some(last)));
}

#[test]
fn a_test_picture_is_compared_with_the_one_without() {
    let mut ui = finished();
    let versions = ui.state.versions();
    let rows = ui.state.test_rows();
    let cells = ui.state.test_cells(&rows[1], &versions);
    let (plain, last) = (cells[0].unwrap().id, cells[6].unwrap().id);
    drop(rows);
    for chosen in [last, plain] {
        ui.train(Edit::Compare(chosen));
        let compare = ui.state.compare.as_ref().unwrap();
        assert_eq!(compare.before.name, "Without the LoRA");
        assert!(compare.before.path.contains(&plain.to_string()));
        assert!(compare.after.name.starts_with("After "));
        assert_eq!(compare.among.as_ref().unwrap().len(), 14);
        ui.send(Message::Escape);
        assert!(ui.state.compare.is_none());
    }
}

#[test]
fn the_newest_run_is_compared_first() {
    let training = learned(learned(mira(6), RUN, 600), RUN + 50, 600);
    let first = run(&training, JobStatus::Succeeded);
    let second = Job { id: RUN + 50, ..first.clone() };
    let mut ui = opened(training, vec![first, second]);
    assert_eq!(ui.state.compared_run(), Some(RUN + 50));
    ui.train(Edit::Run(RUN));
    assert_eq!(ui.state.compared_run(), Some(RUN));
    assert!(ui.state.compared_stages().iter().all(|stage| stage.run == RUN));
    assert_eq!(main(&ui), Main::Test, "it has no test pictures");
}

#[test]
fn jobs_of_trainings_are_only_on_their_page_and_in_the_queue() {
    let training = learned(mira(6), RUN, 600);
    let mut jobs = vec![run(&training, JobStatus::Succeeded)];
    jobs.extend(tested(&training, 3));
    jobs.push(job(1, JobStatus::Succeeded, spec("a hill", (512, 512), 1)));
    let mut ui = own(vec![training], jobs);
    ui.send(Message::Go(Page::Library));
    assert_eq!(ui.state.library.shown, [1]);
    assert_eq!(ui.state.recent().map(|job| job.id).collect::<Vec<_>>(), [1]);
    ui.send(Message::Go(Page::Create));
    assert!(!ui.shows("miraxo"));
    ui.send(Message::ToggleQueue);
    assert!(ui.shows("Train LoRA Mira") && ui.shows("Test picture of Mira"));
    let test = ui.state.jobs.iter().find(|job| job.spec.workflow == TEST && job.id > RUN);
    assert!(crate::state::made::Made::of(test.unwrap()).is_none());
}

#[test]
fn a_picture_behind_a_training_says_what_it_waits_for() {
    let training = mira(6);
    let jobs = vec![
        run(&training, JobStatus::Running),
        job(RUN + 1, JobStatus::Queued, spec("a hill", (512, 512), 1)),
    ];
    let mut ui = own(vec![training], jobs);
    ui.send(Message::Go(Page::Create));
    assert!(ui.shows("A training is running"));
    assert_eq!(commands(ui.click("Pause the training")), [Command::Cancel(RUN)]);
    ui.send(Message::ToggleQueue);
    assert!(ui.shows("Waits for the training") && ui.shows("Pause it to go first"));
}

#[test]
fn a_training_deleted_while_open_closes() {
    let training = mira(6);
    let mut ui = opened(training.clone(), vec![run(&training, JobStatus::Running)]);
    ui.write(0, "never saved");
    ui.event(Event::TrainingRemoved(MIRA));
    ui.event(Event::JobRemoved(RUN));
    assert!(ui.state.training.open.is_none() && ui.shows("Teach it something of your own"));

    let mut ui = opened(training, vec![]);
    ui.write(0, "never saved");
    ui.send(Message::Open(Dialog::DeleteTraining(MIRA)));
    assert!(ui.shows("LoRAs that you have kept stay"));
    assert_eq!(commands(ui.send(Message::Confirm)), [Command::DeleteTraining(MIRA)]);
    assert_eq!(saved(ui.send(Message::Go(Page::Create))), [], "that would bring it back");
}

#[test]
fn the_list_says_where_each_training_is() {
    let running = Training { id: 2, ..mira(6) };
    let ended = learned(Training { id: 3, ..mira(6) }, 30, 600);
    let of = |id, status, training: &Training| Job { id, ..run(training, status) };
    let jobs = vec![of(20, JobStatus::Running, &running), of(30, JobStatus::Succeeded, &ended)];
    let mut ui = own(vec![ended.clone(), running.clone(), mira(12)], jobs);
    let standing = |ui: &Ui, training: &Training| ui.state.standing(training);
    assert_eq!(standing(&ui, &ended), Standing::Ready);
    assert_eq!(standing(&ui, &mira(12)), Standing::Pictures(12));
    for text in ["Ready to compare", "Training, about 13 min left", "12 pictures"] {
        assert!(ui.shows(text), "{text}");
    }
    ui.event(Event::Job(of(20, JobStatus::Failed, &running)));
    assert_eq!(standing(&ui, &running), Standing::Stopped(None));
}

#[test]
fn settings_are_kept_in_their_range() {
    let mut ui = opened(mira(6), vec![]);
    ui.train(Edit::ToggleAdvanced);
    assert!(ui.shows("Learning rate") && ui.shows("Rank"));
    let wild = TrainingSettings { steps: 9, rank: 5, ..TrainingSettings::NORMAL };
    ui.train(Edit::Settings(wild));
    assert_eq!((ui.now().settings.steps, ui.now().settings.rank), (100, 8));
    ui.train(Edit::Seed("12a4".into()));
    assert_eq!(ui.now().settings.seed, 124);
    assert!(ui.shows("Your own settings: about 2 min."));
}

#[test]
fn a_text_file_beside_a_picture_describes_it() {
    let folder = tempfile::tempdir().unwrap();
    let paths = ProjectPaths::new(folder.path().join("project"));
    let file = |name: &str| folder.path().join(name);
    scene(1, 700, 600, 0.0).save(file("one.png")).unwrap();
    std::fs::copy(file("one.png"), file("two.png")).unwrap();
    std::fs::write(file("one.txt"), "\u{feff}on a bridge\n").unwrap();
    std::fs::write(file("three.png"), "no picture").unwrap();
    let files = [file("one.png"), file("two.png"), file("three.png"), folder.path().into()];
    let read = crate::effects::import::for_training(&files, &paths);
    let first = read[0].as_ref().unwrap();
    assert_eq!((first.size, first.text.as_deref()), ((700, 600), Some("on a bridge")));
    assert!(paths.library().join(&first.file).is_file());
    let second = read[1].as_ref().unwrap();
    assert_eq!((&second.file, &second.text), (&first.file, &None), "the same picture, one file");
    assert!(read[2].as_ref().unwrap_err().starts_with("three.png is not a picture"));
    assert!(read[3].as_ref().unwrap_err().contains("is a folder"));
}

#[test]
fn large_test_pictures_are_walked_through_with_the_arrows() {
    use crate::state::Press;
    let mut ui = finished();
    let versions = ui.state.versions();
    let cell = |ui: &Ui, row: usize, column: usize| {
        ui.state.test_cells(&ui.state.test_rows()[row], &versions)[column].unwrap().id
    };
    let first = cell(&ui, 0, 0);
    ui.train(Edit::Large(Some(first)));
    let steps = [(Press::Left, 0, 0), (Press::Right, 0, 1), (Press::Down, 1, 1), (Press::Up, 0, 1)];
    for (press, row, column) in steps {
        ui.send(Message::Press(press));
        let large = ui.state.training.open.as_ref().unwrap().large;
        assert_eq!(large, Some(cell(&ui, row, column)), "{press:?}");
    }
    ui.send(Message::Escape);
    assert_eq!(ui.state.training.open.as_ref().unwrap().large, None);
}

/// Keeps the pictures of a training small in the texts above.
#[test]
fn the_example_is_complete() {
    let example = example();
    assert_eq!(example.unready(), None);
    let is_square = |picture: &TrainingPicture| picture.size.0 == picture.size.1;
    assert!(example.pictures.iter().all(is_square));
}
