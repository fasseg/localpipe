//! Requests to servers on the internet.

use std::error::Error;
use std::time::Duration;

use lp_core::Secret;
use reqwest::header::{LOCATION, RANGE};
use reqwest::redirect::Policy;
use reqwest::{Response, StatusCode, Url};

use crate::hosts::is_local;

/// Says nothing about the app or the user.
const USER_AGENT: &str = "model-browser/1.0";
const MAX_REDIRECTS: usize = 5;
/// For answers that are read completely. Downloads only fail when nothing arrives any more.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct Web {
    http: reqwest::Client,
}

#[derive(Debug)]
pub enum WebError {
    /// Worth another attempt.
    Network(String),
    /// The server misbehaves.
    Refused(String),
}

impl From<reqwest::Error> for WebError {
    fn from(e: reqwest::Error) -> Self {
        // Addresses can contain secrets, for example those of signed download links.
        let e = e.without_url();
        let cause = std::iter::successors(e.source(), |e| (*e).source()).last();
        Self::Network(cause.map_or_else(|| e.to_string(), ToString::to_string))
    }
}

impl Web {
    pub fn new() -> reqwest::Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { http })
    }

    /// Follows redirects itself, so that `key` is only sent to the server in `url`. `from` asks
    /// for the rest of a file.
    pub async fn get(
        &self,
        url: &str,
        key: Option<&Secret>,
        from: Option<u64>,
    ) -> Result<Response, WebError> {
        let damaged = |_| WebError::Refused("the address is not valid".into());
        let first = Url::parse(url).map_err(damaged)?;
        let mut url = first.clone();
        for _ in 0..=MAX_REDIRECTS {
            let allowed = url.scheme() == "https" || (is_local(&url) && is_local(&first));
            if !allowed {
                return Err(WebError::Refused("the server uses an insecure address".into()));
            }
            let mut request = self.http.get(url.clone());
            if let Some(key) = key.filter(|_| url.origin() == first.origin()) {
                request = request.bearer_auth(&key.0);
            }
            if let Some(from) = from {
                request = request.header(RANGE, format!("bytes={from}-"));
            }
            let answer = request.send().await?;
            if !answer.status().is_redirection() {
                return Ok(answer);
            }
            let target = answer.headers().get(LOCATION).and_then(|l| l.to_str().ok());
            url = url.join(target.unwrap_or_default()).map_err(damaged)?;
        }
        Err(WebError::Refused("the server redirects too often".into()))
    }

    /// Reads a complete answer of at most `limit` bytes.
    pub async fn get_all(
        &self,
        url: &str,
        key: Option<&Secret>,
        limit: usize,
    ) -> Result<(StatusCode, Vec<u8>), WebError> {
        let read = async {
            let mut answer = self.get(url, key, None).await?;
            let mut body = vec![];
            while let Some(chunk) = answer.chunk().await? {
                if body.len() + chunk.len() > limit {
                    return Err(WebError::Refused("the answer is too long".into()));
                }
                body.extend_from_slice(&chunk);
            }
            Ok((answer.status(), body))
        };
        let late = |_| WebError::Network("the server did not answer in time".into());
        tokio::time::timeout(ANSWER_TIMEOUT, read).await.map_err(late)?
    }
}
