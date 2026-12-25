use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    response::{IntoResponse, Response},
};
use futures::{SinkExt, StreamExt};
use jwt_simple::{algorithms::EdDSAPublicKeyLike, common::VerificationOptions};
use serde::Deserialize;
use tokio::sync::mpsc;

use crate::domain::channel::{parse_topic, ClientMessage, ServerMessage, Topic, TopicResponse};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct WsConnectParams {
    /// Optional so that a missing or empty token is answered with 401
    /// rather than a 400 from the query extractor.
    token: Option<String>,
}

/// Claims embedded in the JWT from the Go auth service.
#[derive(Debug, serde::Deserialize)]
struct WsClaims {
    #[serde(default)]
    token_type: String,
}

/// Validate the token and extract user_id.
///
/// Returns `Ok(user_id)` on success.
/// Returns `Err(Response)` with the appropriate HTTP status when validation fails.
///
/// When no key is configured (dev/test) the token is accepted as-is and the
/// legacy `"user_{id}"` format is used as a fallback, so integration tests keep
/// working without a key.
fn validate_token(token: &str, state: &AppState) -> Result<i64, Response> {
    match state.auth_public_key() {
        Some(key) => {
            // Enforce issuer — must match the Go auth service.
            let options = VerificationOptions {
                allowed_issuers: Some(
                    ["opus-casino-auth".to_string()]
                        .into_iter()
                        .collect(),
                ),
                ..Default::default()
            };

            let claims = key
                .verify_token::<WsClaims>(token, Some(options))
                .map_err(|e| {
                    tracing::warn!(error = %e, "JWT validation failed");
                    (axum::http::StatusCode::UNAUTHORIZED, "Invalid token").into_response()
                })?;

            // Reject non-access tokens (e.g. refresh tokens).
            if !claims.custom.token_type.is_empty() && claims.custom.token_type != "access" {
                return Err(
                    (axum::http::StatusCode::UNAUTHORIZED, "Invalid token type").into_response()
                );
            }

            // Subject = user_id (string-encoded bigint), set by Go auth service.
            let user_id: i64 = claims
                .subject
                .as_deref()
                .ok_or_else(|| {
                    (axum::http::StatusCode::UNAUTHORIZED, "Missing subject").into_response()
                })?
                .parse()
                .map_err(|_| {
                    (axum::http::StatusCode::UNAUTHORIZED, "Invalid subject").into_response()
                })?;

            Ok(user_id)
        }

        // No key configured — dev/test only: accept legacy "user_{id}" format.
        None => {
            let user_id = token
                .strip_prefix("user_")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            Ok(user_id)
        }
    }
}

/// WebSocket upgrade handler.
///
/// Both extractors are optional: `WebSocketUpgrade` rejects with 400 when
/// `Connection: upgrade` is absent, and `Query` rejects on bad query strings.
/// Making them optional lets this handler return 401 for a missing token
/// independently of the upgrade check.
pub async fn ws_handler(
    ws: Option<WebSocketUpgrade>,
    State(state): State<AppState>,
    params: Option<Query<WsConnectParams>>,
) -> Response {
    let token_str = params.and_then(|Query(p)| p.token);
    let token = match token_str.as_deref() {
        Some(t) if !t.is_empty() => t,
        _ => {
            return (axum::http::StatusCode::UNAUTHORIZED, "Missing token").into_response();
        }
    };

    let user_id = match validate_token(token, &state) {
        Ok(id) => id,
        Err(resp) => return resp,
    };

    let Some(ws) = ws else {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            "Not a WebSocket upgrade request",
        )
            .into_response();
    };

    // Enforce the global connection cap before the handshake completes.
    let sub_mgr = state.subscription_manager();
    let current = sub_mgr.connection_count();
    let max_conns = state.config().max_connections;
    if current >= max_conns {
        tracing::warn!(current, max_conns, "Connection limit reached");
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "Server at capacity",
        )
            .into_response();
    }

    ws.on_upgrade(move |socket| handle_connection(socket, state, user_id))
}

