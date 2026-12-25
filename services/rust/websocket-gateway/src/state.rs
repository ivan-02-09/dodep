use std::sync::Arc;

use tokio::sync::broadcast;

use crate::config::AppConfig;
use crate::infrastructure::connection_manager::SubscriptionManager;
use crate::infrastructure::kafka_consumer::{KafkaBroadcaster, KafkaMessage};

#[derive(Clone)]
pub struct AppState {
    inner: Arc<AppStateInner>,
}

struct AppStateInner {
    config: AppConfig,
    subscription_manager: SubscriptionManager,
    kafka_tx: broadcast::Sender<KafkaMessage>,
    /// Ed25519 public key decoded once at startup.
    /// `None` when `auth_ed25519_public_key` is blank (dev/test only).
    auth_public_key: Option<Arc<jwt_simple::algorithms::Ed25519PublicKey>>,
}

impl AppState {
    pub fn new(config: AppConfig, kafka_broadcaster: KafkaBroadcaster) -> Self {
        use base64::Engine as _;

        let (kafka_tx, _) = broadcast::channel::<KafkaMessage>(4096);
        let subscription_manager = SubscriptionManager::new();

        // Decode the public key once; every clone of AppState shares the Arc.
        let auth_public_key = {
            let b64 = config.auth_ed25519_public_key.trim();
            if b64.is_empty() {
                None
            } else {
                base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .ok()
                    .and_then(|raw| {
                        jwt_simple::algorithms::Ed25519PublicKey::from_bytes(&raw)
                            .ok()
                            .map(Arc::new)
                    })
            }
        };

        // Spawn Kafka consumer task
        let kafka_tx_clone = kafka_tx.clone();
        tokio::spawn(async move {
            kafka_broadcaster.run(kafka_tx_clone).await;
        });

        Self {
            inner: Arc::new(AppStateInner {
                config,
                subscription_manager,
                kafka_tx,
                auth_public_key,
            }),
        }
    }

    pub fn config(&self) -> &AppConfig {
        &self.inner.config
    }

    pub fn subscription_manager(&self) -> &SubscriptionManager {
        &self.inner.subscription_manager
    }

    pub fn kafka_receiver(&self) -> broadcast::Receiver<KafkaMessage> {
        self.inner.kafka_tx.subscribe()
    }

    /// Pre-parsed Ed25519 public key, or `None` if auth is not configured.
    pub fn auth_public_key(&self) -> Option<Arc<jwt_simple::algorithms::Ed25519PublicKey>> {
        self.inner.auth_public_key.clone()
    }
}
