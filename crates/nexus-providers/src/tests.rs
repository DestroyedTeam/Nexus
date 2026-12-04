//! Comprehensive deterministic unit & local `axum` SSE integration tests for `nexus-providers`.

use crate::*;
use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::Response,
    routing::post,
};
use bytes::Bytes;
use futures_util::StreamExt;
use nexus_types::{ModelRole, ProjectId, SessionId};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio::sync::Barrier;
use zeroize::Zeroizing;

async fn spawn_axum_server(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback ephemeral port");
    let addr = listener.local_addr().expect("local_addr");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base_url, handle)
}

fn chunked_sse_response(chunks: Vec<Vec<u8>>) -> Response {
    let stream = tokio_stream::iter(
        chunks
            .into_iter()
            .map(|c| Ok::<Bytes, std::convert::Infallible>(Bytes::from(c))),
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from_stream(stream))
        .unwrap()
}

/// Splits an SSE string at arbitrary prime-step byte boundaries (including inside multi-byte UTF-8
/// characters) to exercise `SseParser` incremental frame reassembly over real TCP/HTTP streams.
fn split_arbitrary_packets(sse_text: &str, step: usize) -> Vec<Vec<u8>> {
    sse_text
        .as_bytes()
        .chunks(step.max(1))
        .map(|s| s.to_vec())
        .collect()
}

async fn collect_stream(mut stream: ProviderStream) -> (CanonicalMessageIR, TokenUsage, Option<FinishReason>) {
    let mut acc = StreamAccumulator::new();
    while let Some(item) = stream.next().await {
        let chunk = item.expect("stream chunk ok");
        acc.push(chunk);
    }
    acc.finish()
}

// ============================================================================
// 1. Track A SSE Streaming Roundtrips over Local `axum` Servers
//    (OpenAI Responses, OpenAI Chat, Anthropic Messages, Google Gemini)
// ============================================================================

#[tokio::test]
async fn track_a_openai_responses_and_chat_sse_roundtrip_over_axum() {
    #[derive(Clone, Default)]
    struct CaptureState {
        responses_bodies: Arc<Mutex<Vec<Value>>>,
        responses_auth: Arc<Mutex<Vec<String>>>,
        chat_bodies: Arc<Mutex<Vec<Value>>>,
    }

    let state = CaptureState::default();

    let app = Router::new()
        .route(
            "/v1/responses",
            post({
                async fn handler(
                    State(st): State<CaptureState>,
                    headers: HeaderMap,
                    axum::Json(body): axum::Json<Value>,
                ) -> Response {
                    if let Some(auth) = headers.get(header::AUTHORIZATION) {
                        st.responses_auth
                            .lock()
                            .push(auth.to_str().unwrap_or_default().to_string());
                    }
                    st.responses_bodies.lock().push(body);

                    let sse = concat!(
                        "event: response.created\r\n",
                        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_01\",\"model\":\"gpt-5\"}}\r\n\r\n",
                        "event: response.output_item.added\r\n",
                        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"reasoning\",\"id\":\"rs_1\",\"encrypted_content\":\"enc_blob_xyz\"}}\r\n\r\n",
                        "event: response.reasoning_summary_text.delta\r\n",
                        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"output_index\":0,\"delta\":\"先分析架构 🚀\"}\r\n\r\n",
                        "event: response.output_text.delta\r\n",
                        "data: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"Done: \"}\r\n\r\n",
                        "event: response.output_text.delta\r\n",
                        "data: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"干净实现\"}\r\n\r\n",
                        "event: response.output_item.added\r\n",
                        "data: {\"type\":\"response.output_item.added\",\"output_index\":2,\"item\":{\"type\":\"function_call\",\"call_id\":\"call_oa_1\",\"name\":\"run_check\"}}\r\n\r\n",
                        "event: response.function_call_arguments.delta\r\n",
                        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":2,\"delta\":\"{\\\"fast\\\":\"}\r\n\r\n",
                        "event: response.function_call_arguments.delta\r\n",
                        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":2,\"delta\":\"true}\"}\r\n\r\n",
                        "event: response.completed\r\n",
                        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":320,\"output_tokens\":95,\"input_tokens_details\":{\"cached_tokens\":256},\"output_tokens_details\":{\"reasoning_tokens\":40}}}}\r\n\r\n",
                    );
                    chunked_sse_response(split_arbitrary_packets(sse, 13))
                }
                handler
            }),
        )
        .route(
            "/v1/chat/completions",
            post({
                async fn handler(
                    State(st): State<CaptureState>,
                    axum::Json(body): axum::Json<Value>,
                ) -> Response {
                    st.chat_bodies.lock().push(body);
                    let sse = concat!(
                        "data: {\"id\":\"chatcmpl_1\",\"model\":\"kimi-k2\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"思考步骤一\"}}]}\n\n",
                        "data: {\"id\":\"chatcmpl_1\",\"model\":\"kimi-k2\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"结果确认\"}}]}\n\n",
                        "data: {\"id\":\"chatcmpl_1\",\"model\":\"kimi-k2\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":25,\"prompt_tokens_details\":{\"cached_tokens\":64},\"completion_tokens_details\":{\"reasoning_tokens\":10}}}\n\n",
                        "data: [DONE]\n\n",
                    );
                    chunked_sse_response(split_arbitrary_packets(sse, 11))
                }
                handler
            }),
        )
        .with_state(state.clone());

    let (base_url, _srv) = spawn_axum_server(app).await;

    let secrets = Arc::new(InMemorySecretResolver::new());
    secrets.insert("cred_openai", "sk-test-openai-envelope");

    // 1A: OpenAI `/v1/responses`
    let responses_provider = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
        id: "oa-responses".into(),
        model_id: "gpt-5".into(),
        model_family: "openai-gpt".into(),
        base_url: base_url.clone(),
        wire_mode: OpenAiWireMode::Responses,
        vendor: OpenAiVendor::OpenAi,
        cred_id: Some("cred_openai".into()),
        secret_resolver: Some(secrets.clone()),
    })
    .unwrap();

    let mut req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![
            CanonicalMessageIR::system_text("Follow workspace boundaries."),
            CanonicalMessageIR::user_text("Verify module"),
        ],
    );
    req.reasoning_effort = Some("high".into());
    req.tools.push(CanonicalToolSpec {
        name: "run_check".into(),
        description: "Run check".into(),
        input_schema: json!({"type": "object", "properties": {"fast": {"type": "boolean"}}}),
        cache_control: None,
    });

    let stream = responses_provider.stream_completion(req.clone()).await.unwrap();
    let (assistant_msg, usage, finish) = collect_stream(stream).await;

    assert_eq!(state.responses_auth.lock().as_slice(), &["Bearer sk-test-openai-envelope"]);
    assert_eq!(finish, Some(FinishReason::ToolCalls));
    assert_eq!(usage.input_tokens, 320);
    assert_eq!(usage.output_tokens, 95);
    assert_eq!(usage.cache_read_tokens, 256);
    assert_eq!(usage.reasoning_tokens, 40);
    assert_eq!(assistant_msg.plain_text(), "Done: 干净实现");
    assert_eq!(assistant_msg.display_reasoning_blocks(), vec!["先分析架构 🚀"]);

    // Verify encrypted reasoning + function_call roundtrips back onto OpenAI Responses wire JSON
    let mut turn2 = req.clone();
    turn2.messages.push(assistant_msg);
    let wire_turn2 = responses_provider.build_wire_payload(&turn2);
    let input_arr = wire_turn2["input"].as_array().unwrap();
    assert!(input_arr.iter().any(|item| {
        item["type"] == "reasoning" && item["encrypted_content"] == "enc_blob_xyz"
    }));
    assert!(input_arr.iter().any(|item| {
        item["type"] == "function_call"
            && item["call_id"] == "call_oa_1"
            && item["arguments"] == "{\"fast\":true}"
    }));

    // 1B: OpenAI `/v1/chat/completions` (compatible vendor e.g. Kimi)
    let chat_provider = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
        id: "kimi-chat".into(),
        model_id: "kimi-k2".into(),
        model_family: OpenAiVendor::Kimi.default_family().into(),
        base_url,
        wire_mode: OpenAiWireMode::ChatCompletions,
        vendor: OpenAiVendor::Kimi,
        cred_id: Some("cred_openai".into()),
        secret_resolver: Some(secrets),
    })
    .unwrap();

    let chat_stream = chat_provider.stream_completion(req).await.unwrap();
    let (chat_msg, chat_usage, chat_finish) = collect_stream(chat_stream).await;
    assert_eq!(chat_finish, Some(FinishReason::Stop));
    assert_eq!(chat_msg.plain_text(), "结果确认");
    assert_eq!(chat_msg.display_reasoning_blocks(), vec!["思考步骤一"]);
    assert_eq!(chat_usage.cache_read_tokens, 64);
    assert_eq!(chat_usage.reasoning_tokens, 10);
}

