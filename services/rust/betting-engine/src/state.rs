use std::sync::Arc;

use crate::config::AppConfig;
use crate::events::EventProducer;
use crate::repositories::bet_repo::BetRepository;
use crate::services::bet_service::BetService;
use crate::services::cashout_service::CashoutService;
use crate::services::settlement_service::SettlementService;

#[derive(Clone)]
pub struct AppState {
    inner: Arc<AppStateInner>,
}

struct AppStateInner {
    config: AppConfig,
    db_pool: sqlx::PgPool,
    bet_service: BetService,
    cashout_service: CashoutService,
    settlement_service: SettlementService,
    event_producer: Option<EventProducer>,
    /// Ed25519 public key decoded once at startup, reused on every request.
    /// `None` when `auth_ed25519_public_key` is blank (auth not configured).
    auth_public_key: Option<Arc<jwt_simple::algorithms::Ed25519PublicKey>>,
}

impl AppState {
    pub fn new(config: AppConfig, db_pool: sqlx::PgPool) -> Self {
        use base64::Engine as _;

        let bet_repo = BetRepository::new(db_pool.clone());
        let bet_service = BetService::new(bet_repo.clone());
        let cashout_service = CashoutService::new(bet_repo.clone());
        let settlement_service = SettlementService::new(bet_repo);

        let event_producer = EventProducer::new(&config.redpanda_brokers).ok();

        // Decode the public key once; every auth middleware clone shares the Arc.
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

        Self {
            inner: Arc::new(AppStateInner {
                config,
                db_pool,
                bet_service,
                cashout_service,
                settlement_service,
                event_producer,
                auth_public_key,
            }),
        }
    }

    pub fn config(&self) -> &AppConfig {
        &self.inner.config
    }

    pub fn db_pool(&self) -> &sqlx::PgPool {
        &self.inner.db_pool
    }

    pub fn bet_service(&self) -> &BetService {
        &self.inner.bet_service
    }

    pub fn cashout_service(&self) -> &CashoutService {
        &self.inner.cashout_service
    }

    pub fn settlement_service(&self) -> &SettlementService {
        &self.inner.settlement_service
    }

    pub fn event_producer(&self) -> Option<&EventProducer> {
        self.inner.event_producer.as_ref()
    }

    /// Pre-parsed Ed25519 public key, or `None` if auth is not configured.
    pub fn auth_public_key(
        &self,
    ) -> Option<Arc<jwt_simple::algorithms::Ed25519PublicKey>> {
        self.inner.auth_public_key.clone()
    }

    /// The shared `BetRepository`, so additional transports can build their own
    /// service instances without opening a second connection pool.
    pub fn bet_repository(&self) -> BetRepository {
        BetRepository::new(self.inner.db_pool.clone())
    }
}
