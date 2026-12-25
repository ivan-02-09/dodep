use chrono::Utc;
use rdkafka::config::ClientConfig;
use rdkafka::producer::{FutureProducer, FutureRecord};
use rdkafka::util::Timeout;
use serde::Serialize;
use tracing::{error, info};

#[derive(Clone)]
pub struct EventProducer {
    producer: FutureProducer,
}

#[derive(Debug, Serialize)]
pub struct BetPlacedEvent {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub event_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub timestamp: String,
    pub user_id: i64,
    pub bet_id: i64,
    pub bet_type: String,
    pub stake: String,
    pub odds: String,
    pub potential_win: String,
    pub currency: String,
}

#[derive(Debug, Serialize)]
pub struct BetSettledEvent {
    pub event_id: String,
    pub timestamp: String,
    pub user_id: i64,
    pub bet_id: i64,
    pub result: String,
    pub actual_win: String,
}

impl EventProducer {
    pub fn new(brokers: &str) -> Result<Self, String> {
        let producer: FutureProducer = ClientConfig::new()
            .set("bootstrap.servers", brokers)
            .set("message.timeout.ms", "5000")
            .set("acks", "all")
            .set("enable.idempotence", "true")
            .set("compression.type", "zstd")
            .set("linger.ms", "5")
            .set("batch.size", "65536")
            .set("retries", "3")
            .create()
            .map_err(|e| format!("Failed to create Kafka producer: {e}"))?;

        Ok(Self { producer })
    }

    pub async fn publish_bet_placed(&self, placed: BetPlacedEvent) {
        let user_id = placed.user_id;
        let bet_id = placed.bet_id;

        let event = BetPlacedEvent {
            event_id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            ..placed
        };

        let payload = serde_json::to_vec(&event).unwrap_or_default();
        // itoa: formats i64 to stack buffer, no heap alloc for the Kafka key.
        let key = itoa::Buffer::new().format(user_id).to_owned();

        let record = FutureRecord::to("bets.bet.placed")
            .key(&key)
            .payload(&payload);

        match self.producer.send(record, Timeout::Never).await {
            Ok(_) => info!(
                topic = "bets.bet.placed",
                bet_id = bet_id,
                "Event published"
            ),
            Err((e, _)) => error!(
                topic = "bets.bet.placed",
                error = %e,
                "Failed to publish event"
            ),
        }
    }

    pub async fn publish_bet_settled(
        &self,
        user_id: i64,
        bet_id: i64,
        result: &str,
        actual_win: &str,
    ) {
        let event = BetSettledEvent {
            event_id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            user_id,
            bet_id,
            result: result.to_owned(),
            actual_win: actual_win.to_owned(),
        };

        let payload = serde_json::to_vec(&event).unwrap_or_default();
        // Reuse a stack-formatted key instead of a heap String.
        let key = itoa::Buffer::new().format(user_id).to_owned();

        let record = FutureRecord::to("bets.bet.settled")
            .key(&key)
            .payload(&payload);

        match self.producer.send(record, Timeout::Never).await {
            Ok(_) => info!(
                topic = "bets.bet.settled",
                bet_id = bet_id,
                result = result,
                "Event published"
            ),
            Err((e, _)) => error!(
                topic = "bets.bet.settled",
                error = %e,
                "Failed to publish event"
            ),
        }
    }

    pub async fn publish_bet_voided(&self, user_id: i64, bet_id: i64) {
        let event = BetSettledEvent {
            event_id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            user_id,
            bet_id,
            result: "void".to_owned(),
            actual_win: "0".to_owned(),
        };

        let payload = serde_json::to_vec(&event).unwrap_or_default();
        let key = itoa::Buffer::new().format(user_id).to_owned();

        let record = FutureRecord::to("bets.bet.settled")
            .key(&key)
            .payload(&payload);

        match self.producer.send(record, Timeout::Never).await {
            Ok(_) => info!(
                topic = "bets.bet.settled",
                bet_id = bet_id,
                "Void event published"
            ),
            Err((e, _)) => {
                error!(topic = "bets.bet.settled", error = %e, "Failed to publish void event")
            }
        }
    }
}