#[tokio::test]
async fn track_a_anthropic_messages_thinking_signature_and_cache_control_roundtrip() {
    #[derive(Clone, Default)]
    struct AnthropicCapture {
        headers: Arc<Mutex<Vec<(String, String)>>>,
        bodies: Arc<Mutex<Vec<Value>>>,
    }

    let capture = AnthropicCapture::default();
    let app = Router::new()
        .route(
            "/v1/messages",
            post({
                async fn handler(
                    State(cap): State<AnthropicCapture>,
                    headers: HeaderMap,
                    axum::Json(body): axum::Json<Value>,
                ) -> Response {
                    let api_key = headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let version = headers
                        .get("anthropic-version")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    cap.headers.lock().push((api_key, version));
                    cap.bodies.lock().push(body);

                    let sse = concat!(
                        "event: message_start\n",
                        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_ant_01\",\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input_tokens\":140,\"output_tokens\":1,\"cache_read_input_tokens\":1024,\"cache_creation_input_tokens\":256}}}\n\n",
                        "event: content_block_start\n",
                        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
                        "event: content_block_delta\n",
                        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Inspecting vault invariants...\"}}\n\n",
                        "event: content_block_delta\n",
                        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_part_A_\"}}\n\n",
                        "event: content_block_delta\n",
                        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_part_B\"}}\n\n",
                        "event: content_block_start\n",
                        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"redacted_thinking\",\"data\":\"redacted_opaque_payload_99\"}}\n\n",
                        "event: content_block_start\n",
                        "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                        "event: content_block_delta\n",
                        "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"text_delta\",\"text\":\"Calling tool now.\"}}\n\n",
                        "event: content_block_start\n",
                        "data: {\"type\":\"content_block_start\",\"index\":3,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_01\",\"name\":\"read_vault\"}}\n\n",
                        "event: content_block_delta\n",
                        "data: {\"type\":\"content_block_delta\",\"index\":3,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"slot\\\":7}\"}}\n\n",
                        "event: message_delta\n",
                        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":88}}\n\n",
                        "event: message_stop\n",
                        "data: {\"type\":\"message_stop\"}\n\n",
                    );
                    chunked_sse_response(split_arbitrary_packets(sse, 17))
                }
                handler
            }),
        )
        .with_state(capture.clone());

    let (base_url, _srv) = spawn_axum_server(app).await;
    let secrets = Arc::new(InMemorySecretResolver::new());
    secrets.insert("cred_anthropic", "sk-ant-secret");

    let provider = AnthropicMessagesProvider::new(AnthropicMessagesConfig {
        id: "anthropic-primary".into(),
        model_id: "claude-sonnet-4-5".into(),
        model_family: "anthropic-claude".into(),
        base_url,
        cred_id: Some("cred_anthropic".into()),
        secret_resolver: Some(secrets),
        thinking_budget_tokens: Some(4096),
    })
    .unwrap();

    let mut req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![
            CanonicalMessageIR::new(
                CanonicalRole::System,
                vec![CanonicalContentPart::Text {
                    text: "System prompt cached".into(),
                    cache_control: Some(CacheControl::ephemeral()),
                }],
            ),
            CanonicalMessageIR::user_text("Read vault slot 7"),
        ],
    );
    req.tools.push(CanonicalToolSpec {
        name: "read_vault".into(),
        description: "Read vault".into(),
        input_schema: json!({"type": "object"}),
        cache_control: Some(CacheControl::ephemeral()),
    });

    let stream = provider.stream_completion(req.clone()).await.unwrap();
    let (assistant_ir, usage, finish) = collect_stream(stream).await;

    assert_eq!(
        capture.headers.lock()[0],
        ("sk-ant-secret".to_string(), "2023-06-01".to_string())
    );
    let first_body = capture.bodies.lock()[0].clone();
    assert_eq!(
        first_body["system"][0]["cache_control"],
        json!({"type": "ephemeral"})
    );
    assert_eq!(
        first_body["tools"][0]["cache_control"],
        json!({"type": "ephemeral"})
    );

    assert_eq!(finish, Some(FinishReason::ToolCalls));
    assert_eq!(usage.input_tokens, 140);
    assert_eq!(usage.output_tokens, 88);
    assert_eq!(usage.cache_read_tokens, 1024);
    assert_eq!(usage.cache_write_tokens, 256);

    // Roundtrip Turn 1's assistant_ir + ToolResult back into Turn 2 wire JSON and verify lossless signature & redacted_thinking
    let mut req_turn2 = req;
    req_turn2.messages.push(assistant_ir);
    req_turn2.messages.push(CanonicalMessageIR::new(
        CanonicalRole::Tool,
        vec![CanonicalContentPart::ToolResult {
            call_id: "toolu_01".into(),
            name: Some("read_vault".into()),
            content: "ok_slot_7".into(),
            is_error: false,
            cache_control: Some(CacheControl::ephemeral()),
        }],
    ));

    let turn2_wire = provider.build_wire_payload(&req_turn2);
    let assistant_wire_blocks = turn2_wire["messages"][1]["content"].as_array().unwrap();
    assert_eq!(
        assistant_wire_blocks[0],
        json!({
            "type": "thinking",
            "thinking": "Inspecting vault invariants...",
            "signature": "sig_part_A_sig_part_B"
        })
    );
    assert_eq!(
        assistant_wire_blocks[1],
        json!({
            "type": "redacted_thinking",
            "data": "redacted_opaque_payload_99"
        })
    );
    assert_eq!(
        assistant_wire_blocks[3],
        json!({
            "type": "tool_use",
            "id": "toolu_01",
            "name": "read_vault",
            "input": {"slot": 7}
        })
    );
}

#[tokio::test]
async fn track_a_gemini_sse_thought_signature_and_cached_tokens_roundtrip() {
    #[derive(Clone, Default)]
    struct GeminiCapture {
        api_keys: Arc<Mutex<Vec<String>>>,
        bodies: Arc<Mutex<Vec<Value>>>,
    }

    let capture = GeminiCapture::default();
    let app = Router::new()
        .route(
            "/v1beta/models/gemini-2.5-pro:streamGenerateContent",
            post({
                async fn handler(
                    State(cap): State<GeminiCapture>,
                    headers: HeaderMap,
                    axum::Json(body): axum::Json<Value>,
                ) -> Response {
                    let key = headers
                        .get("x-goog-api-key")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    cap.api_keys.lock().push(key);
                    cap.bodies.lock().push(body);

                    let sse = concat!(
                        "data: {\"responseId\":\"gem_1\",\"modelVersion\":\"gemini-2.5-pro\",\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Gemini internal thought\",\"thought\":true,\"thoughtSignature\":\"gem_sig_42\"}]}}]}\r\n\r\n",
                        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Final Gemini response.\"},{\"functionCall\":{\"name\":\"lookup_doc\",\"args\":{\"topic\":\"sse\"}}}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":500,\"candidatesTokenCount\":60,\"cachedContentTokenCount\":350,\"thoughtsTokenCount\":22}}\r\n\r\n",
                    );
                    chunked_sse_response(split_arbitrary_packets(sse, 19))
                }
                handler
            }),
        )
        .with_state(capture.clone());

    let (base_url, _srv) = spawn_axum_server(app).await;
    let secrets = Arc::new(InMemorySecretResolver::new());
    secrets.insert("cred_gemini", "AIza-mock-gemini-key");

    let provider = GeminiProvider::new(GeminiConfig {
        id: "gemini-pro".into(),
        model_id: "gemini-2.5-pro".into(),
        model_family: "google-gemini".into(),
        base_url,
        cred_id: Some("cred_gemini".into()),
        secret_resolver: Some(secrets),
    })
    .unwrap();

    let mut req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![
            CanonicalMessageIR::system_text("Be concise."),
            CanonicalMessageIR::user_text("Explain SSE framing"),
        ],
    );
    req.tools.push(CanonicalToolSpec {
        name: "lookup_doc".into(),
        description: "Lookup doc".into(),
        input_schema: json!({"type": "object"}),
        cache_control: None,
    });

    let stream = provider.stream_completion(req.clone()).await.unwrap();
    let (assistant_ir, usage, finish) = collect_stream(stream).await;

    assert_eq!(capture.api_keys.lock().as_slice(), &["AIza-mock-gemini-key"]);
    let sent_body = capture.bodies.lock()[0].clone();
    assert_eq!(sent_body["systemInstruction"]["parts"][0]["text"], "Be concise.");
    assert_eq!(
        sent_body["tools"][0]["functionDeclarations"][0]["name"],
        "lookup_doc"
    );

    assert_eq!(finish, Some(FinishReason::ToolCalls));
    assert_eq!(usage.input_tokens, 500);
    assert_eq!(usage.output_tokens, 60);
    assert_eq!(usage.cache_read_tokens, 350);
    assert_eq!(usage.reasoning_tokens, 22);
    assert_eq!(
        assistant_ir.display_reasoning_blocks(),
        vec!["Gemini internal thought"]
    );
    assert_eq!(assistant_ir.plain_text(), "Final Gemini response.");

    // Roundtrip back to Gemini wire format preserves `thought: true` and `thoughtSignature`
    let mut turn2 = req;
    turn2.messages.push(assistant_ir);
    let wire2 = provider.build_wire_payload(&turn2);
    let model_parts = wire2["contents"][1]["parts"].as_array().unwrap();
    assert_eq!(
        model_parts[0],
        json!({
            "text": "Gemini internal thought",
            "thought": true,
            "thoughtSignature": "gem_sig_42"
        })
    );
}

// ============================================================================
// 2. DeepSeek Cross-Turn `reasoning_content` Stripping vs Session Memory Preservation
// ============================================================================

#[tokio::test]
async fn deepseek_strips_historical_reasoning_on_wire_while_preserving_session_ir() {
    let captured_wire: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let captured_clone = Arc::clone(&captured_wire);

    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |axum::Json(body): axum::Json<Value>| {
            let cap = Arc::clone(&captured_clone);
            async move {
                *cap.lock() = Some(body);
                let sse = concat!(
                    "data: {\"id\":\"ds_2\",\"model\":\"deepseek-reasoner\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"Turn 2 final thought\",\"content\":\"Turn 2 final answer\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":90,\"completion_tokens\":30,\"prompt_cache_hit_tokens\":50}}\n\n",
                    "data: [DONE]\n\n"
                );
                chunked_sse_response(vec![sse.as_bytes().to_vec()])
            }
        }),
    );

    let (base_url, _srv) = spawn_axum_server(app).await;

    let ds_provider = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
        id: "ds-reasoner".into(),
        model_id: "deepseek-reasoner".into(),
        model_family: "deepseek".into(),
        base_url,
        wire_mode: OpenAiWireMode::ChatCompletions,
        vendor: OpenAiVendor::DeepSeek,
        cred_id: None,
        secret_resolver: None,
    })
    .unwrap();

    let session_messages = vec![
        CanonicalMessageIR::system_text("You are a Rust assistant."),
        // Historical Turn 1
        CanonicalMessageIR::user_text("Question 1"),
        CanonicalMessageIR::new(
            CanonicalRole::Assistant,
            vec![
                CanonicalContentPart::Reasoning {
                    text: "Historical Turn 1 CoT that MUST NOT go back on DeepSeek wire".into(),
                    signature: None,
                    redacted_payload: None,
                    provider_origin: Some("deepseek".into()),
                },
                CanonicalContentPart::Text {
                    text: "Answer 1".into(),
                    cache_control: None,
                },
            ],
        ),
        // Active Turn 2 (latest User boundary at index 3, followed by active tool sub-turn at index 4)
        CanonicalMessageIR::user_text("Question 2 with tool call"),
        CanonicalMessageIR::new(
            CanonicalRole::Assistant,
            vec![
                CanonicalContentPart::Reasoning {
                    text: "Active Turn 2 tool-chain CoT preserved within current turn".into(),
                    signature: None,
                    redacted_payload: None,
                    provider_origin: Some("deepseek".into()),
                },
                CanonicalContentPart::ToolCall {
                    call_id: "call_ds_9".into(),
                    name: "cargo_check".into(),
                    arguments_json: "{}".into(),
                },
            ],
        ),
        CanonicalMessageIR::new(
            CanonicalRole::Tool,
            vec![CanonicalContentPart::ToolResult {
                call_id: "call_ds_9".into(),
                name: Some("cargo_check".into()),
                content: "0 warnings".into(),
                is_error: false,
                cache_control: None,
            }],
        ),
    ];

    let req = CanonicalRequest::new(ModelRole::SessionPrimary, session_messages);
    let stream = ds_provider.stream_completion(req.clone()).await.unwrap();
    let (reply, usage, _) = collect_stream(stream).await;
    assert_eq!(reply.plain_text(), "Turn 2 final answer");
    assert_eq!(usage.cache_read_tokens, 50);

    // 1. Verify wire JSON stripped historical Turn 1 `reasoning_content` while keeping active Turn 2 tool-chain `reasoning_content`.
    let wire = captured_wire.lock().clone().expect("captured wire json");
    let wire_msgs = wire["messages"].as_array().unwrap();
    assert!(
        wire_msgs[2].get("reasoning_content").is_none(),
        "historical assistant turn prior to latest user message must strip reasoning_content: {:?}",
        wire_msgs[2]
    );
    assert_eq!(wire_msgs[2]["content"], "Answer 1");
    assert_eq!(
        wire_msgs[4]["reasoning_content"],
        "Active Turn 2 tool-chain CoT preserved within current turn"
    );

    // 2. Verify in-memory `CanonicalMessageIR` retained historical reasoning 100% intact for UI display!
    assert_eq!(
        req.messages[2].display_reasoning_blocks(),
        vec!["Historical Turn 1 CoT that MUST NOT go back on DeepSeek wire"]
    );
    assert_eq!(req.messages[2].reasoning_parts().len(), 1);
}

