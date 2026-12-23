//! On-demand local-LLM analysis of note transcripts via an OpenAI-compatible
//! chat-completions API (LM Studio by default, Ollama works too). The user's
//! analysis prompt is the system message and the note text is the user
//! message, so the prompt alone defines what "analysis" produces.

use std::time::Duration;

use serde::Serialize;
use serde_json::json;

use crate::ai_address::{self, Place};
use crate::error::CommandError;

/// Local models on modest hardware can take a while on long notes.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
/// Listing loaded models is instant when the server is up; fail fast when
/// it is not.
const MODELS_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisOutcome {
    pub analysis: String,
    pub model: String,
}

/// Health snapshot of the local LLM server for the Settings connection card.
/// `reachable: false` is a normal result (server not running), not a hard
/// error — `check_status` never returns `Err`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmStatus {
    pub reachable: bool,
    /// The address asked, without a user name, password or key in it.
    pub endpoint: String,
    pub models: Vec<String>,
    pub error: Option<String>,
}

/// The client for `endpoint`. A server on this PC is always asked directly:
/// the text must not leave the PC through a proxy meant for the internet.
/// For any other address the user's proxy settings stand.
fn client_for(endpoint: &str) -> Result<reqwest::blocking::Client, String> {
    let builder = reqwest::blocking::Client::builder()
        .user_agent(concat!("Scribe/", env!("CARGO_PKG_VERSION")))
        // Never follow redirects: a 307/308 would re-send the note or selection
        // text to whatever host the endpoint points at next.
        .redirect(reqwest::redirect::Policy::none());
    let builder = match ai_address::place(endpoint) {
        Place::Empty => return Err("No server endpoint is set.".to_string()),
        Place::Unusable => {
            return Err(
                "The server address is not one Scribe can use. It should look like http://127.0.0.1:1234/v1."
                    .to_string(),
            )
        }
        Place::ThisPc => builder.no_proxy(),
        Place::Elsewhere { .. } => builder,
    };
    builder
        .build()
        .map_err(|error| format!("Could not build the HTTP client. {}", error))
}

/// Probes the local LLM server with a short-timeout `GET {endpoint}/models`
/// and reports whether it is reachable plus the model ids it advertises.
/// Unreachable / bad-response cases come back as `reachable: false` with a
/// friendly `error`, never as `Err`.
pub fn check_status(endpoint: &str) -> LlmStatus {
    let endpoint = endpoint.trim().trim_end_matches('/');
    let shown = ai_address::without_secrets(endpoint);

    let unreachable = |error: String| LlmStatus {
        reachable: false,
        endpoint: shown.clone(),
        models: Vec::new(),
        error: Some(error),
    };

    let client = match client_for(endpoint) {
        Ok(client) => client,
        Err(error) => return unreachable(error),
    };

    let response = match client
        .get(format!("{}/models", endpoint))
        .timeout(MODELS_TIMEOUT)
        .send()
    {
        Ok(response) => response,
        Err(_) => {
            return unreachable(format!(
                "Could not reach a local LLM server at {}. Is it running?",
                shown
            ))
        }
    };

    let status = response.status();
    let text = match response.text() {
        Ok(text) => text,
        Err(error) => {
            return unreachable(format!(
                "Could not read the model list. {}",
                error.without_url()
            ))
        }
    };

    if !status.is_success() {
        return unreachable(format!("The server at {} returned HTTP {}.", shown, status));
    }

    let body: serde_json::Value = match serde_json::from_str(&text) {
        Ok(body) => body,
        Err(_) => {
            return unreachable(format!(
                "The server at {} did not return an OpenAI-compatible model list.",
                shown
            ))
        }
    };

    let models = body
        .get("data")
        .and_then(|data| data.as_array())
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.get("id").and_then(|id| id.as_str()))
                .map(ToOwned::to_owned)
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();

    LlmStatus {
        reachable: true,
        endpoint: shown,
        models,
        error: None,
    }
}

pub fn analyze_text(
    endpoint: &str,
    model: &str,
    prompt: &str,
    note_text: &str,
) -> Result<AnalysisOutcome, CommandError> {
    analyze_text_with_timeout(endpoint, model, prompt, note_text, REQUEST_TIMEOUT)
}

