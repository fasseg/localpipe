//! The Unix socket through which MCP servers ask the program that has the library open.

use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;
use std::time::Duration;

use lp_core::ProjectPaths;
use lp_core::agent::{Answer, Question};
use lp_core::api::Reply;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;

use crate::process::stop_requested;

const MAX_LINE: usize = 1 << 20;

/// A question and the way to answer it.
pub struct Incoming {
    pub question: Question,
    pub reply: Reply,
}

/// The listening end. Create and drop it while holding the lock of the library, because the file
/// belongs to whoever has the lock.
pub struct Door {
    listener: UnixListener,
    file: PathBuf,
}

impl Door {
    pub fn open(paths: &ProjectPaths) -> io::Result<Self> {
        let file = paths.socket_file();
        // Nobody else can enter this folder, so nobody can connect before the permissions are set.
        // Its name is short because the path of a socket may only have 107 bytes.
        let folder = paths.runtime().join(".door");
        let _ = std::fs::remove_dir_all(&folder);
        DirBuilder::new().mode(0o700).create(&folder)?;
        let new = folder.join("s");
        let opened = UnixListener::bind(&new).and_then(|listener| {
            std::fs::set_permissions(&new, PermissionsExt::from_mode(0o600))?;
            // Clients could not reach a path that is too long.
            std::os::unix::net::SocketAddr::from_pathname(&file)?;
            // Also replaces the file of a program that crashed.
            std::fs::rename(&new, &file)?;
            Ok(Self { listener, file })
        });
        let _ = std::fs::remove_dir_all(&folder);
        opened
    }

    /// The next connection of the same user.
    pub async fn accept(&self) -> UnixStream {
        loop {
            match self.listener.accept().await {
                Ok((stream, _)) if is_same_user(&stream) => return stream,
                Ok(_) => tracing::warn!("refused a connection of another user"),
                Err(e) => {
                    tracing::warn!("a connection failed: {e}");
                    // Too many open files, for example, do not go away at once.
                    sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

fn is_same_user(stream: &UnixStream) -> bool {
    // SAFETY: plain system call that cannot fail.
    let user = unsafe { libc::geteuid() };
    stream.peer_cred().is_ok_and(|peer| peer.uid() == user)
}

/// Answers the questions of one client until it leaves. Once `closing` is set, it still delivers an
/// answer that is on its way.
pub async fn serve(
    stream: UnixStream,
    questions: mpsc::UnboundedSender<Incoming>,
    mut closing: watch::Receiver<bool>,
) {
    let (input, mut output) = stream.into_split();
    let mut input = BufReader::new(input);
    loop {
        let line = tokio::select! {
            line = read_line(&mut input) => line,
            () = stop_requested(&mut closing) => return,
        };
        let answer = match line {
            Err(_) | Ok(Line::End) => return,
            Ok(Line::TooLong) => {
                Answer::Refused("This is too much at once. Ask for fewer things.".into())
            }
            Ok(Line::Complete(line)) => match serde_json::from_slice(&line) {
                Ok(question) => {
                    let (reply, answer) = Reply::new();
                    let _ = questions.send(Incoming { question, reply });
                    // The client asks the next program if there is no answer.
                    let Ok(answer) = answer.await else { return };
                    answer
                }
                Err(e) => Answer::Refused(format!(
                    "localpipe does not understand this question. If localpipe was updated, \
                     restart it and your agent. ({e})"
                )),
            },
        };
        if write_line(&mut output, &answer).await.is_err() {
            return;
        }
    }
}

pub async fn connect(paths: &ProjectPaths) -> io::Result<UnixStream> {
    UnixStream::connect(paths.socket_file()).await
}

/// None if the program went away before it answered.
pub async fn ask(stream: UnixStream, question: &Question) -> Option<Answer> {
    let (input, mut output) = stream.into_split();
    write_line(&mut output, question).await.ok()?;
    let mut line = vec![];
    BufReader::new(input).read_until(b'\n', &mut line).await.ok()?;
    if !line.ends_with(b"\n") {
        return None;
    }
    Some(serde_json::from_slice(&line).unwrap_or_else(|e| {
        Answer::Refused(format!(
            "The answer of localpipe cannot be understood. If localpipe was updated, restart it \
             and your agent. ({e})"
        ))
    }))
}

async fn write_line(
    output: &mut (impl AsyncWriteExt + Unpin),
    value: &impl serde::Serialize,
) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    output.write_all(&line).await
}

#[derive(Debug, PartialEq)]
enum Line {
    Complete(Vec<u8>),
    TooLong,
    End,
}

/// Skips the rest of a line that is too long, so that the next one can be read.
async fn read_line(input: &mut BufReader<impl AsyncRead + Unpin>) -> io::Result<Line> {
    let mut line = vec![];
    let mut fits = true;
    loop {
        let part = input.fill_buf().await?;
        if part.is_empty() {
            return Ok(Line::End);
        }
        let end = part.iter().position(|byte| *byte == b'\n');
        let content = &part[..end.unwrap_or(part.len())];
        fits &= line.len() + content.len() <= MAX_LINE;
        if fits {
            line.extend_from_slice(content);
        }
        let used = content.len() + usize::from(end.is_some());
        input.consume(used);
        if end.is_some() {
            return Ok(if fits { Line::Complete(line) } else { Line::TooLong });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn long_lines_are_skipped() {
        let text = ["a".repeat(MAX_LINE), "b".repeat(MAX_LINE + 1), "c".into(), "rest".into()];
        let text = text.join("\n");
        let mut input = BufReader::new(text.as_bytes());
        let Line::Complete(line) = read_line(&mut input).await.unwrap() else { panic!() };
        assert_eq!(line.len(), MAX_LINE);
        assert_eq!(read_line(&mut input).await.unwrap(), Line::TooLong);
        assert_eq!(read_line(&mut input).await.unwrap(), Line::Complete(b"c".into()));
        assert_eq!(read_line(&mut input).await.unwrap(), Line::End, "an incomplete line");
    }

    #[tokio::test]
    async fn the_socket_is_private_and_replaces_an_old_file() {
        let folder = tempfile::tempdir().unwrap();
        let paths = ProjectPaths::new(folder.path());
        std::fs::create_dir(paths.runtime()).unwrap();
        // A program that crashed leaves its file and maybe the folder.
        drop(std::os::unix::net::UnixListener::bind(paths.socket_file()).unwrap());
        std::fs::create_dir(paths.runtime().join(".door")).unwrap();
        assert!(connect(&paths).await.is_err());

        let door = Door::open(&paths).unwrap();
        let mode = std::fs::metadata(paths.socket_file()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let (client, _) = tokio::join!(connect(&paths), door.accept());
        assert!(client.is_ok());
        drop(door);
        assert_eq!(std::fs::read_dir(paths.runtime()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn a_path_that_is_too_long_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let used = folder.path().as_os_str().len() + "/".len() + "/runtime/".len();
        // The temporary name fits, but the final one does not.
        let paths = ProjectPaths::new(folder.path().join("x".repeat(107 - ".door/s".len() - used)));
        std::fs::create_dir_all(paths.runtime()).unwrap();
        assert!(Door::open(&paths).is_err());
        assert_eq!(std::fs::read_dir(paths.runtime()).unwrap().count(), 0);
    }
}