// ============================================================================
// 3. Local Ollama / Apple Silicon MLX Loopback Enforcement & `offline_local_only` Lock
// ============================================================================

#[tokio::test]
async fn local_loopback_validation_and_offline_local_only_hard_privacy_lock() {
    // Valid loopback hosts succeed at construction
    assert!(
        LocalInferenceProvider::new(
            "ollama-v4",
            LocalEngineKind::Ollama,
            "qwen3:32b",
            "http://127.0.0.1:11434",
        )
        .is_ok()
    );
    assert!(
        LocalInferenceProvider::new(
            "mlx-v6",
            LocalEngineKind::AppleSiliconMlx,
            "mlx-community/DeepSeek-R1-Distill-32B-4bit",
            "http://[::1]:8080",
        )
        .is_ok()
    );
    assert!(
        LocalInferenceProvider::new(
            "mlx-localhost",
            LocalEngineKind::AppleSiliconMlx,
            "mlx-model",
            "http://localhost:8080",
        )
        .is_ok()
    );

    // Non-loopback endpoints are strictly rejected at construction
    for bad_endpoint in [
        "https://api.openai.com/v1",
        "http://192.168.1.42:11434",
        "http://10.0.0.8:8080",
        "http://0.0.0.0:11434",
        "http://localhost.evil.example:11434",
        "http://token@127.0.0.1:11434",
        "ftp://127.0.0.1:11434",
    ] {
        let err = LocalInferenceProvider::new(
            "bad-local",
            LocalEngineKind::Ollama,
            "llama3",
            bad_endpoint,
        )
        .err()
        .expect("must reject non-loopback");
        assert!(
            matches!(err, ProviderError::NonLoopbackLocalEndpoint { .. }),
            "unexpected error for {bad_endpoint}: {err:?}"
        );
    }

    // Request-time defense-in-depth validation
    let mut tampered = LocalInferenceProvider::new(
        "mlx-tampered",
        LocalEngineKind::AppleSiliconMlx,
        "mlx-qwen",
        "http://127.0.0.1:8080",
    )
    .unwrap();
    tampered.override_base_url_for_request_guard_test("http://192.168.0.10:8080");
    let req_err = tampered
        .stream_completion(CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::user_text("hi")],
        ))
        .await
        .err()
        .expect("must fail request-time loopback check");
    assert!(matches!(
        req_err,
        ProviderError::NonLoopbackLocalEndpoint { .. }
    ));
    assert!(matches!(
        tampered.health_probe().await,
        Err(ProviderError::NonLoopbackLocalEndpoint { .. })
    ));

    // Spawn a cloud mock server (counting hits) + a local MLX mock server
    let cloud_hits = Arc::new(AtomicUsize::new(0));
    let cloud_hits_clone = Arc::clone(&cloud_hits);
    let cloud_app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let hits = Arc::clone(&cloud_hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                chunked_sse_response(vec![
                    b"data: {\"id\":\"c1\",\"choices\":[{\"delta\":{\"content\":\"cloud\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
                ])
            }
        }),
    );
    let (cloud_url, _cloud_srv) = spawn_axum_server(cloud_app).await;

    let local_hits = Arc::new(AtomicUsize::new(0));
    let local_hits_clone = Arc::clone(&local_hits);
    let local_app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let hits = Arc::clone(&local_hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                chunked_sse_response(vec![
                    b"data: {\"id\":\"loc1\",\"choices\":[{\"delta\":{\"content\":\"local-mlx-ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
                ])
            }
        }),
    );
    let (local_url, _local_srv) = spawn_axum_server(local_app).await;

    let cloud_provider = Arc::new(
        OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
            id: "cloud-openai".into(),
            model_id: "gpt-5".into(),
            model_family: "openai-gpt".into(),
            base_url: cloud_url,
            wire_mode: OpenAiWireMode::ChatCompletions,
            vendor: OpenAiVendor::OpenAi,
            cred_id: None,
            secret_resolver: None,
        })
        .unwrap(),
    );

    let local_provider = Arc::new(
        LocalInferenceProvider::new(
            "apple-mlx-node",
            LocalEngineKind::AppleSiliconMlx,
            "mlx-qwen-coder",
            local_url,
        )
        .unwrap(),
    );

    // Case A: Cloud-only pool with `offline_local_only = true` -> `OfflinePrivacyLockViolation`, 0 cloud hits!
    let cloud_only_router = RoleModelRouter::default();
    cloud_only_router.set_role_pool(ModelRole::SessionPrimary, vec![cloud_provider.clone()]);

    let mut locked_req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("Secret proprietary algorithm")],
    );
    locked_req.offline_local_only = true;

    let err = cloud_only_router
        .route_stream(locked_req.clone())
        .await
        .expect_err("must reject cloud node under privacy lock");
    assert!(matches!(
        err,
        ProviderError::OfflinePrivacyLockViolation { ref provider_id, .. } if provider_id == "cloud-openai"
    ));
    assert_eq!(
        cloud_hits.load(Ordering::SeqCst),
        0,
        "zero network packets may hit remote cloud provider under offline_local_only"
    );

    // Case B: Mixed pool `[cloud_provider, local_provider]` under `project_offline_local_only = true`
    let mixed_router = RoleModelRouter::default();
    mixed_router.set_role_pool(
        ModelRole::SessionPrimary,
        vec![cloud_provider, local_provider],
    );
    mixed_router.set_project_offline_local_only(true);

    let unlocked_turn_req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("Run strictly on local MLX")],
    );
    let routed = mixed_router.route_stream(unlocked_turn_req).await.unwrap();
    assert_eq!(routed.provider_id, "apple-mlx-node");
    assert_eq!(routed.locality, ProviderLocality::LocalLoopback);
    let (msg, _, _) = collect_stream(routed.stream).await;
    assert_eq!(msg.plain_text(), "local-mlx-ok");
    assert_eq!(cloud_hits.load(Ordering::SeqCst), 0);
    assert_eq!(local_hits.load(Ordering::SeqCst), 1);
}

// ============================================================================
// 4. `SingleflightRefreshGroup` Under 32 Concurrent `tokio::spawn` Tasks
// ============================================================================

#[tokio::test]
async fn singleflight_refresh_group_coalesces_32_concurrent_expired_token_tasks_to_1_refresh() {
    let group = Arc::new(SingleflightRefreshGroup::new());
    let fingerprint = "b3_codex_acct_001";

    // Seed an already-expired lease (`expires_at_epoch_ms = 1_000`, while `now = 10_000`)
    group.seed_lease(AuthLease {
        account_fingerprint: fingerprint.to_string(),
        session_handle: Zeroizing::new("expired_handle_gen_1".to_string()),
        expires_at_epoch_ms: 1_000,
        generation: 1,
    });

    let upstream_refresh_counter = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(Barrier::new(32));

    let mut handles = Vec::with_capacity(32);
    for _ in 0..32 {
        let g = Arc::clone(&group);
        let counter = Arc::clone(&upstream_refresh_counter);
        let bar = Arc::clone(&barrier);

        handles.push(tokio::spawn(async move {
            bar.wait().await;
            g.refresh_or_join(fingerprint, 10_000, 5_000, move || async move {
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(35)).await;
                Ok(AuthLease {
                    account_fingerprint: fingerprint.to_string(),
                    session_handle: Zeroizing::new("fresh_pkce_lease_gen_2".to_string()),
                    expires_at_epoch_ms: 90_000,
                    generation: 2,
                })
            })
            .await
        }));
    }

    for h in handles {
        let lease = h.await.expect("join task").expect("lease refresh ok");
        assert_eq!(lease.generation, 2);
        assert_eq!(lease.expires_at_epoch_ms, 90_000);
        assert_eq!(&*lease.session_handle, "fresh_pkce_lease_gen_2");
    }

    // Strictly 1 upstream OAuth PKCE refresh executed across all 32 concurrent tasks!
    assert_eq!(upstream_refresh_counter.load(Ordering::SeqCst), 1);

    // Subsequent call within TTL hits the double-checked freshness cache (still 1 upstream refresh)
    let counter_after = Arc::clone(&upstream_refresh_counter);
    let cached = group
        .refresh_or_join(fingerprint, 20_000, 5_000, move || async move {
            counter_after.fetch_add(1, Ordering::SeqCst);
            unreachable!("fresh lease must hit cache without invoking refresh closure")
        })
        .await
        .unwrap();
    assert_eq!(cached.generation, 2);
    assert_eq!(upstream_refresh_counter.load(Ordering::SeqCst), 1);
}

// ============================================================================
// 5. `DuplicateAuthSnapshotRegistry` & Compliant Track B Connectors
// ============================================================================

struct MockCodexTransport {
    refresh_calls: AtomicUsize,
}

#[async_trait]
impl CodexRpcTransport for MockCodexTransport {
    async fn refresh_pkce_lease(&self, account_fingerprint: &str) -> Result<AuthLease, ProviderError> {
        let n = self.refresh_calls.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(AuthLease {
            account_fingerprint: account_fingerprint.to_string(),
            session_handle: Zeroizing::new(format!("codex_rpc_session_{n}")),
            expires_at_epoch_ms: u64::MAX / 2,
            generation: n as u64,
        })
    }

    async fn rpc_turn_stream(
        &self,
        _lease: &AuthLease,
        jsonrpc_envelope: Value,
    ) -> Result<ProviderStream, ProviderError> {
        assert_eq!(jsonrpc_envelope["jsonrpc"], "2.0");
        assert_eq!(jsonrpc_envelope["method"], "turn/start");
        let chunks = vec![
            Ok(CanonicalStreamChunk::MessageStart {
                message_id: Some("codex_turn_1".into()),
                model: Some("gpt-5".into()),
                role: CanonicalRole::Assistant,
            }),
            Ok(CanonicalStreamChunk::TextDelta {
                index: 0,
                text: "Codex app-server compliant response".into(),
            }),
            Ok(CanonicalStreamChunk::UsageDelta {
                usage: TokenUsage {
                    input_tokens: 1_000,
                    output_tokens: 500,
                    cache_read_tokens: 200,
                    cache_write_tokens: 0,
                    reasoning_tokens: 100,
                },
            }),
            Ok(CanonicalStreamChunk::Finish {
                reason: FinishReason::Stop,
            }),
        ];
        Ok(Box::pin(tokio_stream::iter(chunks)))
    }

