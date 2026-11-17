//! The transport seam: how a request reaches GitHub. The `gh` CLI transport and the PAT
//! transport (HTTPS with a Keychain token) implement the same trait and reuse
//! [`interpret_response`] so both map failures identically.

use serde_json::Value;

use crate::error::{Error, GraphQlError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    Put,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Patch => "PATCH",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

/// Raw access to GitHub. Only [`crate::Client`] calls this; nothing else in the app should.
pub trait Transport {
    /// Runs a GraphQL document and returns its `data` object. GraphQL errors become
    /// [`Error`] variants; partial data is kept in [`Error::GraphQl`].
    fn graphql(&self, query: &str, variables: &Value) -> Result<Value>;

    /// Calls a REST endpoint (`path` relative to the API root, e.g. `repos/o/r`). Returns the
    /// decoded JSON body, or `Value::Null` for an empty body.
    fn rest(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value>;

    /// POSTs a file's bytes to GitHub's upload host (`uploads.github.com`); `path` includes the
    /// query (e.g. `user-attachments/assets?name=…`). Returns the decoded JSON body.
    fn upload(&self, path: &str, bytes: &[u8]) -> Result<Value>;
}

impl<T: Transport + ?Sized> Transport for &T {
    fn graphql(&self, query: &str, variables: &Value) -> Result<Value> {
        (**self).graphql(query, variables)
    }
    fn rest(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        (**self).rest(method, path, body)
    }
    fn upload(&self, path: &str, bytes: &[u8]) -> Result<Value> {
        (**self).upload(path, bytes)
    }
}

impl<T: Transport + ?Sized> Transport for Box<T> {
    fn graphql(&self, query: &str, variables: &Value) -> Result<Value> {
        (**self).graphql(query, variables)
    }
    fn rest(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        (**self).rest(method, path, body)
    }
    fn upload(&self, path: &str, bytes: &[u8]) -> Result<Value> {
        (**self).upload(path, bytes)
    }
}

/// An HTTP response as a transport saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Maps an HTTP response onto the crate's result: status codes to error variants, then (for
/// GraphQL) the `errors` array via [`interpret_graphql_body`].
pub fn interpret_response(response: &HttpResponse, graphql: bool) -> Result<Value> {
    let status = response.status;
    let body: Option<Value> = serde_json::from_str(&response.body).ok();
    let message = body
        .as_ref()
        .and_then(|b| b.get("message"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("HTTP {status}"));

    if !(200..300).contains(&status) {
        return Err(match status {
            401 => Error::NotAuthenticated { message },
            403 | 429 if is_rate_limited(response, &message) => rate_limited(response, message),
            403 => Error::Forbidden {
                message,
                accepted_permissions: response
                    .header("x-accepted-github-permissions")
                    .map(str::to_owned),
            },
            404 => Error::NotFound { message },
            _ => Error::Http { status, message },
        });
    }

    if response.body.trim().is_empty() {
        return if graphql {
            Err(Error::Malformed("empty GraphQL response".into()))
        } else {
            Ok(Value::Null)
        };
    }
    let body =
        body.ok_or_else(|| Error::malformed("response body is not JSON", snippet(&response.body)))?;
    if !graphql {
        return Ok(body);
    }
    interpret_graphql_body(body).map_err(|err| match err {
        Error::RateLimited { message, .. } => rate_limited(response, message),
        other => other,
    })
}

fn is_rate_limited(response: &HttpResponse, message: &str) -> bool {
    response.header("x-ratelimit-remaining") == Some("0")
        || response.header("retry-after").is_some()
        || message.to_ascii_lowercase().contains("rate limit")
}

fn rate_limited(response: &HttpResponse, message: String) -> Error {
    Error::RateLimited {
        message,
        retry_after_secs: response
            .header("retry-after")
            .and_then(|v| v.trim().parse().ok()),
        reset_at: response
            .header("x-ratelimit-reset")
            .and_then(|v| v.trim().parse().ok()),
    }
}

/// Interprets a decoded GraphQL response body (`{"data": …, "errors": […]}`).
///
/// - No errors: returns `data`.
/// - `RATE_LIMITED` anywhere: [`Error::RateLimited`].
/// - Errors with usable partial data (any non-null top-level field): [`Error::GraphQl`] with
///   `data`, so callers such as the aliased poll can keep what resolved.
/// - Errors without usable data: classified by [`classify_graphql_errors`].
pub fn interpret_graphql_body(body: Value) -> Result<Value> {
    let errors = parse_graphql_errors(&body)?;
    let data = body.get("data").filter(|d| !d.is_null()).cloned();
    if errors.is_empty() {
        return data.ok_or_else(|| {
            Error::Malformed("GraphQL response has neither data nor errors".into())
        });
    }
    if let Some(e) = errors.iter().find(|e| e.is_kind("RATE_LIMITED")) {
        return Err(Error::RateLimited {
            message: e.message.clone(),
            retry_after_secs: None,
            reset_at: None,
        });
    }
    let usable = data
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|o| o.values().any(|v| !v.is_null()));
    if usable {
        return Err(Error::GraphQl { errors, data });
    }
    Err(classify_graphql_errors(errors, None))
}

/// Turns GraphQL errors into the most specific variant: all `NOT_FOUND` becomes
/// [`Error::NotFound`]; any `FORBIDDEN` / `INSUFFICIENT_SCOPES` becomes [`Error::Forbidden`];
/// anything else stays [`Error::GraphQl`].
pub fn classify_graphql_errors(errors: Vec<GraphQlError>, data: Option<Value>) -> Error {
    if let Some(e) = errors.iter().find(|e| e.is_kind("RATE_LIMITED")) {
        return Error::RateLimited {
            message: e.message.clone(),
            retry_after_secs: None,
            reset_at: None,
        };
    }
    if let Some(e) = errors
        .iter()
        .find(|e| e.is_kind("FORBIDDEN") || e.is_kind("INSUFFICIENT_SCOPES"))
    {
        return Error::Forbidden {
            message: e.message.clone(),
            accepted_permissions: None,
        };
    }
    if !errors.is_empty() && errors.iter().all(|e| e.is_kind("NOT_FOUND")) {
        return Error::NotFound {
            message: errors[0].message.clone(),
        };
    }
    Error::GraphQl { errors, data }
}

fn parse_graphql_errors(body: &Value) -> Result<Vec<GraphQlError>> {
    let Some(raw) = body.get("errors").filter(|e| !e.is_null()) else {
        return Ok(Vec::new());
    };
    let list = raw
        .as_array()
        .ok_or_else(|| Error::Malformed("GraphQL `errors` is not an array".into()))?;
    Ok(list
        .iter()
        .map(|e| GraphQlError {
            message: e
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown GraphQL error")
                .to_owned(),
            kind: e.get("type").and_then(Value::as_str).map(str::to_owned),
            path: e
                .get("path")
                .and_then(Value::as_array)
                .map(|p| {
                    p.iter()
                        .map(|s| {
                            s.as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| s.to_string())
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect())
}

pub(crate) fn snippet(text: &str) -> String {
    let trimmed = text.trim();
    match trimmed.char_indices().nth(200) {
        Some((i, _)) => format!("{}…", &trimmed[..i]),
        None => trimmed.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn resp(status: u16, headers: &[(&str, &str)], body: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: body.to_owned(),
        }
    }

    #[test]
    fn partial_data_is_kept_with_its_errors() {
        let body = json!({
            "data": {"a": {"number": 1}, "b": null},
            "errors": [{"type": "NOT_FOUND", "path": ["b"], "message": "gone"}]
        });
        match interpret_graphql_body(body) {
            Err(Error::GraphQl {
                errors,
                data: Some(data),
            }) => {
                assert_eq!(errors[0].path, vec!["b"]);
                assert_eq!(data["a"]["number"], 1);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn not_found_without_data_is_classified() {
        let body = json!({"data": {"repository": null}, "errors": [{"type": "NOT_FOUND", "message": "nope"}]});
        assert!(matches!(
            interpret_graphql_body(body),
            Err(Error::NotFound { .. })
        ));
    }

    #[test]
    fn secondary_rate_limit_uses_retry_after() {
        let r = resp(
            403,
            &[("Retry-After", "60")],
            r#"{"message":"You have exceeded a secondary rate limit."}"#,
        );
        assert!(matches!(
            interpret_response(&r, false),
            Err(Error::RateLimited {
                retry_after_secs: Some(60),
                ..
            })
        ));
    }

    #[test]
    fn rest_empty_body_is_null() {
        assert_eq!(
            interpret_response(&resp(204, &[], ""), false),
            Ok(Value::Null)
        );
    }
}
