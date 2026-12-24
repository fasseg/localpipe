use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::asset::TOOL_JOBS;
use crate::training::is_run;
use crate::{
    Addon, AddonKind, Error, Job, JobError, JobId, JobSpec, JobStatus, Result, Settings, Training,
    TrainingId,
};

/// Applied in order. Never edit an entry that has shipped; append a new one.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE job (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        position    INTEGER NOT NULL,
        status      TEXT    NOT NULL,
        spec        TEXT    NOT NULL,
        created_at  INTEGER NOT NULL,
        started_at  INTEGER,
        finished_at INTEGER,
        error       TEXT,
        outputs     TEXT    NOT NULL DEFAULT '[]'
    ) STRICT;
    CREATE INDEX job_queue ON job (status, position);
    CREATE TABLE setting (
        id    INTEGER PRIMARY KEY CHECK (id = 1),
        value TEXT NOT NULL
    ) STRICT;
",
    "
    ALTER TABLE job ADD COLUMN favourite INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE job ADD COLUMN in_queue INTEGER NOT NULL DEFAULT 1;
    CREATE TABLE addon (
        kind  TEXT NOT NULL,
        file  TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY (kind, file)
    ) STRICT, WITHOUT ROWID;
",
    "
    CREATE TABLE ticket (
        id         TEXT    PRIMARY KEY,
        jobs       TEXT    NOT NULL,
        created_at INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;
",
    "
    CREATE TABLE training (
        id    INTEGER PRIMARY KEY AUTOINCREMENT,
        value TEXT NOT NULL
    ) STRICT;
",
];

/// An agent asks again within minutes if it did not get an answer.
const TICKET_SECONDS: i64 = 24 * 60 * 60;

const COLUMNS: &str = "id, status, spec, created_at, started_at, finished_at, error, outputs, \
                       favourite, in_queue";

/// What happened to a job that the user cleared from the queue.
#[derive(Debug, PartialEq)]
pub enum Dismissed {
    /// Queued or running. It must be cancelled first.
    StillActive,
    /// It had no result, so nothing is left of it.
    Deleted(JobId),
    /// It has images, so it stays in the library.
    Kept(Job),
}

/// What became of the jobs of an agent.
#[derive(Debug, PartialEq)]
pub enum Submitted {
    New(Vec<Job>),
    /// The same question came before, and these are its jobs.
    Known(Vec<JobId>),
}