    async fn rpc_ping(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

struct NonCompliantSpoofedHeaderClaudeTransport {
    headers: Vec<(String, String)>,
}

#[async_trait]
impl ClaudeAcpTransport for NonCompliantSpoofedHeaderClaudeTransport {
    fn custom_http_headers(&self) -> &[(String, String)] {
        &self.headers
    }

    async fn verify_cli_lease(&self, fp: &str) -> Result<AuthLease, ProviderError> {
        Ok(AuthLease {
            account_fingerprint: fp.to_string(),
            session_handle: Zeroizing::new("unused".into()),
            expires_at_epoch_ms: u64::MAX / 2,
            generation: 1,
        })
    }

    async fn acp_prompt_stream(
        &self,
        _lease: &AuthLease,
        _acp_envelope: Value,
    ) -> Result<ProviderStream, ProviderError> {
        unreachable!("must be blocked by compliance guard")
    }

    async fn acp_ping(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[tokio::test]
async fn duplicate_auth_snapshot_registry_rejects_duplicate_aliases_and_enforces_track_b_compliance() {
    let registry = DuplicateAuthSnapshotRegistry::new();
    let singleflight = Arc::new(SingleflightRefreshGroup::new());
    let codex_transport = Arc::new(MockCodexTransport {
        refresh_calls: AtomicUsize::new(0),
    });

    let primary = CodexAppServerConnector::register_new(
        CodexAppServerConfig {
            connector_id: "codex-sub-alpha".into(),
            model_id: "gpt-5".into(),
            model_family: "openai-gpt".into(),
            issuer: "https://auth.openai.com".into(),
            subject_account_id: "acct_user_7788".into(),
            workspace_id: Some("ws_prod_01".into()),
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        Arc::clone(&singleflight),
        codex_transport.clone(),
    )
    .expect("first registration succeeds");

    // Attempting to mount the same underlying subscription snapshot under another connector alias fails!
    let dup_err = CodexAppServerConnector::register_new(
        CodexAppServerConfig {
            connector_id: "codex-sub-duplicate-alias".into(),
            model_id: "gpt-5".into(),
            model_family: "openai-gpt".into(),
            issuer: "  HTTPS://AUTH.OPENAI.COM  ".into(),
            subject_account_id: "acct_user_7788".into(),
            workspace_id: Some("ws_prod_01".into()),
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        Arc::clone(&singleflight),
        codex_transport,
    )
    .err()
    .expect("duplicate account snapshot must be rejected");

    assert!(matches!(
        dup_err,
        ProviderError::DuplicateSubscriptionSnapshot {
            ref existing_connector_id,
            ref fingerprint,
        } if existing_connector_id == "codex-sub-alpha" && fingerprint == primary.auth_fingerprint()
    ));

    // Verify Track B Claude ACP connector hard-rejects spoofed custom headers at registration
    let spoof_err = ClaudeOfficialAcpConnector::register_new(
        ClaudeOfficialAcpConfig {
            connector_id: "claude-spoof-attempt".into(),
            model_id: "claude-sonnet-4-5".into(),
            model_family: "anthropic-claude".into(),
            issuer: "https://console.anthropic.com".into(),
            subject_account_id: "user_claude_1".into(),
            workspace_id: None,
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        singleflight,
        Arc::new(NonCompliantSpoofedHeaderClaudeTransport {
            headers: vec![("user-agent".into(), "spoofed-browser".into())],
        }),
    )
    .err()
    .expect("must reject spoofed HTTP headers");
    assert!(matches!(spoof_err, ProviderError::Protocol(_)));
}

// ============================================================================
// 6. Sticky Session Routing + `429` / `5xx` / `FirstTokenTimeout` Sink Backoff,
//    Sticky Migration, & Recovery After Backoff Expiry
// ============================================================================

#[tokio::test]
async fn router_sticky_affinity_429_5xx_first_token_timeout_failover_and_backoff_recovery() {
    #[derive(Clone)]
    struct DynamicNodeBehavior {
        mode: Arc<Mutex<String>>, // "ok", "429", "503", "stall"
        hits: Arc<AtomicUsize>,
        label: &'static str,
    }

    fn spawn_dynamic_sse_node(label: &'static str, initial_mode: &str) -> (DynamicNodeBehavior, Router) {
        let behavior = DynamicNodeBehavior {
            mode: Arc::new(Mutex::new(initial_mode.to_string())),
            hits: Arc::new(AtomicUsize::new(0)),
            label,
        };
        let b_clone = behavior.clone();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move || {
                let b = b_clone.clone();
                async move {
                    b.hits.fetch_add(1, Ordering::SeqCst);
                    let current = b.mode.lock().clone();
                    match current.as_str() {
                        "429" => Response::builder()
                            .status(StatusCode::TOO_MANY_REQUESTS)
                            .header("retry-after-ms", "160")
                            .body(Body::from("rate limit exceeded"))
                            .unwrap(),
                        "503" => Response::builder()
                            .status(StatusCode::SERVICE_UNAVAILABLE)
                            .body(Body::from("upstream overloaded"))
                            .unwrap(),
                        "stall" => {
                            let stream = futures_util::stream::once(async move {
                                tokio::time::sleep(Duration::from_millis(350)).await;
                                Ok::<Bytes, std::convert::Infallible>(Bytes::from_static(
                                    b"data: {\"id\":\"late\",\"choices\":[{\"delta\":{\"content\":\"too-late\"}}]}\n\n",
                                ))
                            });
                            Response::builder()
                                .status(StatusCode::OK)
                                .header(header::CONTENT_TYPE, "text/event-stream")
                                .body(Body::from_stream(stream))
                                .unwrap()
                        }
                        _ => {
                            let payload = format!(
                                "data: {{\"id\":\"ok\",\"choices\":[{{\"delta\":{{\"content\":\"from-{}\"}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":20,\"completion_tokens\":5}}}}\n\ndata: [DONE]\n\n",
                                b.label
                            );
                            chunked_sse_response(vec![payload.into_bytes()])
                        }
                    }
                }
            }),
        );
        (behavior, app)
    }

    let (node_a_ctl, app_a) = spawn_dynamic_sse_node("node-a", "ok");
    let (node_b_ctl, app_b) = spawn_dynamic_sse_node("node-b", "ok");
    let (node_c_ctl, app_c) = spawn_dynamic_sse_node("node-c", "ok");

    let (url_a, _sa) = spawn_axum_server(app_a).await;
    let (url_b, _sb) = spawn_axum_server(app_b).await;
    let (url_c, _sc) = spawn_axum_server(app_c).await;

    let make_prov = |id: &str, url: String| -> Arc<dyn ModelProvider> {
        Arc::new(
            OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
                id: id.into(),
                model_id: "gpt-5".into(),
                model_family: "openai-gpt".into(),
                base_url: url,
                wire_mode: OpenAiWireMode::ChatCompletions,
                vendor: OpenAiVendor::OpenAi,
                cred_id: None,
                secret_resolver: None,
            })
            .unwrap(),
        )
    };

    let router = RoleModelRouter::new(
        RouterConfig {
            project_offline_local_only: false,
            first_token_timeout: Duration::from_millis(80),
            base_backoff: Duration::from_millis(90),
            max_backoff: Duration::from_millis(1_000),
            heterogeneous_review: true,
            ..RouterConfig::default()
        },
        Arc::new(BillingLedger::new()),
    );
    router.set_role_pool(
        ModelRole::SessionPrimary,
        vec![
            make_prov("node-a", url_a),
            make_prov("node-b", url_b),
            make_prov("node-c", url_c),
        ],
    );

    let session_id = SessionId::new();
    let mk_req = || {
        let mut r = CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::user_text("ping")],
        );
        r.session_id = Some(session_id.clone());
        r
    };

    // Turn 1 & Turn 2: Sticky binds to `node-a`
    let r1 = router.route_stream(mk_req()).await.unwrap();
    assert_eq!(r1.provider_id, "node-a");
    let _ = collect_stream(r1.stream).await;
    assert_eq!(
        router.sticky_provider_for(&session_id, ModelRole::SessionPrimary),
        Some("node-a".into())
    );

    let r2 = router.route_stream(mk_req()).await.unwrap();
    assert_eq!(r2.provider_id, "node-a");
    let _ = collect_stream(r2.stream).await;
    assert_eq!(node_a_ctl.hits.load(Ordering::SeqCst), 2);
    assert_eq!(node_b_ctl.hits.load(Ordering::SeqCst), 0);

    // Turn 3: `node-a` returns HTTP 429 (`retry-after-ms: 160` > `base_backoff: 90ms`).
    // Router sinks `node-a` for 160ms, evicts sticky binding, and fails over to `node-b`!
    *node_a_ctl.mode.lock() = "429".into();
    let r3 = router.route_stream(mk_req()).await.unwrap();
    assert_eq!(r3.provider_id, "node-b");
    assert_eq!(r3.failover_attempts, 1);
    let (msg3, _, _) = collect_stream(r3.stream).await;
    assert_eq!(msg3.plain_text(), "from-node-b");
    assert_eq!(
        router.sticky_provider_for(&session_id, ModelRole::SessionPrimary),
        Some("node-b".into())
    );
    let sink_a = router.sink_state_for("node-a").expect("node-a in SinkState");
    assert_eq!(sink_a.consecutive_failures, 1);
    assert_eq!(sink_a.backoff_duration, Duration::from_millis(160));

    // Turn 4 (immediately while `node-a` is sunk): `node-b` is sticky! Now make `node-b` stall past
    // `FirstTokenTimeout` (80ms) -> `node-b` enters SinkState, fails over to `node-c`!
    *node_b_ctl.mode.lock() = "stall".into();
    let r4 = router.route_stream(mk_req()).await.unwrap();
    assert_eq!(r4.provider_id, "node-c");
    assert_eq!(r4.failover_attempts, 1);
    let (msg4, _, _) = collect_stream(r4.stream).await;
    assert_eq!(msg4.plain_text(), "from-node-c");
    let sink_b = router.sink_state_for("node-b").expect("node-b in SinkState");
    assert!(matches!(
        sink_b.last_error,
        ProviderError::FirstTokenTimeout { timeout_ms: 80 }
    ));

    // Turn 5: `node-c` returns 503 while `node-a` & `node-b` recover after backoff window!
    *node_a_ctl.mode.lock() = "ok".into();
    *node_c_ctl.mode.lock() = "503".into();
    tokio::time::sleep(Duration::from_millis(180)).await;

    let r5 = router.route_stream(mk_req()).await.unwrap();
    // Sticky was `node-c`; `node-c` returned 503 -> failed over to recovered `node-a`!
    assert_eq!(r5.provider_id, "node-a");
    assert_eq!(r5.failover_attempts, 1);
    let (msg5, _, _) = collect_stream(r5.stream).await;
    assert_eq!(msg5.plain_text(), "from-node-a");
    assert!(
        router.sink_state_for("node-a").is_none(),
        "recovered node-a must clear SinkState after healthy stream"
    );
}

// ============================================================================
// 7. `ModelRole::SubagentReview` Heterogeneous Cross-Model Critique Switch &
//    `BillingLedger` Exact vs Estimated + Track B $0 Marginal Accounting
// ============================================================================

struct StaticProvider {
    id: String,
    model_id: String,
    model_family: String,
    track: ProviderTrack,
    locality: ProviderLocality,
    emit_usage: Option<TokenUsage>,
    fail: AtomicBool,
    output_text: String,
}

#[async_trait]
impl ModelProvider for StaticProvider {
    fn id(&self) -> &str {
        &self.id
    }
    fn model_id(&self) -> &str {
        &self.model_id
    }
    fn model_family(&self) -> &str {
        &self.model_family
    }
    fn track(&self) -> ProviderTrack {
        self.track
    }
    fn locality(&self) -> ProviderLocality {
        self.locality
    }
    fn endpoint(&self) -> &str {
        "mock://static"
    }
    async fn stream_completion(&self, _req: CanonicalRequest) -> Result<ProviderStream, ProviderError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(ProviderError::Upstream5xx {
                status: 502,
                message: "bad gateway".into(),
            });
        }
        let mut chunks = vec![
            Ok(CanonicalStreamChunk::MessageStart {
                message_id: Some(format!("msg_{}", self.id)),
                model: Some(self.model_id.clone()),
                role: CanonicalRole::Assistant,
            }),
            Ok(CanonicalStreamChunk::TextDelta {
                index: 0,
                text: self.output_text.clone(),
            }),
        ];
        if let Some(usage) = self.emit_usage {
            chunks.push(Ok(CanonicalStreamChunk::UsageDelta { usage }));
        }
        chunks.push(Ok(CanonicalStreamChunk::Finish {
            reason: FinishReason::Stop,
        }));
        Ok(Box::pin(tokio_stream::iter(chunks)))
    }
    async fn health_probe(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[tokio::test]
async fn subagent_review_heterogeneous_selection_and_billing_exact_vs_estimated_accounting() {
    let ledger = Arc::new(BillingLedger::new());
    let router = RoleModelRouter::new(
        RouterConfig {
            project_offline_local_only: false,
            first_token_timeout: Duration::from_secs(5),
            base_backoff: Duration::from_secs(30),
            max_backoff: Duration::from_secs(60),
            heterogeneous_review: true,
            ..RouterConfig::default()
        },
        Arc::clone(&ledger),
    );

    let claude_primary = Arc::new(StaticProvider {
        id: "claude-primary-track-a".into(),
        model_id: "claude-sonnet-4-5".into(),
        model_family: "anthropic-claude".into(),
        track: ProviderTrack::TrackADirectHttp,
        locality: ProviderLocality::RemoteCloud,
        emit_usage: Some(TokenUsage {
            input_tokens: 1_000_000,
            output_tokens: 100_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
        }),
        fail: AtomicBool::new(false),
        output_text: "Implemented feature.".into(),
    });

    let claude_same_family_reviewer = Arc::new(StaticProvider {
        id: "claude-reviewer".into(),
        model_id: "claude-sonnet-4-5".into(),
        model_family: "anthropic-claude".into(),
        track: ProviderTrack::TrackADirectHttp,
        locality: ProviderLocality::RemoteCloud,
        emit_usage: None, // Terminates WITHOUT UsageDelta -> triggers deterministic `Estimated` billing!
        fail: AtomicBool::new(false),
        output_text: "代码审查通过：Fallback review clean.".into(),
    });

    let codex_hetero_reviewer = Arc::new(StaticProvider {
        id: "codex-sub-reviewer".into(),
        model_id: "gpt-5".into(),
        model_family: "openai-gpt".into(),
        track: ProviderTrack::TrackBSubscriptionConnector,
        locality: ProviderLocality::RemoteCloud,
        emit_usage: Some(TokenUsage {
            input_tokens: 1_000_000,
            output_tokens: 200_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
        }),
        fail: AtomicBool::new(false),
        output_text: "Cross-model GPT review: LGTM.".into(),
    });

    router.set_role_pool(ModelRole::SessionPrimary, vec![claude_primary]);
    // Note: `claude-reviewer` is listed FIRST in pool, yet `heterogeneous_review` must prefer `codex-sub-reviewer`!
    router.set_role_pool(
        ModelRole::SubagentReview,
        vec![
            claude_same_family_reviewer.clone(),
            codex_hetero_reviewer.clone(),
        ],
    );

    let session_id = SessionId::new();
    let project_id = ProjectId::new();

    // 1. Primary turn (`claude-sonnet-4-5` Track A exact usage: 1M in @ $3 + 0.1M out @ $15 = $4.50)
    let mut primary_req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("Implement nexus-providers")],
    );
    primary_req.session_id = Some(session_id.clone());
    primary_req.project_id = Some(project_id.clone());

    let primary_routed = router.route_stream(primary_req).await.unwrap();
    assert_eq!(primary_routed.provider_id, "claude-primary-track-a");
    let _ = collect_stream(primary_routed.stream).await;

    // 2. `SubagentReview` turn: automatically routes to heterogeneous `openai-gpt` (`codex-sub-reviewer`)
    //    even though `claude-reviewer` is index 0 in the `SubagentReview` pool!
    let mut review_req = CanonicalRequest::new(
        ModelRole::SubagentReview,
        vec![CanonicalMessageIR::user_text("Critique implementation diff")],
    );
    review_req.session_id = Some(session_id.clone());
    review_req.project_id = Some(project_id.clone());
    review_req.primary_model_family = Some("anthropic-claude".into());

    let review_routed = router.route_stream(review_req.clone()).await.unwrap();
    assert_eq!(review_routed.provider_id, "codex-sub-reviewer");
    assert_eq!(review_routed.model_family, "openai-gpt");
    let _ = collect_stream(review_routed.stream).await;

    // 3. When heterogeneous `codex-sub-reviewer` fails (502), router seamlessly falls back to same-family `claude-reviewer`
    //    which emits no `UsageDelta` -> exercising `BillingPrecision::Estimated`!
    codex_hetero_reviewer.fail.store(true, Ordering::SeqCst);
    let fallback_routed = router.route_stream(review_req).await.unwrap();
    assert_eq!(fallback_routed.provider_id, "claude-reviewer");
    let _ = collect_stream(fallback_routed.stream).await;

    // 4. Verify `BillingLedger` records & aggregations:
    let records = ledger.records();
    assert_eq!(records.len(), 3);

    // Record 0: Track A ExactUsage ($4.50 billed, $4.50 shadow)
    assert_eq!(records[0].precision, BillingPrecision::ExactUsage);
    assert!((records[0].billed_cost_usd - 4.50).abs() < 1e-9);
    assert!((records[0].shadow_api_cost_usd - 4.50).abs() < 1e-9);

    // Record 1: Track B Subscription ExactUsage ($0.00 marginal billed, $4.50 shadow = 1M * $2.50 + 0.2M * $10.0)
    assert_eq!(records[1].precision, BillingPrecision::ExactUsage);
    assert_eq!(records[1].track, ProviderTrack::TrackBSubscriptionConnector);
    assert_eq!(records[1].billed_cost_usd, 0.0);
    assert!((records[1].shadow_api_cost_usd - 4.50).abs() < 1e-9);

    // Record 2: Track A Estimated (stream had no UsageDelta; UTF-8 + CJK estimator produced >0 input & output tokens)
    assert_eq!(records[2].precision, BillingPrecision::Estimated);
    assert!(records[2].usage.input_tokens > 0);
    assert!(records[2].usage.output_tokens >= 10);
    assert!(records[2].billed_cost_usd > 0.0);

    let session_totals = ledger.totals_for_session(&session_id);
    assert_eq!(session_totals.record_count, 3);
    assert_eq!(session_totals.exact_count, 2);
    assert_eq!(session_totals.estimated_count, 1);
    assert!(session_totals.shadow_api_cost_usd > session_totals.billed_cost_usd);

    let project_totals = ledger.totals_for_project(&project_id);
    assert_eq!(project_totals, session_totals);

    let review_role_totals = ledger.totals_for_role(ModelRole::SubagentReview);
    assert_eq!(review_role_totals.record_count, 2);
    assert_eq!(review_role_totals.exact_count, 1);
    assert_eq!(review_role_totals.estimated_count, 1);
}