/// Like [`analyze_text`] but with a caller-chosen request timeout. The
/// dictation cleanup pass uses a short one so a slow/stuck local model never
/// stalls the user's output; notes analysis keeps the long default.
pub fn analyze_text_with_timeout(
    endpoint: &str,
    model: &str,
    prompt: &str,
    note_text: &str,
    timeout: Duration,
) -> Result<AnalysisOutcome, CommandError> {
    let endpoint = endpoint.trim().trim_end_matches('/');

    let client = client_for(endpoint).map_err(failure)?;

    let model = match model.trim() {
        "" => first_listed_model(&client, endpoint)?,
        explicit => explicit.to_string(),
    };

    let body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": prompt },
            { "role": "user", "content": note_text },
        ],
        "stream": false,
    });

    let response = client
        .post(format!("{}/chat/completions", endpoint))
        .timeout(timeout)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .map_err(|error| no_answer(endpoint, &error))?;

    let status = response.status();
    let text = response.text().map_err(|error| {
        failure(format!(
            "Could not read the LLM response. {}",
            error.without_url()
        ))
    })?;

    if !status.is_success() {
        return Err(failure(refusal(status, &text)));
    }

    let body: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| failure(format!("Could not parse the LLM response. {}", error)))?;

    let analysis = body
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(|content| content.as_str())
        .map(str::trim)
        .filter(|content| !content.is_empty())
        .ok_or_else(|| failure("The LLM response contained no analysis text."))?
        .to_string();

    // Prefer the model name the server reports (it resolves aliases).
    let model = body
        .get("model")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .unwrap_or(&model)
        .to_string();

    Ok(AnalysisOutcome { analysis, model })
}

/// The first model id reported by GET /models — on LM Studio that is the
/// loaded model, which makes an empty model setting "use whatever is loaded".
fn first_listed_model(
    client: &reqwest::blocking::Client,
    endpoint: &str,
) -> Result<String, CommandError> {
    let text = client
        .get(format!("{}/models", endpoint))
        .timeout(MODELS_TIMEOUT)
        .send()
        .map_err(|error| no_answer(endpoint, &error))?
        .text()
        .map_err(|error| {
            failure(format!(
                "Could not read the model list. {}",
                error.without_url()
            ))
        })?;

    let body: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| failure(format!("Could not parse the model list. {}", error)))?;

    body.get("data")
        .and_then(|data| data.get(0))
        .and_then(|entry| entry.get("id"))
        .and_then(|id| id.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            failure("The LLM server lists no models. Load a model (e.g. in LM Studio) first.")
        })
}

fn failure(message: impl Into<String>) -> CommandError {
    CommandError::new("note_analysis_failed", message)
}

fn no_answer(endpoint: &str, error: &reqwest::Error) -> CommandError {
    let shown = ai_address::without_secrets(endpoint);
    failure(if error.is_timeout() {
        format!("The local LLM server at {shown} did not answer in time.")
    } else {
        format!("Could not reach the local LLM server at {shown}. Is it running?")
    })
}

/// What to say when the server refused a request with `status`. Its answer
/// is never repeated: some servers quote what they were sent, and this
/// message reaches a notification. The causes a user can fix are
/// recognized and said in Scribe's own words.
fn refusal(status: reqwest::StatusCode, answer: &str) -> String {
    let answer = answer.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| answer.contains(word));
    let hint = if says(&["more system memory", "not enough memory", "out of memory"]) {
        " The model may need more memory than the server has free. Try a smaller model."
    } else if says(&[
        "model unloaded",
        "model was unloaded",
        "model has been unloaded",
    ]) {
        " The server may have unloaded the model. Load it there and try again."
    } else if says(&["no model"])
        || (says(&["model"]) && says(&["not found", "not loaded", "does not exist"]))
    {
        " Check that a model is loaded and that the Model field names one the server has."
    } else if says(&["context length", "context size", "context window"]) {
        " The text may be too long for the model."
    } else {
        ""
    };
    format!("The LLM server returned HTTP {status}.{hint}")
}

/// A server address nobody answers, for the tests here and in
/// `selection_transform`.
#[cfg(test)]
pub(crate) mod test_unreachable {
    use std::net::{TcpListener, TcpStream};

    /// A port that refuses connections for as long as this lives. It is the
    /// near end of an open connection: nothing listens on it, and the system
    /// hands it to no other test. A fixed port like 9 can be dropped silently
    /// instead of refused (WSL does), and then a test waits out the request's
    /// whole time limit.
    pub(crate) struct Unreachable {
        near_end: TcpStream,
        _far_end: TcpListener,
    }

