//! The MCP side: lists the four tools and passes each call on to Scribe.

use std::sync::Arc;

use rmcp::handler::server::common::reject_cursor;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler};
use scribe_assistant_wire::{
    protocol_of, to_line, tool_definitions, Call, Request, Response, ToolError, INSTRUCTIONS,
    MAX_REQUEST_BYTES, PROTOCOL,
};
use serde_json::Value;

use crate::pipe::Pipe;

/// Serves every protocol version the SDK knows, with or without the
/// `initialize` handshake.
pub struct Server<P> {
    scribe: Arc<Scribe<P>>,
    tools: Vec<Tool>,
}

/// Scribe, as this program reaches it.
pub struct Scribe<P> {
    key: Option<String>,
    pipe: P,
}

impl<P: Pipe> Server<P> {
    pub fn new(key: Option<String>, pipe: P) -> Self {
        let tools = serde_json::to_value(tool_definitions())
            .and_then(serde_json::from_value)
            .expect("the definitions use MCP's field names");
        Self {
            scribe: Arc::new(Scribe {
                key: key.filter(|key| !key.trim().is_empty()),
                pipe,
            }),
            tools,
        }
    }

    pub fn scribe(&self) -> Arc<Scribe<P>> {
        self.scribe.clone()
    }
}

impl<P: Pipe> Scribe<P> {
    /// Sends one call and returns what Scribe answered.
    pub async fn call(&self, call: Call) -> Result<Value, ToolError> {
        let key = self.key.clone().ok_or_else(ToolError::no_key)?;
        let request = to_line(&Request {
            protocol: PROTOCOL,
            key,
            call,
        })
        .map_err(|_| ToolError::failed())?;
        if request.len() > MAX_REQUEST_BYTES {
            return Err(ToolError::bad_input(
                "arguments",
                "too long, the limit is 256 KB in all",
            ));
        }

        let answer = self.pipe.exchange(request).await?;
        match protocol_of(&answer) {
            Some(PROTOCOL) => {}
            Some(_) => return Err(ToolError::version()),
            None => return Err(ToolError::failed()),
        }
        serde_json::from_slice::<Response>(&answer)
            .map_err(|_| ToolError::failed())?
            .result
    }
}

impl<P: Pipe> ServerHandler for Server<P> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("scribe", env!("CARGO_PKG_VERSION")).with_title("Scribe"),
            )
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        reject_cursor(request.as_ref())?;
        Ok(ListToolsResult::with_all_items(self.tools.clone()))
    }

    /// Every failure the assistant can do something about is a tool result
    /// marked as an error, because clients show those to the model. Only an
    /// unknown tool is a protocol error.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if !self.tools.iter().any(|tool| tool.name == request.name) {
            return Err(ErrorData::invalid_params(
                format!("Unknown tool: {}", request.name),
                None,
            ));
        }
        let call = Call::Tool {
            name: request.name.into_owned(),
            arguments: Value::Object(request.arguments.unwrap_or_default()),
        };
        let result = tokio::select! {
            biased;
            // Dropping the call closes its connection, which tells Scribe to
            // stop. The SDK sends no answer to a cancelled request, so
            // nobody sees this error.
            () = context.ct.cancelled() => {
                return Err(ErrorData::internal_error("cancelled", None));
            }
            result = self.scribe.call(call) => result,
        };
        Ok(match result {
            Ok(answer) => CallToolResult::success(vec![ContentBlock::text(answer.to_string())]),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error.message)]),
        }
        .into())
    }
}