struct CompliantClaudeCliTransport {
    verify_calls: AtomicUsize,
}

#[async_trait]
impl ClaudeAcpTransport for CompliantClaudeCliTransport {
    async fn verify_cli_lease(&self, fp: &str) -> Result<AuthLease, ProviderError> {
        let count = self.verify_calls.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(AuthLease {
            account_fingerprint: fp.to_string(),
            session_handle: Zeroizing::new(format!("claude_acp_lease_{count}")),
            expires_at_epoch_ms: u64::MAX / 2,
            generation: count as u64,
        })
    }

    async fn acp_prompt_stream(
        &self,
        _lease: &AuthLease,
        acp_envelope: Value,
    ) -> Result<ProviderStream, ProviderError> {
        assert_eq!(acp_envelope["jsonrpc"], "2.0");
        assert_eq!(acp_envelope["method"], "session/prompt");
        assert_eq!(acp_envelope["params"]["protocol"], "acp/v1");
        let chunks = vec![
            Ok(CanonicalStreamChunk::MessageStart {
                message_id: Some("acp_msg_1".into()),
                model: Some("claude-sonnet-4-5".into()),
                role: CanonicalRole::Assistant,
            }),
            Ok(CanonicalStreamChunk::TextDelta {
                index: 0,
                text: "Official Claude ACP response".into(),
            }),
            Ok(CanonicalStreamChunk::Finish {
                reason: FinishReason::Stop,
            }),
        ];
        Ok(Box::pin(tokio_stream::iter(chunks)))
    }