    impl Unreachable {
        pub(crate) fn new() -> Self {
            let far_end = TcpListener::bind("127.0.0.1:0").unwrap();
            let near_end = TcpStream::connect(far_end.local_addr().unwrap()).unwrap();
            Self {
                near_end,
                _far_end: far_end,
            }
        }

        pub(crate) fn endpoint(&self) -> String {
            format!("http://{}/v1", self.near_end.local_addr().unwrap())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_unreachable::Unreachable;
    use super::*;
    use crate::test_http::{behind_a_proxy, run_behind, Server};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// One-shot OpenAI-compatible mock: answers `responses` connections in
    /// order, capturing each request's first line + body.
    fn mock_server(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());

        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0_u8; 65536];
                let mut request = Vec::new();
                // Read until the headers are complete, then the body per
                // Content-Length (requests here are small and unchunked).
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some(headers_end) = text.find("\r\n\r\n") {
                        let content_length = text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if request.len() >= headers_end + 4 + content_length {
                            break;
                        }
                    }
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let payload = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(),
                    response
                );
                stream.write_all(payload.as_bytes()).unwrap();
            }
            requests
        });

        (endpoint, handle)
    }

    fn completion_response(content: &str, model: &str) -> String {
        serde_json::json!({
            "model": model,
            "choices": [{ "message": { "role": "assistant", "content": content } }],
        })
        .to_string()
    }

    #[test]
    fn explicit_model_round_trips_prompt_and_note() {
        let (endpoint, handle) = mock_server(vec![completion_response(
            " Summary.\n- Do the thing ",
            "qwen2.5-7b-instruct",
        )]);

        let outcome = analyze_text(
            &format!("{}/", endpoint), // trailing slash must be tolerated
            "my-model",
            "Summarize.",
            "note text here",
        )
        .unwrap();

        assert_eq!(outcome.analysis, "Summary.\n- Do the thing");
        // The server-reported model wins over the requested one.
        assert_eq!(outcome.model, "qwen2.5-7b-instruct");

        let requests = handle.join().unwrap();
        assert!(requests[0].starts_with("POST /v1/chat/completions"));
        assert!(requests[0].contains("\"my-model\""));
        assert!(requests[0].contains("Summarize."));
        assert!(requests[0].contains("note text here"));
    }

    #[test]
    fn empty_model_uses_first_listed_model() {
        let models = serde_json::json!({
            "data": [{ "id": "loaded-model" }, { "id": "other" }],
        })
        .to_string();
        let (endpoint, handle) =
            mock_server(vec![models, completion_response("ok", "loaded-model")]);

        let outcome = analyze_text(&endpoint, "  ", "p", "n").unwrap();
        assert_eq!(outcome.model, "loaded-model");

        let requests = handle.join().unwrap();
        assert!(requests[0].starts_with("GET /v1/models"));
        assert!(requests[1].contains("\"loaded-model\""));
    }

    #[test]
    fn empty_model_list_is_a_clear_error() {
        let (endpoint, handle) = mock_server(vec![serde_json::json!({ "data": [] }).to_string()]);

        let error = analyze_text(&endpoint, "", "p", "n").unwrap_err();
        assert!(error.to_string().contains("lists no models"));
        handle.join().unwrap();
    }

    #[test]
    fn blank_completion_content_is_an_error() {
        let (endpoint, handle) = mock_server(vec![completion_response("   ", "m")]);

        let error = analyze_text(&endpoint, "m", "p", "n").unwrap_err();
        assert!(error.to_string().contains("no analysis text"));
        handle.join().unwrap();
    }

    #[test]
    fn unreachable_server_mentions_the_endpoint() {
        let server = Unreachable::new();
        let endpoint = server.endpoint();
        let error = analyze_text(&endpoint, "m", "p", "n").unwrap_err();
        assert!(
            error.to_string().contains(&format!(
                "Could not reach the local LLM server at {endpoint}."
            )),
            "{error}"
        );
    }

    #[test]
    fn check_status_lists_models_when_reachable() {
        let models = serde_json::json!({
            "data": [{ "id": "loaded-model" }, { "id": "other" }],
        })
        .to_string();
        let (endpoint, handle) = mock_server(vec![models]);

        // Trailing slash must be tolerated like analyze_text does.
        let status = check_status(&format!("{}/", endpoint));
        assert!(status.reachable);
        assert!(status.error.is_none());
        assert_eq!(status.models, vec!["loaded-model", "other"]);
        // The endpoint is normalized (no trailing slash).
        assert_eq!(status.endpoint, endpoint);

        let requests = handle.join().unwrap();
        assert!(requests[0].starts_with("GET /v1/models"));
    }

    #[test]
    fn check_status_reachable_with_empty_model_list() {
        let (endpoint, handle) = mock_server(vec![serde_json::json!({ "data": [] }).to_string()]);

        let status = check_status(&endpoint);
        assert!(status.reachable);
        assert!(status.models.is_empty());
        assert!(status.error.is_none());
        handle.join().unwrap();
    }

    #[test]
    fn check_status_unreachable_is_not_an_error() {
        let server = Unreachable::new();
        let endpoint = server.endpoint();
        let status = check_status(&endpoint);
        assert!(!status.reachable);
        assert!(status.models.is_empty());
        assert_eq!(status.endpoint, endpoint);
        assert!(status.error.as_deref().unwrap().contains(&endpoint));
    }

    #[test]
    fn check_status_empty_endpoint_is_unreachable() {
        let status = check_status("   ");
        assert!(!status.reachable);
        assert!(status.error.is_some());
        assert!(status.endpoint.is_empty());
    }

    /// A server that answers each of `count` requests with a 307 to another
    /// listener, and that listener, which no request should reach.
    fn redirecting_to_a_listener(
        count: usize,
    ) -> (String, std::thread::JoinHandle<()>, TcpListener) {
        let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let location = format!(
            "http://{}/v1/chat/completions",
            elsewhere.local_addr().unwrap()
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            for _ in 0..count {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0_u8; 65536];
                let _ = stream.read(&mut buffer).unwrap();
                let payload = format!(
                    "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(payload.as_bytes()).unwrap();
            }
        });
        (endpoint, handle, elsewhere)
    }

    /// A followed redirect would have connected before the call returned.
    fn nobody_arrived(listener: &TcpListener) -> bool {
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    }

    #[test]
    fn a_redirect_never_carries_the_text_elsewhere() {
        // The request that carries the note or selection, with a model set.
        let (endpoint, handle, elsewhere) = redirecting_to_a_listener(1);
        let error = analyze_text(&endpoint, "m", "p", "secret note").unwrap_err();
        handle.join().unwrap();
        assert!(error.to_string().contains("HTTP 307"), "{error}");
        assert!(nobody_arrived(&elsewhere), "the redirect was followed");
    }

    #[test]
    fn a_redirect_from_the_model_list_is_not_followed() {
        // With the Model field empty, the model list is asked for first.
        let (endpoint, handle, elsewhere) = redirecting_to_a_listener(1);
        assert!(analyze_text(&endpoint, "", "p", "secret note").is_err());
        handle.join().unwrap();
        assert!(nobody_arrived(&elsewhere), "the redirect was followed");

        // Test connection's probe.
        let (endpoint, handle, elsewhere) = redirecting_to_a_listener(1);
        let status = check_status(&endpoint);
        handle.join().unwrap();
        assert!(!status.reachable);
        assert!(
            status.error.as_deref().unwrap().contains("307"),
            "{status:?}"
        );
        assert!(nobody_arrived(&elsewhere), "the redirect was followed");
    }

    /// What a model server answers both requests with.
    fn listed_and_answered(content: &str) -> String {
        serde_json::json!({
            "data": [{ "id": "m" }],
            "model": "m",
            "choices": [{ "message": { "content": content } }],
        })
        .to_string()
    }

    /// With a proxy set for everything, text for a server on this PC goes
    /// straight there, however the address is written, and text for a server
    /// elsewhere still goes through the proxy the user set.
    #[test]
    fn text_for_a_server_on_this_pc_never_goes_to_a_proxy() {
        if !behind_a_proxy() {
            let proxy = Server::start("200 OK", |_| listed_and_answered("from the proxy"));
            run_behind(
                &proxy,
                "note_analysis::tests::text_for_a_server_on_this_pc_never_goes_to_a_proxy",
            );
            let seen = proxy.seen();
            assert_eq!(seen.len(), 2, "{seen:?}");
            assert!(seen[0].starts_with("GET http://ai.example.test/v1/models "));
            assert!(seen[1].starts_with("POST http://ai.example.test/v1/chat/completions "));
            return;
        }

        let here = Server::start("200 OK", |_| listed_and_answered("from this PC"));
        let port = here.addr.port();
        for host in [
            "127.0.0.1",
            "localhost",
            "LocalHost",
            "localhost.",
            "127.1",
            "0x7f.0.0.1",
            "2130706433",
            "me:secret@127.0.0.1",
            "/127.0.0.1",
            "\\localhost",
        ] {
            let endpoint = format!("http://{host}:{port}/v1");
            assert!(check_status(&endpoint).reachable, "{endpoint}");
            let outcome = analyze_text(&endpoint, "m", "p", "a made-up note").unwrap();
            assert_eq!(outcome.analysis, "from this PC", "{endpoint}");
        }
        if let Ok(here) = Server::on("[::1]:0", "200 OK", |_| listed_and_answered("from this PC")) {
            let endpoint = format!("http://[::1]:{}/v1", here.addr.port());
            let outcome = analyze_text(&endpoint, "", "p", "a made-up note").unwrap();
            assert_eq!(outcome.analysis, "from this PC");
            assert!(check_status(&endpoint).reachable);
        }

        let elsewhere = "http://ai.example.test/v1";
        assert!(check_status(elsewhere).reachable);
        let outcome = analyze_text(elsewhere, "m", "p", "a made-up note").unwrap();
        assert_eq!(outcome.analysis, "from the proxy");
    }

    /// Some servers repeat what they refused. None of it is in the error,
    /// which reaches the log and a notification.
    #[test]
    fn a_refusal_that_repeats_the_text_does_not_carry_it() {
        for status in ["400 Bad Request", "422 Unprocessable Entity", "500 Oops"] {
            let server = Server::start(status, |request| {
                serde_json::json!({ "error": { "message": request } }).to_string()
            });
            let endpoint = format!("http://{}/v1", server.addr);
            let error = analyze_text(&endpoint, "m", "p", "my private words").unwrap_err();
            assert!(server.seen()[0].contains("my private words"));
            assert!(!error.message.contains("private"), "{error}");
            assert!(error.message.contains(&status[..3]), "{error}");
        }
    }

    /// "Load a model first" is worth saying, in Scribe's own words.
    #[test]
    fn a_cause_the_user_can_fix_is_said_in_scribes_words() {
        for (body, said) in [
            (
                r#"{"error":{"message":"No models loaded. Please load a model. my private words"}}"#,
                "Check that a model is loaded",
            ),
            (
                r#"{"error":"model \"my private words\" not found, try pulling it first"}"#,
                "Check that a model is loaded",
            ),
            (
                r#"{"error":{"message":"The model `my private words` does not exist"}}"#,
                "Check that a model is loaded",
            ),
            (
                r#"{"error":"Model unloaded. my private words"}"#,
                "may have unloaded the model",
            ),
            (
                r#"{"error":"model requires more system memory (9.1 GiB) than is available. my private words"}"#,
                "Try a smaller model",
            ),
            (
                r#"{"error":"exceeds the context length. my private words"}"#,
                "too long for the model",
            ),
        ] {
            let server = Server::start("404 Not Found", |_| body.to_string());
            let endpoint = format!("http://{}/v1", server.addr);
            let error = analyze_text(&endpoint, "m", "p", "n").unwrap_err();
            assert!(error.message.contains(said), "{error}");
            assert!(!error.message.contains("private"), "{error}");
        }
    }

    /// A user name, password or key in the address stays out of every
    /// message, whether the address can be used or not.
    #[test]
    fn a_password_in_the_address_is_in_no_message() {
        let nobody = Unreachable::new();
        let host = nobody
            .endpoint()
            .trim_start_matches("http://")
            .trim_end_matches("/v1")
            .to_string();
        let refusing = Server::start("500 Oops", |_| String::new());
        let nonsense = Server::start("200 OK", |_| "nonsense".into());
        for host in [
            host,
            refusing.addr.to_string(),
            nonsense.addr.to_string(),
            "bad host".to_string(),
        ] {
            for endpoint in [
                format!("http://dana:hunter2@{host}/v1"),
                format!("http://dana:hun/ter2@{host}/v1"),
                format!("http://{host}/v1?key=hunter2"),
            ] {
                let status = check_status(&endpoint);
                let said = format!(
                    "{status:?} {:?} {:?}",
                    analyze_text(&endpoint, "m", "p", "n"),
                    analyze_text(&endpoint, "", "p", "n"),
                );
                assert!(!status.reachable, "{endpoint}");
                for secret in ["dana", "hunter2", "ter2"] {
                    assert!(!said.contains(secret), "{endpoint}: {said}");
                }
            }
        }
    }
}
