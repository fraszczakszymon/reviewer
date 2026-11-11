//! The personal-access-token transport: HTTPS to `api.github.com` (GraphQL and REST) with
//! `Authorization: Bearer <token>`. It implements the same [`Transport`] as the `gh` CLI one and
//! maps failures through [`interpret_response`], so callers see identical errors.
//!
//! The token is held privately and never appears in `Debug` output or error messages.

use std::fmt;
use std::time::Duration;

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::transport::{HttpResponse, Method, Transport, interpret_response};

pub const DEFAULT_API_URL: &str = "https://api.github.com";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct PatTransport {
    http: reqwest::blocking::Client,
    token: String,
    base_url: String,
}

impl fmt::Debug for PatTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatTransport")
            .field("base_url", &self.base_url)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl PatTransport {
    pub fn new(token: impl Into<String>) -> Result<Self> {
        Self::with_base_url(token, DEFAULT_API_URL)
    }

    /// The API root is injectable so contract tests can talk to a stub on 127.0.0.1.
    pub fn with_base_url(token: impl Into<String>, base_url: impl Into<String>) -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent("reviewer-app")
            .build()
            .map_err(|e| Error::Spawn(format!("couldn't set up HTTPS: {e}")))?;
        Ok(PatTransport {
            http,
            token: token.into().trim().to_owned(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
        })
    }

    fn send(&self, method: Method, url: &str, body: Option<&Value>) -> Result<HttpResponse> {
        let method = match method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Patch => reqwest::Method::PATCH,
            Method::Put => reqwest::Method::PUT,
            Method::Delete => reqwest::Method::DELETE,
        };
        let mut request = self
            .http
            .request(method, url)
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(body) = body {
            let bytes = serde_json::to_vec(body).map_err(|e| Error::InvalidInput(e.to_string()))?;
            request = request
                .header("Content-Type", "application/json")
                .body(bytes);
        }
        let response = request.send().map_err(|e| self.network_error(&e))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
            .collect();
        let body = response.text().map_err(|e| self.network_error(&e))?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }

    /// Timeouts and connection failures mean "not online". The message never carries the token.
    fn network_error(&self, error: &reqwest::Error) -> Error {
        let kind = if error.is_timeout() {
            "the request timed out"
        } else if error.is_connect() {
            "couldn't connect"
        } else {
            "the connection failed"
        };
        Error::Offline {
            message: format!("{kind} ({})", self.base_url),
        }
    }
}

impl Transport for PatTransport {
    fn graphql(&self, query: &str, variables: &Value) -> Result<Value> {
        let body = json!({ "query": query, "variables": variables });
        let url = format!("{}/graphql", self.base_url);
        let response = self.send(Method::Post, &url, Some(&body))?;
        interpret_response(&response, true)
    }

    fn rest(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        let url = format!("{}/{}", self.base_url, path.trim_start_matches('/'));
        let response = self.send(method, &url, body)?;
        interpret_response(&response, false)
    }
}