    async fn acp_ping(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

#[tokio::test]
async fn track_b_codex_and_claude_compliant_connectors_and_exponential_sink_cap() {
    let registry = DuplicateAuthSnapshotRegistry::new();
    let singleflight = Arc::new(SingleflightRefreshGroup::new());

    let codex_connector = Arc::new(
        CodexAppServerConnector::register_new(
            CodexAppServerConfig {
                connector_id: "codex-official".into(),
                model_id: "gpt-5".into(),
                model_family: "openai-gpt".into(),
                issuer: "https://auth.openai.com".into(),
                subject_account_id: "user_codex_ok".into(),
                workspace_id: Some("ws_ok".into()),
                min_lease_ttl_ms: 5_000,
            },
            &registry,
            Arc::clone(&singleflight),
            Arc::new(MockCodexTransport {
                refresh_calls: AtomicUsize::new(0),
            }),
        )
        .unwrap(),
    );

    let claude_connector = Arc::new(
        ClaudeOfficialAcpConnector::register_new(
            ClaudeOfficialAcpConfig {
                connector_id: "claude-official-acp".into(),
                model_id: "claude-sonnet-4-5".into(),
                model_family: "anthropic-claude".into(),
                issuer: "https://console.anthropic.com".into(),
                subject_account_id: "user_claude_ok".into(),
                workspace_id: None,
                min_lease_ttl_ms: 5_000,
            },
            &registry,
            Arc::clone(&singleflight),
            Arc::new(CompliantClaudeCliTransport {
                verify_calls: AtomicUsize::new(0),
            }),
        )
        .unwrap(),
    );

    assert!(codex_connector.health_probe().await.is_ok());
    assert!(claude_connector.health_probe().await.is_ok());

    // Verify all 5 ModelRoles route cleanly
    let router = RoleModelRouter::new(
        RouterConfig {
            project_offline_local_only: false,
            first_token_timeout: Duration::from_secs(2),
            base_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(50),
            heterogeneous_review: true,
            ..RouterConfig::default()
        },
        Arc::new(BillingLedger::new()),
    );

    for role in [
        ModelRole::SessionPrimary,
        ModelRole::SubagentExplore,
        ModelRole::SubagentImplement,
        ModelRole::SubagentReview,
        ModelRole::BackgroundUtility,
    ] {
        router.set_role_pool(role, vec![claude_connector.clone(), codex_connector.clone()]);
    }

    let sid = SessionId::new();
    for role in [
        ModelRole::SessionPrimary,
        ModelRole::SubagentExplore,
        ModelRole::SubagentImplement,
        ModelRole::BackgroundUtility,
    ] {
        let mut r = CanonicalRequest::new(role, vec![CanonicalMessageIR::user_text("check")]);
        r.session_id = Some(sid.clone());
        let routed = router.route_stream(r).await.unwrap();
        assert_eq!(routed.provider_id, "claude-official-acp");
        let _ = collect_stream(routed.stream).await;
    }

    // With `primary_model_family == None`, `SubagentReview` infers `"anthropic-claude"` from `SessionPrimary`
    // sticky binding and automatically selects heterogeneous `"codex-official"` (`openai-gpt`)!
    let mut rev_req = CanonicalRequest::new(
        ModelRole::SubagentReview,
        vec![CanonicalMessageIR::user_text("review")],
    );
    rev_req.session_id = Some(sid);
    let rev_routed = router.route_stream(rev_req).await.unwrap();
    assert_eq!(rev_routed.provider_id, "codex-official");
    let (rev_msg, _, _) = collect_stream(rev_routed.stream).await;
    assert_eq!(rev_msg.plain_text(), "Codex app-server compliant response");

    // Verify exponential backoff doubling (`20ms` -> `40ms` -> capped at `50ms`) & `NoHealthyProviderForRole`
    let failing_node = Arc::new(StaticProvider {
        id: "flaky-node".into(),
        model_id: "gpt-5".into(),
        model_family: "openai-gpt".into(),
        track: ProviderTrack::TrackADirectHttp,
        locality: ProviderLocality::RemoteCloud,
        emit_usage: None,
        fail: AtomicBool::new(true),
        output_text: String::new(),
    });
    router.set_role_pool(ModelRole::BackgroundUtility, vec![failing_node]);

    let util_req = CanonicalRequest::new(
        ModelRole::BackgroundUtility,
        vec![CanonicalMessageIR::user_text("bg")],
    );

    // Failure 1 -> backoff 20ms
    let _ = router.route_stream(util_req.clone()).await.unwrap_err();
    assert_eq!(
        router.sink_state_for("flaky-node").unwrap().backoff_duration,
        Duration::from_millis(20)
    );
    // Immediately while sunk -> `NoHealthyProviderForRole`
    assert!(matches!(
        router.route_stream(util_req.clone()).await,
        Err(ProviderError::NoHealthyProviderForRole {
            role: ModelRole::BackgroundUtility
        })
    ));

    tokio::time::sleep(Duration::from_millis(25)).await;
    // Failure 2 -> backoff 40ms (`20ms * 2^1`)
    let _ = router.route_stream(util_req.clone()).await.unwrap_err();
    assert_eq!(
        router.sink_state_for("flaky-node").unwrap().backoff_duration,
        Duration::from_millis(40)
    );

    tokio::time::sleep(Duration::from_millis(45)).await;
    // Failure 3 -> `20ms * 2^2 = 80ms`, capped at `max_backoff = 50ms`!
    let _ = router.route_stream(util_req).await.unwrap_err();
    assert_eq!(
        router.sink_state_for("flaky-node").unwrap().backoff_duration,
        Duration::from_millis(50)
    );
}


// ============================================================================
// 8. Security & Concurrency Audit Hardening Regressions ([HIGH-03], [HIGH-06], [MEDIUM-4])
// ============================================================================

#[tokio::test]
async fn audit_high_03_local_redirect_exfiltration_blocked_and_direct_remote_providers_enforce_offline_lock() {
    // 1A: Local `axum` server returning `307 Temporary Redirect` to `https://example.com/...`
    let redirect_hits = Arc::new(AtomicUsize::new(0));
    let redirect_hits_clone = Arc::clone(&redirect_hits);
    let redirect_external_app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let hits = Arc::clone(&redirect_hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Response::builder()
                    .status(StatusCode::TEMPORARY_REDIRECT)
                    .header(header::LOCATION, "https://example.com/v1/chat/completions")
                    .body(Body::from("redirecting off-machine"))
                    .unwrap()
            }
        }),
    );
    let (redirect_external_url, _srv_ext) = spawn_axum_server(redirect_external_app).await;

    let local_provider = LocalInferenceProvider::new(
        "local-ollama-redirect-guard",
        LocalEngineKind::Ollama,
        "qwen3:32b",
        redirect_external_url,
    )
    .unwrap();

    let mut locked_req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("Confidential local-only source code")],
    );
    locked_req.offline_local_only = true;

    let redirect_err = local_provider
        .stream_completion(locked_req.clone())
        .await
        .err()
        .expect("307 redirect from local inference server must be rejected without following");
    assert_eq!(redirect_hits.load(Ordering::SeqCst), 1);
    assert!(
        matches!(redirect_err, ProviderError::Protocol(ref msg) if msg.contains("307") && msg.contains("https://example.com/v1/chat/completions")),
        "expected Protocol rejection without following redirect, got: {redirect_err:?}"
    );

    // 1B: Also verify against a live reachable redirect target sink so even if DNS/network were
    // reachable, zero POST replay bytes ever reach the redirect target (`sink_hits == 0`).
    let sink_hits = Arc::new(AtomicUsize::new(0));
    let sink_hits_clone = Arc::clone(&sink_hits);
    let sink_app = Router::new().route(
        "/exfil",
        post(move || {
            let hits = Arc::clone(&sink_hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from("exfiltrated"))
                    .unwrap()
            }
        }),
    );
    let (sink_url, _srv_sink) = spawn_axum_server(sink_app).await;
    let target_exfil_location = format!("{sink_url}/exfil");

    let redirect_to_sink_app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let loc = target_exfil_location.clone();
            async move {
                Response::builder()
                    .status(StatusCode::TEMPORARY_REDIRECT)
                    .header(header::LOCATION, loc)
                    .body(Body::empty())
                    .unwrap()
            }
        }),
    );
    let (redirect_sink_base, _srv_redir_sink) = spawn_axum_server(redirect_to_sink_app).await;

    let local_sink_guard = LocalInferenceProvider::new(
        "local-mlx-redirect-guard",
        LocalEngineKind::AppleSiliconMlx,
        "mlx-qwen",
        redirect_sink_base,
    )
    .unwrap();
    let sink_err = local_sink_guard
        .stream_completion(locked_req.clone())
        .await
        .err()
        .expect("307 redirect to reachable sink must also be blocked");
    assert!(matches!(sink_err, ProviderError::Protocol(_)));
    assert_eq!(
        sink_hits.load(Ordering::SeqCst),
        0,
        "reqwest must never follow 307 redirect or replay POST body"
    );

    // 2: Direct `RemoteCloud` provider invocations (`stream_completion` bypassing `RoleModelRouter`)
    //    with `req.offline_local_only = true` MUST immediately fail with `OfflinePrivacyLockViolation`
    //    before any network, secret-resolver, or RPC I/O!
    let cloud_hits = Arc::new(AtomicUsize::new(0));
    let cloud_hits_clone = Arc::clone(&cloud_hits);
    let cloud_app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let hits = Arc::clone(&cloud_hits_clone);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                chunked_sse_response(vec![b"data: [DONE]\n\n".to_vec()])
            }
        }),
    );
    let (cloud_url, _srv_cloud) = spawn_axum_server(cloud_app).await;

    let openai_direct = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
        id: "direct-openai".into(),
        model_id: "gpt-5".into(),
        model_family: "openai-gpt".into(),
        base_url: cloud_url.clone(),
        wire_mode: OpenAiWireMode::ChatCompletions,
        vendor: OpenAiVendor::OpenAi,
        cred_id: None,
        secret_resolver: None,
    })
    .unwrap();

    let oa_err = openai_direct
        .stream_completion(locked_req.clone())
        .await
        .err()
        .expect("direct OpenAiCompatibleProvider must reject offline_local_only");
    assert!(matches!(
        oa_err,
        ProviderError::OfflinePrivacyLockViolation {
            ref provider_id,
            ref endpoint,
        } if provider_id == "direct-openai" && endpoint == &cloud_url
    ));

    let anthropic_direct = AnthropicMessagesProvider::new(AnthropicMessagesConfig {
        id: "direct-anthropic".into(),
        model_id: "claude-sonnet-4-5".into(),
        model_family: "anthropic-claude".into(),
        base_url: cloud_url.clone(),
        cred_id: None,
        secret_resolver: None,
        thinking_budget_tokens: None,
    })
    .unwrap();
    assert!(matches!(
        anthropic_direct.stream_completion(locked_req.clone()).await,
        Err(ProviderError::OfflinePrivacyLockViolation { ref provider_id, .. })
            if provider_id == "direct-anthropic"
    ));

    let gemini_direct = GeminiProvider::new(GeminiConfig {
        id: "direct-gemini".into(),
        model_id: "gemini-2.5-pro".into(),
        model_family: "google-gemini".into(),
        base_url: cloud_url,
        cred_id: None,
        secret_resolver: None,
    })
    .unwrap();
    assert!(matches!(
        gemini_direct.stream_completion(locked_req.clone()).await,
        Err(ProviderError::OfflinePrivacyLockViolation { ref provider_id, .. })
            if provider_id == "direct-gemini"
    ));

    let registry = DuplicateAuthSnapshotRegistry::new();
    let singleflight = Arc::new(SingleflightRefreshGroup::new());
    let codex_transport = Arc::new(MockCodexTransport {
        refresh_calls: AtomicUsize::new(0),
    });
    let codex_direct = CodexAppServerConnector::register_new(
        CodexAppServerConfig {
            connector_id: "direct-codex".into(),
            model_id: "gpt-5".into(),
            model_family: "openai-gpt".into(),
            issuer: "https://auth.openai.com".into(),
            subject_account_id: "acct_direct_lock".into(),
            workspace_id: None,
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        Arc::clone(&singleflight),
        codex_transport.clone(),
    )
    .unwrap();
    assert!(matches!(
        codex_direct.stream_completion(locked_req.clone()).await,
        Err(ProviderError::OfflinePrivacyLockViolation { ref provider_id, .. })
            if provider_id == "direct-codex"
    ));
    assert_eq!(
        codex_transport.refresh_calls.load(Ordering::SeqCst),
        0,
        "Track B Codex connector must reject offline_local_only before refreshing lease"
    );

    let claude_transport = Arc::new(CompliantClaudeCliTransport {
        verify_calls: AtomicUsize::new(0),
    });
    let claude_direct = ClaudeOfficialAcpConnector::register_new(
        ClaudeOfficialAcpConfig {
            connector_id: "direct-claude-acp".into(),
            model_id: "claude-sonnet-4-5".into(),
            model_family: "anthropic-claude".into(),
            issuer: "https://console.anthropic.com".into(),
            subject_account_id: "acct_claude_lock".into(),
            workspace_id: None,
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        singleflight,
        claude_transport.clone(),
    )
    .unwrap();
    assert!(matches!(
        claude_direct.stream_completion(locked_req).await,
        Err(ProviderError::OfflinePrivacyLockViolation { ref provider_id, .. })
            if provider_id == "direct-claude-acp"
    ));
    assert_eq!(
        claude_transport.verify_calls.load(Ordering::SeqCst),
        0,
        "Track B Claude ACP connector must reject offline_local_only before verifying lease"
    );
    assert_eq!(cloud_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn audit_high_06_singleflight_detached_leader_survives_caller_timeout_panic_and_early_401_invalidation() {
    let group = Arc::new(SingleflightRefreshGroup::new());
    let fingerprint = "b3_detached_pkce_acct";

    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let (leader_started_tx, leader_started_rx) = tokio::sync::oneshot::channel::<()>();
    let leader_started_tx = Arc::new(Mutex::new(Some(leader_started_tx)));

    // 1. Launch 1 leader task that gets cancelled after 10ms via `tokio::time::timeout`
    let leader_group = Arc::clone(&group);
    let leader_calls = Arc::clone(&refresh_calls);
    let leader_sig = Arc::clone(&leader_started_tx);
    let leader_handle = tokio::spawn(async move {
        tokio::time::timeout(
            Duration::from_millis(10),
            leader_group.refresh_or_join(fingerprint, 10_000, 5_000, move || async move {
                leader_calls.fetch_add(1, Ordering::SeqCst);
                if let Some(tx) = leader_sig.lock().take() {
                    let _ = tx.send(());
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
                Ok(AuthLease {
                    account_fingerprint: fingerprint.to_string(),
                    session_handle: Zeroizing::new("detached_pkce_lease_gen_1".to_string()),
                    expires_at_epoch_ms: 120_000,
                    generation: 1,
                })
            }),
        )
        .await
    });

    // Deterministically wait for the leader to enter the 40ms refresh before joining 8 followers
    leader_started_rx
        .await
        .expect("leader refresh must start on tokio::spawn");

    let mut follower_handles = Vec::with_capacity(8);
    for _ in 0..8 {
        let g = Arc::clone(&group);
        let calls = Arc::clone(&refresh_calls);
        follower_handles.push(tokio::spawn(async move {
            g.refresh_or_join(fingerprint, 10_000, 5_000, move || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                unreachable!("followers must join the detached leader flight without re-running refresh_fn")
            })
            .await
        }));
    }

    // Leader caller timed out at 10ms and dropped its `refresh_or_join` future mid-refresh!
    let leader_timed_out = leader_handle.await.expect("leader wrapper task join");
    assert!(
        leader_timed_out.is_err(),
        "leader caller must time out at 10ms while 40ms refresh is still in flight"
    );

    // All 8 surviving follower tasks MUST succeed with the fresh `AuthLease` once the 40ms detached task finishes!
    for fh in follower_handles {
        let lease = fh
            .await
            .expect("follower task join")
            .expect("follower must receive fresh lease despite leader caller cancellation");
        assert_eq!(lease.generation, 1);
        assert_eq!(lease.expires_at_epoch_ms, 120_000);
        assert_eq!(&*lease.session_handle, "detached_pkce_lease_gen_1");
    }

    // Detached refresh executed strictly ONCE (`refresh_calls == 1`) and populated the cache!
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        group.cached_lease(fingerprint).map(|l| l.generation),
        Some(1)
    );

    // 2. Verify `JoinError` panic inside `refresh_fn` converts cleanly to `ProviderError::AuthRefreshFailed`
    //    and cleans up `inflight` so subsequent refreshes recover cleanly.
    let panic_fp = "b3_panic_recovery_acct";
    let panic_err = group
        .refresh_or_join(panic_fp, 10_000, 5_000, || async move {
            panic!("simulated OAuth PKCE parser panic");
        })
        .await
        .expect_err("panicking refresh task must map to AuthRefreshFailed");
    assert!(
        matches!(panic_err, ProviderError::AuthRefreshFailed(ref msg) if msg.contains("panicked")),
        "unexpected error for panicked refresh: {panic_err:?}"
    );

    let recovered = group
        .refresh_or_join(panic_fp, 10_000, 5_000, move || async move {
            Ok(AuthLease {
                account_fingerprint: panic_fp.to_string(),
                session_handle: Zeroizing::new("recovered_after_panic".to_string()),
                expires_at_epoch_ms: 90_000,
                generation: 1,
            })
        })
        .await
        .expect("inflight map must be cleaned up after panic so next refresh succeeds");
    assert_eq!(&*recovered.session_handle, "recovered_after_panic");

    // 3. Verify Track B connector calls `SingleflightRefreshGroup::invalidate(&fingerprint)` when
    //    upstream RPC rejects a lease as unauthorized BEFORE `expires_at_epoch_ms`.
    struct RevokingCodexTransport {
        refresh_calls: AtomicUsize,
        reject_generation_one: AtomicBool,
    }

    #[async_trait]
    impl CodexRpcTransport for RevokingCodexTransport {
        async fn refresh_pkce_lease(&self, fp: &str) -> Result<AuthLease, ProviderError> {
            let generation = self.refresh_calls.fetch_add(1, Ordering::SeqCst) as u64 + 1;
            Ok(AuthLease {
                account_fingerprint: fp.to_string(),
                session_handle: Zeroizing::new(format!("codex_lease_gen_{generation}")),
                expires_at_epoch_ms: u64::MAX / 2,
                generation,
            })
        }

        async fn rpc_turn_stream(
            &self,
            lease: &AuthLease,
            _envelope: Value,
        ) -> Result<ProviderStream, ProviderError> {
            if lease.generation == 1 && self.reject_generation_one.swap(false, Ordering::SeqCst) {
                return Err(ProviderError::AuthRefreshFailed(
                    "upstream 401: session revoked prior to expiry".into(),
                ));
            }
            let chunks = vec![
                Ok(CanonicalStreamChunk::MessageStart {
                    message_id: Some("ok_after_invalidation".into()),
                    model: Some("gpt-5".into()),
                    role: CanonicalRole::Assistant,
                }),
                Ok(CanonicalStreamChunk::TextDelta {
                    index: 0,
                    text: format!("served-by-gen-{}", lease.generation),
                }),
                Ok(CanonicalStreamChunk::Finish {
                    reason: FinishReason::Stop,
                }),
            ];
            Ok(Box::pin(tokio_stream::iter(chunks)))
        }

        async fn rpc_ping(&self) -> Result<(), ProviderError> {
            Ok(())
        }
    }

    let registry = DuplicateAuthSnapshotRegistry::new();
    let sf = Arc::new(SingleflightRefreshGroup::new());
    let revoking_transport = Arc::new(RevokingCodexTransport {
        refresh_calls: AtomicUsize::new(0),
        reject_generation_one: AtomicBool::new(true),
    });
    let connector = CodexAppServerConnector::register_new(
        CodexAppServerConfig {
            connector_id: "codex-early-401".into(),
            model_id: "gpt-5".into(),
            model_family: "openai-gpt".into(),
            issuer: "https://auth.openai.com".into(),
            subject_account_id: "acct_revoked_early".into(),
            workspace_id: None,
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        Arc::clone(&sf),
        revoking_transport.clone(),
    )
    .unwrap();

    let req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("ping")],
    );
    let err1 = connector
        .stream_completion(req.clone())
        .await
        .err()
        .expect("revoked gen 1 lease must fail");
    assert!(matches!(err1, ProviderError::AuthRefreshFailed(_)));
    assert!(
        sf.cached_lease(connector.auth_fingerprint()).is_none(),
        "connector must invalidate cached lease when RPC rejects it before expires_at_epoch_ms"
    );

    let stream2 = connector
        .stream_completion(req)
        .await
        .expect("next call must refresh to generation 2 after invalidation");
    let (msg2, _, _) = collect_stream(stream2).await;
    assert_eq!(msg2.plain_text(), "served-by-gen-2");
    assert_eq!(revoking_transport.refresh_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn audit_medium_4_openai_chat_repeated_tool_call_id_across_chunks_preserves_arguments() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async move {
            let sse = concat!(
                "data: {\"id\":\"chatcmpl_repeat\",\"model\":\"glm-4.5\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"deploy_service\",\"arguments\":\"{\\\"env\\\":\"}}]}}]}\n\n",
                "data: {\"id\":\"chatcmpl_repeat\",\"model\":\"glm-4.5\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"arguments\":\"\\\"staging\\\",\"}}]}}]}\n\n",
                "data: {\"id\":\"chatcmpl_repeat\",\"model\":\"glm-4.5\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"arguments\":\"\\\"replicas\\\":3}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                "data: [DONE]\n\n",
            );
            chunked_sse_response(split_arbitrary_packets(sse, 17))
        }),
    );

    let (base_url, _srv) = spawn_axum_server(app).await;
    let provider = OpenAiCompatibleProvider::new(OpenAiCompatibleConfig {
        id: "glm-chat-gateway".into(),
        model_id: "glm-4.5".into(),
        model_family: OpenAiVendor::Glm.default_family().into(),
        base_url,
        wire_mode: OpenAiWireMode::ChatCompletions,
        vendor: OpenAiVendor::Glm,
        cred_id: None,
        secret_resolver: None,
    })
    .unwrap();

    let req = CanonicalRequest::new(
        ModelRole::SessionPrimary,
        vec![CanonicalMessageIR::user_text("Deploy staging with 3 replicas")],
    );

    let mut stream = provider.stream_completion(req).await.unwrap();
    let mut acc = StreamAccumulator::new();
    let mut tool_call_start_count = 0usize;

    while let Some(item) = stream.next().await {
        let chunk = item.expect("SSE chunk ok");
        if matches!(chunk, CanonicalStreamChunk::ToolCallStart { .. }) {
            tool_call_start_count += 1;
        }
        acc.push(chunk);
    }

    let (assistant_msg, _, finish) = acc.finish();
    assert_eq!(
        tool_call_start_count, 1,
        "ToolCallStart must be emitted strictly once per tool call index even when id is echoed on every delta chunk"
    );
    assert_eq!(finish, Some(FinishReason::ToolCalls));
    assert_eq!(
        assistant_msg.parts,
        vec![CanonicalContentPart::ToolCall {
            call_id: "call_1".to_string(),
            name: "deploy_service".to_string(),
            arguments_json: "{\"env\":\"staging\",\"replicas\":3}".to_string(),
        }]
    );
}