/// The job queue and settings, in one SQLite file.
#[derive(Debug)]
pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|source| Error::Read { path: parent.to_owned(), source })?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut db: Connection) -> Result<Self> {
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let supported = MIGRATIONS.len() as i64;
        let found: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found > supported {
            return Err(Error::NewerSchema { found, supported });
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
            let tx = db.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", index as i64 + 1)?;
            tx.commit()?;
        }
        Ok(Self { db })
    }

    pub fn enqueue(&self, spec: &JobSpec) -> Result<Job> {
        self.db.execute(
            "INSERT INTO job (position, status, spec, created_at)
             VALUES ((SELECT COALESCE(MAX(position), 0) + 1 FROM job), ?1, ?2, ?3)",
            params![encode(JobStatus::Queued)?, serde_json::to_string(spec)?, now()],
        )?;
        self.job(self.db.last_insert_rowid())
    }

    /// Adds all jobs or none, and only once per ticket. The tickets are in the database, because the
    /// program may end after adding the jobs and before saying so.
    pub fn submit(&self, ticket: &str, specs: &[JobSpec]) -> Result<Submitted> {
        let tx = self.db.unchecked_transaction()?;
        let known: Option<String> = self
            .db
            .query_row("SELECT jobs FROM ticket WHERE id = ?1", [ticket], |r| r.get(0))
            .optional()?;
        if let Some(known) = known {
            return Ok(Submitted::Known(serde_json::from_str(&known)?));
        }
        let jobs = specs.iter().map(|spec| self.enqueue(spec)).collect::<Result<Vec<Job>>>()?;
        let ids: Vec<JobId> = jobs.iter().map(|job| job.id).collect();
        self.db.execute(
            "INSERT INTO ticket (id, jobs, created_at) VALUES (?1, ?2, ?3)",
            params![ticket, serde_json::to_string(&ids)?, now()],
        )?;
        self.db.execute("DELETE FROM ticket WHERE created_at < ?1", [now() - TICKET_SECONDS])?;
        tx.commit()?;
        Ok(Submitted::New(jobs))
    }

    pub fn job(&self, id: JobId) -> Result<Job> {
        let sql = format!("SELECT {COLUMNS} FROM job WHERE id = ?1");
        self.db
            .query_row(&sql, [id], |r| Ok(read_job(r)))
            .optional()?
            .ok_or(Error::UnknownJob(id))?
    }

    /// The next job for the engine.
    pub fn next_queued(&self) -> Result<Option<Job>> {
        self.next_where("NOT IN")
    }

    /// The next job for the tools, see [`asset::is_tool_job`](crate::asset::is_tool_job).
    pub fn next_tool_job(&self) -> Result<Option<Job>> {
        self.next_where("IN")
    }

    fn next_where(&self, is_tool: &str) -> Result<Option<Job>> {
        let places = ["?"; TOOL_JOBS.len()].join(", ");
        let sql = format!(
            "SELECT {COLUMNS} FROM job
             WHERE status = 'queued' AND json_extract(spec, '$.workflow') {is_tool} ({places})
             ORDER BY position LIMIT 1"
        );
        self.db.query_row(&sql, TOOL_JOBS, |r| Ok(read_job(r))).optional()?.transpose()
    }

    /// Running, queued in order, then finished with the newest first.
    pub fn jobs(&self) -> Result<Vec<Job>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM job ORDER BY
               CASE status WHEN 'running' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END,
               CASE WHEN status = 'queued' THEN position END,
               finished_at DESC, id DESC"
        );
        let mut statement = self.db.prepare(&sql)?;
        let rows = statement.query_map([], |r| Ok(read_job(r)))?;
        rows.map(|r| r?).collect()
    }

    pub fn start(&self, id: JobId) -> Result<Job> {
        self.db.execute(
            "UPDATE job SET status = 'running', started_at = ?2 WHERE id = ?1",
            params![id, now()],
        )?;
        self.job(id)
    }

    pub fn succeed(&self, id: JobId, outputs: &[PathBuf]) -> Result<Job> {
        self.finish(id, JobStatus::Succeeded, None, outputs)
    }

    pub fn fail(&self, id: JobId, error: &JobError) -> Result<Job> {
        self.finish(id, JobStatus::Failed, Some(error), &[])
    }

    pub fn cancel(&self, id: JobId) -> Result<Job> {
        self.finish(id, JobStatus::Cancelled, None, &[])
    }

    fn finish(
        &self,
        id: JobId,
        status: JobStatus,
        error: Option<&JobError>,
        outputs: &[PathBuf],
    ) -> Result<Job> {
        self.db.execute(
            "UPDATE job SET status = ?2, finished_at = ?3, error = ?4, outputs = ?5 WHERE id = ?1",
            params![
                id,
                encode(status)?,
                now(),
                error.map(serde_json::to_string).transpose()?,
                serde_json::to_string(outputs)?
            ],
        )?;
        self.job(id)
    }

    /// Puts a job without a result at the end of the queue. All others are unchanged, because a new
    /// run would replace their images.
    pub fn retry(&self, id: JobId, low_memory: bool) -> Result<Job> {
        let job = self.job(id)?;
        if !job.status.is_finished() || job.status == JobStatus::Succeeded {
            return Ok(job);
        }
        let spec = JobSpec { low_memory: job.spec.low_memory || low_memory, ..job.spec };
        self.db.execute(
            "UPDATE job SET status = 'queued', spec = ?2, started_at = NULL, finished_at = NULL,
               error = NULL, outputs = '[]', in_queue = 1, position = (SELECT MAX(position) + 1 FROM job)
             WHERE id = ?1",
            params![id, serde_json::to_string(&spec)?],
        )?;
        self.job(id)
    }

    /// Takes a finished job out of the queue.
    pub fn dismiss(&self, id: JobId) -> Result<Dismissed> {
        let job = self.job(id)?;
        if !job.status.is_finished() {
            return Ok(Dismissed::StillActive);
        }
        // A run that was stopped is paused. It stays with its training.
        if job.status == JobStatus::Succeeded || is_run(&job) {
            self.db.execute("UPDATE job SET in_queue = 0 WHERE id = ?1", [id])?;
            return Ok(Dismissed::Kept(Job { in_queue: false, ..job }));
        }
        self.db.execute("DELETE FROM job WHERE id = ?1", [id])?;
        Ok(Dismissed::Deleted(id))
    }

    /// Takes all finished jobs out of the queue.
    pub fn dismiss_finished(&self) -> Result<Vec<Dismissed>> {
        let sql = "SELECT id FROM job WHERE in_queue = 1 AND status NOT IN ('queued', 'running')";
        let mut statement = self.db.prepare(sql)?;
        let ids: Vec<JobId> =
            statement.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let tx = self.db.unchecked_transaction()?;
        let dismissed = ids.into_iter().map(|id| self.dismiss(id)).collect::<Result<_>>()?;
        tx.commit()?;
        Ok(dismissed)
    }

    /// Forgets a finished job. The caller deletes its files. Returns false if it is still active.
    pub fn delete(&self, id: JobId) -> Result<bool> {
        let sql = "DELETE FROM job WHERE id = ?1 AND status NOT IN ('queued', 'running')";
        Ok(self.db.execute(sql, [id])? > 0)
    }

    pub fn set_favourite(&self, id: JobId, favourite: bool) -> Result<Job> {
        self.db.execute("UPDATE job SET favourite = ?2 WHERE id = ?1", params![id, favourite])?;
        self.job(id)
    }

    /// What is known about LoRAs and checkpoints. Entries that cannot be read are left out,
    /// because the files themselves can be scanned again.
    pub fn addons(&self) -> Result<Vec<Addon>> {
        let mut statement = self.db.prepare("SELECT value FROM addon ORDER BY kind, file")?;
        let values = statement.query_map([], |r| r.get::<_, String>(0))?;
        let values: Vec<String> = values.collect::<rusqlite::Result<_>>()?;
        Ok(values.iter().filter_map(|text| serde_json::from_str(text).ok()).collect())
    }

    pub fn save_addon(&self, addon: &Addon) -> Result<()> {
        self.db.execute(
            "INSERT INTO addon (kind, file, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (kind, file) DO UPDATE SET value = excluded.value",
            params![addon.kind.folder(), addon.file, serde_json::to_string(addon)?],
        )?;
        Ok(())
    }

    pub fn delete_addon(&self, kind: AddonKind, file: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM addon WHERE kind = ?1 AND file = ?2",
            params![kind.folder(), file],
        )?;
        Ok(())
    }

    /// Newest first. One that cannot be read is left out, but stays in the database.
    pub fn trainings(&self) -> Result<Vec<Training>> {
        let mut statement = self.db.prepare("SELECT id, value FROM training ORDER BY id DESC")?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        let rows: Vec<(TrainingId, String)> = rows.collect::<rusqlite::Result<_>>()?;
        let read = |(id, text): &(TrainingId, String)| {
            serde_json::from_str(text)
                .ok()
                .map(|training: Training| Training { id: *id, ..training })
        };
        Ok(rows.iter().filter_map(read).collect())
    }

    /// Adds a training with the id 0 and replaces any other. Returns its id, or `None` if it was
    /// deleted.
    pub fn save_training(&self, training: &Training) -> Result<Option<TrainingId>> {
        let value = serde_json::to_string(training)?;
        if training.id == 0 {
            self.db.execute("INSERT INTO training (value) VALUES (?1)", [value])?;
            return Ok(Some(self.db.last_insert_rowid()));
        }
        let sql = "UPDATE training SET value = ?2 WHERE id = ?1";
        let changed = self.db.execute(sql, params![training.id, value])?;
        Ok((changed > 0).then_some(training.id))
    }

    /// Whether it exists, even if it cannot be read.
    pub fn has_training(&self, id: TrainingId) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM training WHERE id = ?1)";
        Ok(self.db.query_row(sql, [id], |r| r.get(0))?)
    }

    pub fn delete_training(&self, id: TrainingId) -> Result<()> {
        self.db.execute("DELETE FROM training WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Call once at startup: a job still marked running was cut off by a crash or power loss.
    pub fn recover_interrupted(&self) -> Result<usize> {
        let sql =
            "UPDATE job SET status = 'interrupted', finished_at = ?1 WHERE status = 'running'";
        Ok(self.db.execute(sql, [now()])?)
    }

    /// Puts running jobs back into the queue. They keep their place, which is before all others.
    pub fn requeue_running(&self) -> Result<usize> {
        let sql = "UPDATE job SET status = 'queued', started_at = NULL WHERE status = 'running'";
        Ok(self.db.execute(sql, [])?)
    }

    pub fn settings(&self) -> Result<Settings> {
        let text: Option<String> = self
            .db
            .query_row("SELECT value FROM setting WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        // Unreadable settings must not stop the app from starting.
        Ok(text
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .unwrap_or_default()
            .sanitized())
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.db.execute(
            "INSERT INTO setting (id, value) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET value = excluded.value",
            [serde_json::to_string(settings)?],
        )?;
        Ok(())
    }
}

fn read_job(row: &Row<'_>) -> Result<Job> {
    let status: String = row.get(1)?;
    let spec: String = row.get(2)?;
    let error: Option<String> = row.get(6)?;
    let outputs: String = row.get(7)?;
    Ok(Job {
        id: row.get(0)?,
        status: serde_json::from_value(serde_json::Value::String(status))?,
        spec: serde_json::from_str(&spec)?,
        created_at: row.get(3)?,
        started_at: row.get(4)?,
        finished_at: row.get(5)?,
        error: error.map(|e| serde_json::from_str(&e)).transpose()?,
        outputs: serde_json::from_str(&outputs)?,
        favourite: row.get(8)?,
        in_queue: row.get(9)?,
    })
}

fn encode(status: JobStatus) -> Result<String> {
    Ok(serde_json::from_value(serde_json::to_value(status)?)?)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::training::TRAIN;
    use crate::{ErrorKind, LoraUse, ParamValue};

    fn spec(title: &str) -> JobSpec {
        JobSpec {
            workflow: "text_to_image".into(),
            title: title.into(),
            params: [
                ("prompt".to_owned(), ParamValue::Text("5".into())),
                ("seed".to_owned(), ParamValue::Int(i64::MAX)),
                ("cfg".to_owned(), ParamValue::Float(1.0)),
            ]
            .into(),
            loras: vec![LoraUse { file: "a.safetensors".into(), strength: 0.8 }],
            low_memory: false,
            written_prompt: None,
            preset: None,
            agent: None,
            training: None,
        }
    }

    fn titles(store: &Store) -> Vec<String> {
        store.jobs().unwrap().into_iter().map(|j| j.spec.title).collect()
    }

    #[test]
    fn a_job_survives_a_round_trip() {
        let store = Store::in_memory().unwrap();
        let queued = store.enqueue(&spec("a")).unwrap();
        assert_eq!(queued.spec, spec("a"));
        assert_eq!(store.next_queued().unwrap().unwrap().id, queued.id);
        assert_eq!(store.start(queued.id).unwrap().status, JobStatus::Running);
        assert!(store.next_queued().unwrap().is_none());
        let done = store.succeed(queued.id, &["images/1.png".into()]).unwrap();
        assert_eq!(done.outputs, [PathBuf::from("images/1.png")]);
        assert!(done.finished_at.is_some());
    }

    #[test]
    fn trainings_keep_their_number_and_a_paused_run_stays() {
        let store = Store::in_memory().unwrap();
        let new = Training::new("Jaxel".into());
        let first = store.save_training(&new).unwrap().unwrap();
        store.delete_training(first).unwrap();
        let second = store.save_training(&new).unwrap().unwrap();
        assert!(second > first, "a number is never used again, because folders have it");
        let gone = Training { id: first, ..new.clone() };
        assert_eq!(store.save_training(&gone).unwrap(), None);
        let changed = Training { id: second, trigger: "jaxel".into(), ..new };
        assert_eq!(store.save_training(&changed).unwrap(), Some(second));
        assert_eq!(store.trainings().unwrap(), [changed]);

        let run = JobSpec { workflow: TRAIN.into(), training: Some(second), ..spec("run") };
        let run = store.enqueue(&run).unwrap().id;
        store.cancel(run).unwrap();
        let Dismissed::Kept(job) = store.dismiss(run).unwrap() else { panic!() };
        assert!(!job.in_queue);
        assert!(store.retry(run, false).unwrap().in_queue);
    }

    #[test]
    fn jobs_for_the_tools_have_their_own_order() {
        let store = Store::in_memory().unwrap();
        let next = |job: Result<Option<Job>>| job.unwrap().map(|job| job.spec.title);
        store.enqueue(&spec("a")).unwrap();
        assert_eq!(next(store.next_tool_job()), None);
        for (title, workflow) in ["b", "c", "d"].into_iter().zip(TOOL_JOBS) {
            store.enqueue(&JobSpec { workflow: workflow.into(), ..spec(title) }).unwrap();
        }
        assert_eq!(next(store.next_queued()).unwrap(), "a");
        for title in ["b", "c", "d"] {
            let job = store.next_tool_job().unwrap().unwrap();
            assert_eq!(job.spec.title, title);
            store.start(job.id).unwrap();
        }
    }

    #[test]
    fn retry_moves_to_the_end_and_clears_the_failure() {
        let store = Store::in_memory().unwrap();
        let a = store.enqueue(&spec("a")).unwrap().id;
        store.enqueue(&spec("b")).unwrap();
        store.start(a).unwrap();
        let error = JobError { kind: ErrorKind::OutOfMemory, message: "m".into(), detail: None };
        assert_eq!(store.fail(a, &error).unwrap().error, Some(error));
        let again = store.retry(a, true).unwrap();
        assert_eq!((again.status, again.error), (JobStatus::Queued, None));
        assert!(again.spec.low_memory);
        assert_eq!(titles(&store), ["b", "a"]);
    }

    #[test]
    fn active_jobs_cannot_be_removed_or_retried() {
        let store = Store::in_memory().unwrap();
        let (a, b) = (store.enqueue(&spec("a")).unwrap().id, store.enqueue(&spec("b")).unwrap().id);
        store.start(a).unwrap();
        assert_eq!(store.dismiss(a).unwrap(), Dismissed::StillActive);
        assert!(!store.delete(a).unwrap() && !store.delete(b).unwrap());
        assert_eq!(store.retry(a, false).unwrap().status, JobStatus::Running);
        store.cancel(a).unwrap();
        assert_eq!(store.dismiss_finished().unwrap(), [Dismissed::Deleted(a)]);
        assert_eq!(titles(&store), ["b"]);
        assert!(matches!(store.job(a), Err(Error::UnknownJob(_))));
    }

    #[test]
    fn a_job_with_images_stays_in_the_library() {
        let store = Store::in_memory().unwrap();
        let id = store.enqueue(&spec("a")).unwrap().id;
        store.start(id).unwrap();
        store.succeed(id, &["1.png".into()]).unwrap();
        assert_eq!(store.retry(id, false).unwrap().status, JobStatus::Succeeded);
        assert!(store.set_favourite(id, true).unwrap().favourite);
        let dismissed = store.dismiss_finished().unwrap();
        assert!(matches!(&dismissed[..], [Dismissed::Kept(job)] if !job.in_queue));
        assert_eq!(store.dismiss_finished().unwrap(), []);
        assert!(store.job(id).unwrap().favourite);
        assert!(store.delete(id).unwrap());
        assert_eq!(store.jobs().unwrap(), []);
    }

    #[test]
    fn addons_are_updated_in_place_and_damaged_ones_are_skipped() {
        let store = Store::in_memory().unwrap();
        let text = r#"{"kind":"lora","file":"a.safetensors","name":"a","size":1}"#;
        let mut addon: Addon = serde_json::from_str(text).unwrap();
        store.save_addon(&addon).unwrap();
        addon.favourite = true;
        store.save_addon(&addon).unwrap();
        store.db.execute("INSERT INTO addon VALUES ('loras', 'b', '{broken')", []).unwrap();
        assert_eq!(store.addons().unwrap(), [addon]);
        store.delete_addon(AddonKind::Lora, "a.safetensors").unwrap();
        assert_eq!(store.addons().unwrap(), []);
    }

    #[test]
    fn a_database_from_phase_one_is_upgraded() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.db");
        let old = Connection::open(&file).unwrap();
        old.execute_batch(MIGRATIONS[0]).unwrap();
        old.pragma_update(None, "user_version", 1).unwrap();
        let sql = "INSERT INTO job (position, status, spec, created_at, outputs)
                   VALUES (1, 'succeeded', ?1, 5, '[\"1.png\"]')";
        let spec = r#"{"workflow":"text_to_image","title":"a","params":{}}"#;
        old.execute(sql, [spec]).unwrap();
        drop(old);
        let job = Store::open(&file).unwrap().jobs().unwrap().remove(0);
        assert_eq!((job.favourite, job.in_queue, job.outputs.len()), (false, true, 1));
    }

    #[test]
    fn a_crash_keeps_the_queue_and_marks_the_running_job() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sub/test.db");
        let store = Store::open(&file).unwrap();
        let a = store.enqueue(&spec("a")).unwrap().id;
        let b = store.enqueue(&spec("b")).unwrap().id;
        store.start(a).unwrap();
        drop(store);
        let store = Store::open(&file).unwrap();
        assert_eq!(store.recover_interrupted().unwrap(), 1);
        assert_eq!(store.job(a).unwrap().status, JobStatus::Interrupted);
        assert_eq!(store.next_queued().unwrap().unwrap().id, b);
    }

    #[test]
    fn a_ticket_adds_its_jobs_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.db");
        let store = Store::open(&file).unwrap();
        let Submitted::New(jobs) = store.submit("t", &[spec("a"), spec("b")]).unwrap() else {
            panic!("the ticket is new")
        };
        let ids: Vec<JobId> = jobs.iter().map(|job| job.id).collect();
        drop(store);
        let store = Store::open(&file).unwrap();
        assert_eq!(store.submit("t", &[spec("a"), spec("b")]).unwrap(), Submitted::Known(ids));
        assert_eq!(titles(&store), ["a", "b"]);
        assert!(matches!(store.submit("u", &[]).unwrap(), Submitted::New(jobs) if jobs.is_empty()));

        store.db.execute("UPDATE ticket SET created_at = 5", []).unwrap();
        store.submit("v", &[]).unwrap();
        let left: i64 =
            store.db.query_row("SELECT COUNT(*) FROM ticket", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 1, "old tickets are forgotten");
    }

    #[test]
    fn a_submission_that_fails_adds_nothing() {
        let store = Store::in_memory().unwrap();
        let sql = "CREATE TRIGGER full BEFORE INSERT ON job WHEN NEW.spec LIKE '%bad%'
                   BEGIN SELECT RAISE(ABORT, 'full'); END";
        store.db.execute_batch(sql).unwrap();
        assert!(store.submit("t", &[spec("a"), spec("bad")]).is_err());
        assert_eq!(titles(&store), [""; 0]);
        assert!(matches!(store.submit("t", &[spec("a")]).unwrap(), Submitted::New(_)));
    }

    #[test]
    fn a_running_job_goes_back_to_the_front() {
        let store = Store::in_memory().unwrap();
        let (a, b) = (store.enqueue(&spec("a")).unwrap().id, store.enqueue(&spec("b")).unwrap().id);
        store.start(a).unwrap();
        store.cancel(a).unwrap();
        store.start(b).unwrap();
        store.enqueue(&spec("c")).unwrap();
        assert_eq!(store.requeue_running().unwrap(), 1);
        let next = store.next_queued().unwrap().unwrap();
        assert_eq!((next.id, next.started_at), (b, None));
        assert_eq!(store.job(a).unwrap().status, JobStatus::Cancelled);
    }

    #[test]
    fn refuses_a_database_from_a_newer_version() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.db");
        drop(Store::open(&file).unwrap());
        Connection::open(&file).unwrap().pragma_update(None, "user_version", 99).unwrap();
        assert!(matches!(Store::open(&file), Err(Error::NewerSchema { found: 99, .. })));
    }

    #[test]
    fn settings_are_saved_and_damaged_ones_fall_back() {
        let store = Store::in_memory().unwrap();
        assert_eq!(store.settings().unwrap(), Settings::default());
        let changed = Settings { live_preview: false, reserve_vram_gb: 2.0, ..Default::default() };
        store.save_settings(&changed).unwrap();
        assert_eq!(store.settings().unwrap(), changed);
        store.db.execute("UPDATE setting SET value = '{broken'", []).unwrap();
        assert_eq!(store.settings().unwrap(), Settings::default());
    }
}