/// The real binary is tested in `tests/`. Here a fake stands in for Scribe on
/// every system, and the same JSON-RPC goes through memory.
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rmcp::ServiceExt;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
    use tokio::sync::mpsc;

    use super::*;

    /// What the fake does with each request.
    enum Fake {
        Answers(Value),
        Fails(ToolError),
        /// Never answers, like a call that is still running.
        Waits,
    }

    /// What the fake saw.
    #[derive(Debug, PartialEq)]
    enum Seen {
        Request(Value),
        Closed,
    }

    struct FakePipe {
        fake: Fake,
        seen: mpsc::UnboundedSender<Seen>,
    }

    /// Reports the end of an exchange, however it ends.
    struct Connection(mpsc::UnboundedSender<Seen>);

    impl Drop for Connection {
        fn drop(&mut self) {
            let _ = self.0.send(Seen::Closed);
        }
    }

    impl Pipe for FakePipe {
        async fn exchange(&self, request: Vec<u8>) -> Result<Vec<u8>, ToolError> {
            let _connection = Connection(self.seen.clone());
            let request = serde_json::from_slice(&request).unwrap();
            self.seen.send(Seen::Request(request)).unwrap();
            match &self.fake {
                Fake::Answers(answer) => Ok(to_line(answer).unwrap()),
                Fake::Fails(error) => Err(error.clone()),
                Fake::Waits => std::future::pending().await,
            }
        }
    }

    /// An assistant connected to a server with a fake Scribe.
    struct Client {
        to: WriteHalf<DuplexStream>,
        from: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
        seen: mpsc::UnboundedReceiver<Seen>,
    }

    impl Client {
        fn start(key: Option<&str>, fake: Fake) -> Self {
            let (seen_by, seen) = mpsc::unbounded_channel();
            let pipe = FakePipe {
                fake,
                seen: seen_by,
            };
            let server = Server::new(key.map(Into::into), pipe);
            let (ours, theirs) = tokio::io::duplex(4 * MAX_REQUEST_BYTES);
            tokio::spawn(async move {
                let running = server.serve(theirs).await.unwrap();
                running.waiting().await.unwrap();
            });
            let (from, to) = tokio::io::split(ours);
            Self {
                to,
                from: BufReader::new(from).lines(),
                seen,
            }
        }

        async fn send(&mut self, message: Value) {
            self.to
                .write_all(&to_line(&message).unwrap())
                .await
                .unwrap();
        }

        async fn receive(&mut self) -> Value {
            let line = self.from.next_line().await.unwrap().unwrap();
            serde_json::from_str(&line).unwrap()
        }

        /// The next thing the fake saw.
        async fn seen(&mut self) -> Seen {
            tokio::time::timeout(Duration::from_secs(20), self.seen.recv())
                .await
                .expect("nothing reached Scribe")
                .unwrap()
        }

        async fn call(&mut self, id: u32, tool: &str, arguments: Value) {
            self.send(
                json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                    "name": tool, "arguments": arguments, "_meta": meta(),
                }}),
            )
            .await;
        }
    }

    /// What every request of the 2026-07-28 protocol carries.
    fn meta() -> Value {
        json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
            "io.modelcontextprotocol/clientCapabilities": {},
        })
    }

    fn error_text(answer: &Value) -> &str {
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        answer["result"]["content"][0]["text"].as_str().unwrap()
    }

    #[tokio::test]
    async fn a_call_reaches_scribe_and_its_answer_comes_back_as_one_text() {
        let found = json!({"about": "a", "text": "Push the \"nate bulds\" site.\n"});
        let mut client = Client::start(
            Some("scribe_k"),
            Fake::Answers(json!({"protocol": PROTOCOL, "result": {"Ok": found}})),
        );
        client
            .call(7, "search_transcripts", json!({"words": "site"}))
            .await;

        assert_eq!(
            client.seen().await,
            Seen::Request(json!({"protocol": 1, "key": "scribe_k", "call": {"tool": {
                "name": "search_transcripts", "arguments": {"words": "site"}}}}))
        );
        let answer = client.receive().await;
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["result"]["isError"], false);
        assert_eq!(answer["result"].get("structuredContent"), None);
        let content = answer["result"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        let text = content[0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), found);
    }

    #[tokio::test]
    async fn a_call_without_arguments_sends_an_empty_object() {
        let mut client = Client::start(Some("scribe_k"), Fake::Fails(ToolError::busy()));
        client
            .send(
                json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                "name": "search_transcripts", "_meta": meta()}}),
            )
            .await;
        let Seen::Request(request) = client.seen().await else {
            panic!("no request");
        };
        assert_eq!(request["call"]["tool"]["arguments"], json!({}));
        assert_eq!(
            error_text(&client.receive().await),
            ToolError::busy().message
        );
    }

    /// The pipe's own failures and Scribe's refusals both end up as text the
    /// model reads.
    #[tokio::test]
    async fn failures_are_tool_results_with_the_designs_texts() {
        let refused = ToolError::not_found(&["5f0c"]);
        for (fake, text) in [
            (
                Fake::Fails(ToolError::not_running()),
                ToolError::not_running().message,
            ),
            (
                Fake::Fails(ToolError::wrong_owner()),
                ToolError::wrong_owner().message,
            ),
            (
                Fake::Answers(json!({"protocol": PROTOCOL, "result": {"Err": refused}})),
                refused.message.clone(),
            ),
            // A newer Scribe, whose answer may look different.
            (
                Fake::Answers(json!({"protocol": PROTOCOL + 1, "answer": 1})),
                ToolError::version().message,
            ),
            (
                Fake::Answers(json!({"protocol": PROTOCOL, "answer": 1})),
                ToolError::failed().message,
            ),
            (Fake::Answers(json!("hi")), ToolError::failed().message),
        ] {
            let mut client = Client::start(Some("scribe_k"), fake);
            client.call(1, "get_scribe_info", json!({})).await;
            assert_eq!(error_text(&client.receive().await), text);
        }
    }

    #[tokio::test]
    async fn without_a_key_nothing_is_sent() {
        for key in [None, Some(""), Some("  ")] {
            let mut client = Client::start(key, Fake::Waits);
            client.call(1, "search_transcripts", json!({})).await;
            assert_eq!(
                error_text(&client.receive().await),
                ToolError::no_key().message
            );
            assert!(client.seen.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn a_request_over_the_limit_is_not_sent() {
        let mut client = Client::start(Some("scribe_k"), Fake::Waits);
        let text = "x".repeat(MAX_REQUEST_BYTES);
        client.call(1, "save_note", json!({"text": text})).await;
        assert_eq!(
            error_text(&client.receive().await),
            "arguments: too long, the limit is 256 KB in all."
        );
        assert!(client.seen.try_recv().is_err());
    }

    #[tokio::test]
    async fn an_unknown_tool_is_a_protocol_error() {
        let mut client = Client::start(Some("scribe_k"), Fake::Waits);
        client.call(1, "delete_note", json!({})).await;
        let answer = client.receive().await;
        assert_eq!(answer["error"]["code"], -32602, "{answer}");
        assert!(client.seen.try_recv().is_err());
    }

    /// The connection to Scribe closes, the cancelled call stays unanswered,
    /// and the next one works.
    #[tokio::test]
    async fn cancelling_a_call_closes_its_connection_and_stays_silent() {
        let mut client = Client::start(Some("scribe_k"), Fake::Waits);
        client.call(1, "search_transcripts", json!({})).await;
        assert!(matches!(client.seen().await, Seen::Request(_)));

        client
            .send(
                json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                          "params": {"requestId": 1, "reason": "stopped"}}),
            )
            .await;
        assert_eq!(client.seen().await, Seen::Closed);

        client
            .send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list",
                         "params": {"_meta": meta()}}))
            .await;
        // The first thing that comes back is the second request's answer.
        assert_eq!(client.receive().await["id"], 2);
    }
}