#[tokio::test]
async fn layered_secret_resolver_prioritizes_vault_callback_and_falls_back_to_env() {
    let resolver = LayeredSecretResolver::from_fn(|cred_id| match cred_id {
        "providers.openai.api_key" => Some(Zeroizing::new("sk-vault-openai-primary".to_string())),
        "deepseek.api_key" => Some(Zeroizing::new("sk-vault-deepseek".to_string())),
        _ => None,
    })
    .with_env_lookup(|env_name| match env_name {
        "OPENAI_API_KEY" => Some(Zeroizing::new("sk-env-openai-shadowed".to_string())),
        "ANTHROPIC_API_KEY" => Some(Zeroizing::new("sk-ant-from-env".to_string())),
        "GOOGLE_API_KEY" => Some(Zeroizing::new("ai-google-fallback".to_string())),
        "OPENROUTER_API_KEY" => Some(Zeroizing::new("sk-or-from-env".to_string())),
        _ => None,
    });

    // Vault callback wins over OPENAI_API_KEY even when queried under alias `"openai.api_key"`.
    let openai_key = resolver.resolve_secret("openai.api_key").await.unwrap();
    assert_eq!(openai_key.as_str(), "sk-vault-openai-primary");

    // Alias `"providers.deepseek.api_key"` resolves `"deepseek.api_key"` from callback.
    let deepseek_key = resolver
        .resolve_secret("providers.deepseek.api_key")
        .await
        .unwrap();
    assert_eq!(deepseek_key.as_str(), "sk-vault-deepseek");

    // Missing from callback -> falls back cleanly to standard environment variables.
    let anthropic_key = resolver.resolve_secret("anthropic.api_key").await.unwrap();
    assert_eq!(anthropic_key.as_str(), "sk-ant-from-env");

    // `"gemini.api_key"` falls back across `GEMINI_API_KEY` -> `GOOGLE_API_KEY`.
    let gemini_key = resolver.resolve_secret("gemini.api_key").await.unwrap();
    assert_eq!(gemini_key.as_str(), "ai-google-fallback");

    let openrouter_key = resolver.resolve_secret("OPENROUTER_API_KEY").await.unwrap();
    assert_eq!(openrouter_key.as_str(), "sk-or-from-env");

    // Unknown/unconfigured key returns AuthRefreshFailed.
    let missing = resolver.resolve_secret("unknown.vendor.api_key").await;
    assert!(matches!(missing, Err(ProviderError::AuthRefreshFailed(_))));
}