async fn handle_connection(socket: WebSocket, state: AppState, user_id: i64) {
    let config = state.config();

    let (mut ws_sender, mut ws_receiver) = socket.split();
    let (tx, mut rx) = mpsc::channel::<Message>(config.channel_buffer_size);

    let sub_mgr = state.subscription_manager();
    // Per-connection subscription counter — fixes the bug where
    // total_subscriptions() counted all connections, not just this one.
    let mut conn_sub_count: usize = 0;
    let max_subs = config.max_subscriptions_per_connection;

    // Track connection
    sub_mgr.increment_connections();
    tracing::info!(user_id, "WebSocket connected");

    // Auto-subscribe to user-specific topics (counts against per-connection limit).
    if user_id > 0 {
        sub_mgr.subscribe(Topic::UserBets(user_id), tx.clone());
        sub_mgr.subscribe(Topic::UserBalance(user_id), tx.clone());
        conn_sub_count += 2;
    }

    // Task 1: Forward messages from channel to WebSocket
    let send_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if ws_sender.send(msg).await.is_err() {
                break;
            }
        }
    });

    // Task 2: Read client messages (subscriptions, pings)
    let tx_clone = tx.clone();
    let sub_mgr_clone = sub_mgr.clone();
    let recv_task = tokio::spawn(async move {
        // conn_sub_count is owned by this task — no shared state needed.
        let mut conn_sub_count = conn_sub_count;
        while let Some(Ok(msg)) = ws_receiver.next().await {
            match msg {
                Message::Text(text) => {
                    handle_client_message(
                        &text,
                        &sub_mgr_clone,
                        &tx_clone,
                        user_id,
                        max_subs,
                        &mut conn_sub_count,
                    )
                    .await;
                }
                Message::Ping(data) => {
                    let _ = tx_clone.send(Message::Pong(data)).await;
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });

    // Task 3: Listen for Kafka broadcasts and forward to this client
    let kafka_task = {
        let mut kafka_rx = state.kafka_receiver();
        let tx_clone = tx.clone();
        tokio::spawn(async move {
            while let Ok(msg) = kafka_rx.recv().await {
                // Arc<[u8]> -> Vec<u8>: one copy per client send.
                // The Arc kept a single allocation alive across all broadcast
                // receivers; only this final per-client step copies the bytes.
                let _ = tx_clone.send(Message::Binary(msg.payload.to_vec())).await;
            }
        })
    };

    // Wait for any task to finish (connection close, error, or server shutdown)
    tokio::select! {
        _ = send_task => {}
        _ = recv_task => {}
        _ = kafka_task => {}
    }

    // Cleanup auto-subscribed user topics
    if user_id > 0 {
        sub_mgr.unsubscribe(&Topic::UserBets(user_id), &tx);
        sub_mgr.unsubscribe(&Topic::UserBalance(user_id), &tx);
    }
    sub_mgr.decrement_connections();

    tracing::info!(user_id, "WebSocket disconnected");
}

/// Private (`user_*`) topics are only visible to their owner; market data
/// topics are public.
fn is_topic_visible_to(topic: &Topic, user_id: i64) -> bool {
    match topic {
        Topic::UserBets(id) | Topic::UserBalance(id) => *id == user_id,
        Topic::EventOdds(_) | Topic::EventStats(_) | Topic::SportScores(_) => true,
    }
}

fn send_error(sender: &mpsc::Sender<Message>, code: &'static str, message: &'static str) {
    let _ = sender.try_send(Message::Text(
        serde_json::to_string(&ServerMessage::Error {
            code: code.into(),
            message: message.into(),
        })
        .unwrap_or_default(),
    ));
}

async fn handle_client_message(
    text: &str,
    sub_mgr: &crate::infrastructure::connection_manager::SubscriptionManager,
    sender: &mpsc::Sender<Message>,
    user_id: i64,
    max_subs: usize,
    // Per-connection mutable counter — avoids touching global state for the limit.
    conn_sub_count: &mut usize,
) {
    let msg: ClientMessage = match serde_json::from_str(text) {
        Ok(m) => m,
        Err(_) => {
            send_error(sender, "WS_INVALID_MESSAGE", "Invalid JSON");
            return;
        }
    };

    match msg {
        ClientMessage::Subscribe { topics } => {
            let mut subscribed = Vec::new();

            for topic_req in topics {
                // Per-connection limit — not global.
                if *conn_sub_count >= max_subs {
                    send_error(sender, "WS_SUB_LIMIT", "Subscription limit reached");
                    break;
                }

                if let Some(topic) = parse_topic(&topic_req) {
                    // Never allow a client to subscribe to another user's private streams.
                    if !is_topic_visible_to(&topic, user_id) {
                        tracing::warn!(
                            user_id,
                            topic = %topic,
                            "rejected subscription to foreign topic"
                        );
                        send_error(sender, "WS_FORBIDDEN_TOPIC", "Not your topic");
                        continue;
                    }
                    sub_mgr.subscribe(topic, sender.clone());
                    *conn_sub_count += 1;
                    subscribed.push(TopicResponse {
                        topic_type: topic_req.topic_type,
                        id: topic_req.id,
                    });
                }
            }

            let _ = sender.try_send(Message::Text(
                serde_json::to_string(&ServerMessage::Subscribed { topics: subscribed })
                    .unwrap_or_default(),
            ));
        }
        ClientMessage::Unsubscribe { topics } => {
            let mut unsubscribed = Vec::new();
            for topic_req in topics {
                if let Some(topic) = parse_topic(&topic_req) {
                    if !is_topic_visible_to(&topic, user_id) {
                        send_error(sender, "WS_FORBIDDEN_TOPIC", "Not your topic");
                        continue;
                    }
                    sub_mgr.unsubscribe(&topic, sender);
                    *conn_sub_count = conn_sub_count.saturating_sub(1);
                    unsubscribed.push(TopicResponse {
                        topic_type: topic_req.topic_type,
                        id: topic_req.id,
                    });
                }
            }

            let _ = sender.try_send(Message::Text(
                serde_json::to_string(&ServerMessage::Unsubscribed {
                    topics: unsubscribed,
                })
                .unwrap_or_default(),
            ));
        }
        ClientMessage::Ping => {
            let _ = sender.try_send(Message::Text(
                serde_json::to_string(&ServerMessage::Pong).unwrap_or_default(),
            ));
        }
    }
}
