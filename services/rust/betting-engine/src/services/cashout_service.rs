use rust_decimal::Decimal;
use serde::Serialize;
use tracing::info;

use crate::domain::bet::*;
use crate::domain::odds::calculate_cashout_value;
use crate::errors::AppError;
use crate::repositories::bet_repo::BetRepository;

const CASHOUT_MARGIN: &str = "0.05"; // 5% house margin on cashout

static CASHOUT_MARGIN_DECIMAL: std::sync::LazyLock<rust_decimal::Decimal> =
    std::sync::LazyLock::new(|| rust_decimal::Decimal::try_from(CASHOUT_MARGIN).unwrap());

static CURRENT_ODDS_RATIO: std::sync::LazyLock<rust_decimal::Decimal> =
    std::sync::LazyLock::new(|| rust_decimal::Decimal::try_from("0.80").unwrap());

/// Cashout response — Decimal fields serialised directly as strings via serde,
/// so no `.to_string()` allocation happens at construction time.
#[derive(Debug, Serialize)]
pub struct CashoutResponse {
    pub bet_id: i64,
    #[serde(with = "rust_decimal::serde::str")]
    pub cashout_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub original_stake: Decimal,
    pub status: &'static str,
}

#[derive(Clone)]
pub struct CashoutService {
    bet_repo: BetRepository,
}

impl CashoutService {
    pub fn new(bet_repo: BetRepository) -> Self {
        Self { bet_repo }
    }

    #[tracing::instrument(name = "service.cashout", skip(self), fields(user_id = %user_id, bet_id = %bet_id))]
    pub async fn cashout(
        &self,
        user_id: UserId,
        bet_id: BetId,
    ) -> Result<CashoutResponse, AppError> {
        let bet = self
            .bet_repo
            .get_bet_by_id(bet_id, user_id)
            .await?
            .ok_or_else(|| AppError::NotFound {
                entity: "Bet".into(),
                id: bet_id.to_string(),
            })?;

        if bet.status != BetStatus::Active {
            return Err(AppError::CashoutUnavailable);
        }

        let margin = *CASHOUT_MARGIN_DECIMAL;

        // In production, current_odds would come from odds feed service
        // For now, use a simplified calculation: assume odds dropped by 20%
        let current_odds = bet.combined_odds * *CURRENT_ODDS_RATIO;

        let cashout_value =
            calculate_cashout_value(current_odds, bet.combined_odds, bet.stake, margin);

        if cashout_value <= Decimal::ZERO {
            return Err(AppError::CashoutUnavailable);
        }

        // Transition bet to Cashout status
        let mut tx = self
            .bet_repo
            .pool_ref()
            .begin()
            .await
            .map_err(AppError::Database)?;

        self.bet_repo
            .update_bet_status(
                &mut tx,
                bet_id,
                BetStatus::Active,
                BetStatus::Cashout,
                Some(cashout_value),
            )
            .await
            .map_err(|e| match e {
                sqlx::Error::RowNotFound => AppError::Conflict {
                    reason: "Bet not in active state".into(),
                },
                other => AppError::Database(other),
            })?;

        tx.commit().await.map_err(AppError::Database)?;

        info!(
            bet_id = %bet_id,
            cashout_value = %cashout_value,
            original_stake = %bet.stake,
            "Bet cashed out"
        );

        Ok(CashoutResponse {
            bet_id: bet_id.0,
            cashout_value,
            original_stake: bet.stake,
            status: "cashout",
        })
    }
}