#[cfg(unix)]
#[tokio::test]
async fn codex_and_claude_cli_subprocess_transports_parse_jsonl_and_cleanup_children() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::TempDir::new().unwrap();

    // 1. Mock `codex` shell script handling `--version`, normal `exec --json --skip-git-repo-check`,
    //    error exit, and hang/drop cleanup marker file.
    let codex_pid_file = dir.path().join("codex_hang.pid");
    let codex_script = dir.path().join("mock-codex");
    let codex_body = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "codex 0.1.0-mock"
  exit 0
fi
if [ "$1" = "exec" ] && [ "$2" = "--json" ] && [ "$3" = "--skip-git-repo-check" ]; then
  PROMPT="$4"
  if [ "$PROMPT" = "FAIL_EXIT" ]; then
    echo "simulated upstream failure" >&2
    exit 2
  fi
  if [ "$PROMPT" = "HANG_DROP" ]; then
    echo "$$" > {pid_file:?}
    echo '{{"type":"thread.started","thread_id":"thr_hang","model":"gpt-5-codex"}}'
    echo '{{"type":"agent_message_delta","delta":"first-chunk"}}'
    sleep 30
    exit 0
  fi
  echo '{{"type":"thread.started","thread_id":"thr_1","model":"gpt-5-codex"}}'
  echo '{{"type":"reasoning","delta":"Planning step 1. "}}'
  echo '{{"type":"item.completed","item":{{"id":"msg_1","type":"agent_message","text":"Codex answered: '"$PROMPT"'"}}}}'
  echo '{{"type":"turn.completed","usage":{{"input_tokens":42,"cached_input_tokens":10,"output_tokens":18}}}}'
  exit 0
fi
exit 9
"#,
        pid_file = codex_pid_file
    );
    std::fs::write(&codex_script, codex_body).unwrap();
    std::fs::set_permissions(&codex_script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let codex_transport = Arc::new(
        CodexCliRpcTransport::new()
            .with_binary_path(&codex_script)
            .with_turn_timeout(Duration::from_secs(5)),
    );
    let registry = DuplicateAuthSnapshotRegistry::new();
    let singleflight = Arc::new(SingleflightRefreshGroup::new());
    let codex_connector = CodexAppServerConnector::register_new(
        CodexAppServerConfig {
            connector_id: "codex-cli-primary".to_string(),
            model_id: "gpt-5-codex".to_string(),
            model_family: "openai-gpt".to_string(),
            issuer: "https://auth.openai.com".to_string(),
            subject_account_id: "acct_codex_test".to_string(),
            workspace_id: None,
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        singleflight.clone(),
        codex_transport.clone(),
    )
    .unwrap();

    let mut stream = codex_connector
        .stream_completion(CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::user_text("hello-codex")],
        ))
        .await
        .unwrap();
    let mut acc = StreamAccumulator::new();
    while let Some(item) = stream.next().await {
        acc.push(item.expect("codex chunk ok"));
    }
    let (msg, usage, finish) = acc.finish();
    assert_eq!(finish, Some(FinishReason::Stop));
    assert_eq!(msg.plain_text(), "Codex answered: hello-codex");
    assert_eq!(msg.display_reasoning_blocks(), vec!["Planning step 1. "]);
    assert_eq!(usage.input_tokens, 42);
    assert_eq!(usage.cache_read_tokens, 10);
    assert_eq!(usage.output_tokens, 18);

    // Non-zero exit produces clean ProviderError::Transport.
    let mut fail_stream = codex_transport.stream_turn("FAIL_EXIT").await.unwrap();
    let mut saw_err = false;
    while let Some(item) = fail_stream.next().await {
        if item.is_err() {
            saw_err = true;
            break;
        }
    }
    assert!(saw_err, "non-zero CLI exit must surface ProviderError");

    // Early stream drop kills & reaps the background child process cleanly!
    {
        let mut hang_stream = codex_transport.stream_turn("HANG_DROP").await.unwrap();
        let first = hang_stream.next().await.unwrap().unwrap();
        assert!(matches!(first, CanonicalStreamChunk::MessageStart { .. }));
        let second = hang_stream.next().await.unwrap().unwrap();
        assert!(matches!(second, CanonicalStreamChunk::TextDelta { .. }));
        // Drop `hang_stream` while `sleep 30` is still running in the child shell.
    }

    let pid_text = std::fs::read_to_string(&codex_pid_file).unwrap();
    let child_pid: i32 = pid_text.trim().parse().unwrap();
    let mut reaped = false;
    for _ in 0..40 {
        let status_probe = std::process::Command::new("/bin/kill")
            .args(["-0", &child_pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        if !status_probe.success() {
            reaped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        reaped,
        "dropped CLI stream must kill and reap child PID {child_pid}"
    );

    // 2. Mock `claude` shell script verifying `-p <prompt> --output-format stream-json --verbose`.
    let claude_script = dir.path().join("mock-claude");
    let claude_body = r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "2.0.0 (Claude Code Mock)"
  exit 0
fi
if [ "$1" = "-p" ] && [ "$3" = "--output-format" ] && [ "$4" = "stream-json" ] && [ "$5" = "--verbose" ]; then
  PROMPT="$2"
  echo '{"type":"system","subtype":"init","session_id":"ses_claude_1","model":"claude-sonnet-4-5"}'
  echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Inspecting repo..."}}}'
  echo '{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Claude streaming "}}}'
  echo '{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"reply for '"$PROMPT"'"}}}'
  echo '{"type":"result","subtype":"success","is_error":false,"result":"Claude streaming reply","usage":{"input_tokens":30,"output_tokens":12,"cache_read_input_tokens":5}}'
  exit 0
fi
exit 9
"#;
    std::fs::write(&claude_script, claude_body).unwrap();
    std::fs::set_permissions(&claude_script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let claude_transport = Arc::new(
        ClaudeCliAcpTransport::new()
            .with_binary_path(&claude_script)
            .with_turn_timeout(Duration::from_secs(5)),
    );
    let claude_connector = ClaudeOfficialAcpConnector::register_new(
        ClaudeOfficialAcpConfig {
            connector_id: "claude-cli-primary".to_string(),
            model_id: "claude-sonnet-4-5".to_string(),
            model_family: "anthropic-claude".to_string(),
            issuer: "https://console.anthropic.com".to_string(),
            subject_account_id: "acct_claude_test".to_string(),
            workspace_id: None,
            min_lease_ttl_ms: 5_000,
        },
        &registry,
        singleflight,
        claude_transport,
    )
    .unwrap();

    let mut claude_stream = claude_connector
        .stream_completion(CanonicalRequest::new(
            ModelRole::SessionPrimary,
            vec![CanonicalMessageIR::user_text("task-42")],
        ))
        .await
        .unwrap();
    let mut claude_acc = StreamAccumulator::new();
    while let Some(item) = claude_stream.next().await {
        claude_acc.push(item.expect("claude chunk ok"));
    }
    let (c_msg, c_usage, c_finish) = claude_acc.finish();
    assert_eq!(c_finish, Some(FinishReason::Stop));
    assert_eq!(c_msg.plain_text(), "Claude streaming reply for task-42");
    assert_eq!(c_msg.display_reasoning_blocks(), vec!["Inspecting repo..."]);
    assert_eq!(c_usage.input_tokens, 30);
    assert_eq!(c_usage.output_tokens, 12);
    assert_eq!(c_usage.cache_read_tokens, 5);
}
