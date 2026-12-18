use crate::cache::CacheManager;
use crate::database::Database;
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::sync::Arc;
use tracing::info;
use uuid::Uuid;

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateProposalRequest {
    pub title: String,
    pub description: Option<String>,
    pub proposal_type: Option<String>,
    pub target_contract: Option<String>,
    pub new_wasm_hash: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProposalResponse {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub proposal_type: String,
    pub target_contract: Option<String>,
    pub new_wasm_hash: Option<String>,
    pub status: String,
    pub created_by: String,
    pub on_chain_id: Option<i64>,
    pub voting_ends_at: Option<String>,
    pub finalized_at: Option<String>,
    pub executed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub votes_for: i64,
    pub votes_against: i64,
    pub votes_abstain: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProposalsListResponse {
    pub proposals: Vec<ProposalResponse>,
    pub total: i64,
}

/// Discrepancy between off-chain database tallies and indexed on-chain events (#2822)
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct GovernanceDiscrepancy {
    pub id: String,
    pub proposal_id: String,
    pub db_votes_for: i64,
    pub chain_votes_for: i64,
    pub db_votes_against: i64,
    pub chain_votes_against: i64,
    pub db_votes_abstain: i64,
    pub chain_votes_abstain: i64,
    pub discrepancy_type: String,
    pub details: Option<String>,
    pub detected_at: String,
    pub resolved: bool,
}

/// Tally reconciliation report comparing DB votes and chain events (#2822)
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReconciliationReport {
    pub proposal_id: String,
    pub db_votes_for: i64,
    pub db_votes_against: i64,
    pub db_votes_abstain: i64,
    pub chain_votes_for: i64,
    pub chain_votes_against: i64,
    pub chain_votes_abstain: i64,
    pub is_reconciled: bool,
    pub discrepancy_note: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CastVoteRequest {
    pub choice: String,
    pub tx_hash: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct VoteResponse {
    pub id: String,
    pub proposal_id: String,
    pub voter_address: String,
    pub choice: String,
    pub tx_hash: Option<String>,
    pub voted_at: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct AddCommentRequest {
    pub content: String,
}

#[derive(Debug, Serialize)]
pub struct CommentResponse {
    pub id: String,
    pub proposal_id: String,
    pub author_address: String,
    pub content: String,
    pub created_at: String,
}

/// Cached proposal tally stored in Redis/in-memory, including the timestamp
/// so callers can compute X-Cache-Age.
#[derive(Debug, Serialize, Deserialize)]
struct CachedProposal {
    data: ProposalResponse,
    cached_at_unix: i64,
}

const TALLY_TTL_ACTIVE_SECS: usize = 30;
const TALLY_TTL_DEFAULT_SECS: usize = 300;

pub struct GovernanceService {
    db: Arc<Database>,
    cache: Arc<CacheManager>,
}

impl GovernanceService {
    #[must_use]
    pub fn new(db: Arc<Database>, cache: Arc<CacheManager>) -> Self {
        Self { db, cache }
    }

    fn tally_cache_key(proposal_id: &str) -> String {
        format!("governance:tally:{proposal_id}")
    }

    fn tally_ttl(status: &str) -> usize {
        if status == "active" {
            TALLY_TTL_ACTIVE_SECS
        } else {
            TALLY_TTL_DEFAULT_SECS
        }
    }

    /// Returns `(proposal, cache_age_secs)`. `cache_age_secs` is `None` on a
    /// cache miss (the value was just fetched from the DB).
    pub async fn get_proposal_cached(&self, id: &str) -> Result<(ProposalResponse, Option<u64>)> {
        let key = Self::tally_cache_key(id);

        if let Ok(Some(cached)) = self.cache.get::<CachedProposal>(&key).await {
            let age = (Utc::now().timestamp() - cached.cached_at_unix).max(0) as u64;
            return Ok((cached.data, Some(age)));
        }

        let proposal = self.get_proposal(id).await?;
        let ttl = Self::tally_ttl(&proposal.status);
        let entry = CachedProposal {
            cached_at_unix: Utc::now().timestamp(),
            data: proposal,
        };
        let _ = self.cache.set(&key, &entry, ttl).await;
        Ok((entry.data, None))
    }

    /// Delete the cached tally for a proposal so the next request re-fetches
    /// from the database.
    pub async fn invalidate_proposal_cache(&self, proposal_id: &str) -> Result<()> {
        let key = Self::tally_cache_key(proposal_id);
        self.cache.delete(&key).await?;
        info!("Invalidated tally cache for proposal {}", proposal_id);
        Ok(())
    }

    pub async fn create_proposal(
        &self,
        creator: &str,
        request: CreateProposalRequest,
    ) -> Result<ProposalResponse> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let proposal_type = request
            .proposal_type
            .unwrap_or_else(|| "contract_upgrade".to_string());

        sqlx::query(
            r"
            INSERT INTO governance_proposals
            (id, title, description, proposal_type, target_contract, new_wasm_hash, status, created_by, created_at, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, 'draft', ?, ?, ?)
            ",
        )
        .bind(&id)
        .bind(&request.title)
        .bind(&request.description)
        .bind(&proposal_type)
        .bind(&request.target_contract)
        .bind(&request.new_wasm_hash)
        .bind(creator)
        .bind(&now)
        .bind(&now)
        .execute(self.db.pool())
        .await
        .context("Failed to create proposal")?;

        info!("Created governance proposal {} by {}", id, creator);

        Ok(ProposalResponse {
            id,
            title: request.title,
            description: request.description,
            proposal_type,
            target_contract: request.target_contract,
            new_wasm_hash: request.new_wasm_hash,
            status: "draft".to_string(),
            created_by: creator.to_string(),
            on_chain_id: None,
            voting_ends_at: None,
            finalized_at: None,
            executed_at: None,
            created_at: now.clone(),
            updated_at: now,
            votes_for: 0,
            votes_against: 0,
            votes_abstain: 0,
        })
    }

    pub async fn activate_proposal(
        &self,
        proposal_id: &str,
        voting_duration_secs: i64,
    ) -> Result<ProposalResponse> {
        let now = Utc::now();
        let voting_ends_at = now + chrono::Duration::seconds(voting_duration_secs);
        let now_str = now.to_rfc3339();
        let voting_ends_str = voting_ends_at.to_rfc3339();

        let result = sqlx::query(
            r"
            UPDATE governance_proposals
            SET status = 'active', voting_ends_at = ?, updated_at = ?
            WHERE id = ? AND status = 'draft'
            ",
        )
        .bind(&voting_ends_str)
        .bind(&now_str)
        .bind(proposal_id)
        .execute(self.db.pool())
        .await
        .context("Failed to activate proposal")?;

        if result.rows_affected() == 0 {
            return Err(anyhow!("Proposal not found or not in draft status"));
        }

        info!("Activated governance proposal {}", proposal_id);
        let _ = self.invalidate_proposal_cache(proposal_id).await;
        self.get_proposal(proposal_id).await
    }

    pub async fn list_proposals(
        &self,
        status: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<ProposalsListResponse> {
        let (rows, total) = if let Some(status) = status {
            let rows = sqlx::query(
                r"
                SELECT p.*,
                    COALESCE(SUM(CASE WHEN v.choice = 'for' THEN 1 ELSE 0 END), 0) as votes_for,
                    COALESCE(SUM(CASE WHEN v.choice = 'against' THEN 1 ELSE 0 END), 0) as votes_against,
                    COALESCE(SUM(CASE WHEN v.choice = 'abstain' THEN 1 ELSE 0 END), 0) as votes_abstain
                FROM governance_proposals p
                LEFT JOIN governance_votes v ON p.id = v.proposal_id
                WHERE p.status = ?
                GROUP BY p.id
                ORDER BY p.created_at DESC, p.id ASC
                LIMIT ? OFFSET ?
                ",
            )
            .bind(status)
            .bind(limit)
            .bind(offset)
            .fetch_all(self.db.pool())
            .await
            .context("Failed to list proposals")?;

            let total: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM governance_proposals WHERE status = ?")
                    .bind(status)
                    .fetch_one(self.db.pool())
                    .await
                    .context("Failed to count proposals")?;

            (rows, total)
        } else {
            let rows = sqlx::query(
                r"
                SELECT p.*,
                    COALESCE(SUM(CASE WHEN v.choice = 'for' THEN 1 ELSE 0 END), 0) as votes_for,
                    COALESCE(SUM(CASE WHEN v.choice = 'against' THEN 1 ELSE 0 END), 0) as votes_against,
                    COALESCE(SUM(CASE WHEN v.choice = 'abstain' THEN 1 ELSE 0 END), 0) as votes_abstain
                FROM governance_proposals p
                LEFT JOIN governance_votes v ON p.id = v.proposal_id
                GROUP BY p.id
                ORDER BY p.created_at DESC, p.id ASC
                LIMIT ? OFFSET ?
                ",
            )
            .bind(limit)
            .bind(offset)
            .fetch_all(self.db.pool())
            .await
            .context("Failed to list proposals")?;

            let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM governance_proposals")
                .fetch_one(self.db.pool())
                .await
                .context("Failed to count proposals")?;

            (rows, total)
        };

        let proposals = rows
            .iter()
            .map(proposal_from_row)
            .collect::<Result<Vec<_>>>()?;

        Ok(ProposalsListResponse { proposals, total })
    }

    pub async fn get_proposal(&self, id: &str) -> Result<ProposalResponse> {
        let row = sqlx::query(
            r"
            SELECT p.*,
                COALESCE(SUM(CASE WHEN v.choice = 'for' THEN 1 ELSE 0 END), 0) as votes_for,
                COALESCE(SUM(CASE WHEN v.choice = 'against' THEN 1 ELSE 0 END), 0) as votes_against,
                COALESCE(SUM(CASE WHEN v.choice = 'abstain' THEN 1 ELSE 0 END), 0) as votes_abstain
            FROM governance_proposals p
            LEFT JOIN governance_votes v ON p.id = v.proposal_id
            WHERE p.id = ?
            GROUP BY p.id
            ",
        )
        .bind(id)
        .fetch_one(self.db.pool())
        .await
        .context("Proposal not found")?;

        proposal_from_row(&row)
    }

    pub async fn cast_vote(
        &self,
        proposal_id: &str,
        voter_address: &str,
        request: CastVoteRequest,
    ) -> Result<VoteResponse> {
        // Run the active-status check and the vote insert in a single
        // transaction to prevent a race where the proposal is closed between
        // the check and the insert.
        let mut tx = self.db.pool().begin().await?;

        let status: String =
            sqlx::query_scalar("SELECT status FROM governance_proposals WHERE id = ?")
                .bind(proposal_id)
                .fetch_one(&mut *tx)
                .await
                .context("Proposal not found")?;

        if status != "active" {
            return Err(anyhow!("Proposal is not active for voting"));
        }

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        sqlx::query(
            r"
            INSERT INTO governance_votes (id, proposal_id, voter_address, choice, tx_hash, voted_at)
            VALUES (?, ?, ?, ?, ?, ?)
            ",
        )
        .bind(&id)
        .bind(proposal_id)
        .bind(voter_address)
        .bind(&request.choice)
        .bind(&request.tx_hash)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .context("Failed to cast vote (may have already voted)")?;

        tx.commit().await?;

        // Tallies are cached; a new vote must not be hidden behind a stale entry.
        let _ = self.invalidate_proposal_cache(proposal_id).await;

        info!(
            "Vote cast on proposal {} by {}: {}",
            proposal_id, voter_address, request.choice
        );

        Ok(VoteResponse {
            id,
            proposal_id: proposal_id.to_string(),
            voter_address: voter_address.to_string(),
            choice: request.choice,
            tx_hash: request.tx_hash,
            voted_at: now,
        })
    }

    pub async fn get_votes(&self, proposal_id: &str, limit: i64) -> Result<Vec<VoteResponse>> {
        let rows = sqlx::query(
            r"
            SELECT id, proposal_id, voter_address, choice, tx_hash, voted_at
            FROM governance_votes
            WHERE proposal_id = ?
            ORDER BY voted_at DESC
            LIMIT ?
            ",
        )
        .bind(proposal_id)
        .bind(limit)
        .fetch_all(self.db.pool())
        .await
        .context("Failed to fetch votes")?;

        let mut votes = Vec::new();
        for row in rows {
            votes.push(VoteResponse {
                id: row.try_get::<String, _>("id")?,
                proposal_id: row.try_get::<String, _>("proposal_id")?,
                voter_address: row.try_get::<String, _>("voter_address")?,
                choice: row.try_get::<String, _>("choice")?,
                tx_hash: row.try_get("tx_hash").ok(),
                voted_at: row.try_get::<String, _>("voted_at")?,
            });
        }

        Ok(votes)
    }

    pub async fn has_voted(&self, proposal_id: &str, voter_address: &str) -> Result<bool> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM governance_votes WHERE proposal_id = ? AND voter_address = ?",
        )
        .bind(proposal_id)
        .bind(voter_address)
        .fetch_one(self.db.pool())
        .await
        .context("Failed to check vote status")?;

        Ok(count > 0)
    }

    pub async fn add_comment(
        &self,
        proposal_id: &str,
        author: &str,
        request: AddCommentRequest,
    ) -> Result<CommentResponse> {
        // Verify proposal exists
        let _: String = sqlx::query_scalar("SELECT id FROM governance_proposals WHERE id = ?")
            .bind(proposal_id)
            .fetch_one(self.db.pool())
            .await
            .context("Proposal not found")?;

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        sqlx::query(
            r"
            INSERT INTO governance_comments (id, proposal_id, author_address, content, created_at)
            VALUES (?, ?, ?, ?, ?)
            ",
        )
        .bind(&id)
        .bind(proposal_id)
        .bind(author)
        .bind(&request.content)
        .bind(&now)
        .execute(self.db.pool())
        .await
        .context("Failed to add comment")?;

        info!("Comment added to proposal {} by {}", proposal_id, author);

        Ok(CommentResponse {
            id,
            proposal_id: proposal_id.to_string(),
            author_address: author.to_string(),
            content: request.content,
            created_at: now,
        })
    }

    pub async fn get_comments(
        &self,
        proposal_id: &str,
        limit: i64,
    ) -> Result<Vec<CommentResponse>> {
        let rows = sqlx::query(
            r"
            SELECT id, proposal_id, author_address, content, created_at
            FROM governance_comments
            WHERE proposal_id = ?
            ORDER BY created_at DESC
            LIMIT ?
            ",
        )
        .bind(proposal_id)
        .bind(limit)
        .fetch_all(self.db.pool())
        .await
        .context("Failed to fetch comments")?;

        let mut comments = Vec::new();
        for row in rows {
            comments.push(CommentResponse {
                id: row.try_get::<String, _>("id")?,
                proposal_id: row.try_get::<String, _>("proposal_id")?,
                author_address: row.try_get::<String, _>("author_address")?,
                content: row.try_get::<String, _>("content")?,
                created_at: row.try_get::<String, _>("created_at")?,
            });
        }

        Ok(comments)
    }

    pub async fn update_status(&self, proposal_id: &str, status: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();

        let result =
            sqlx::query("UPDATE governance_proposals SET status = ?, updated_at = ? WHERE id = ?")
                .bind(status)
                .bind(&now)
                .bind(proposal_id)
                .execute(self.db.pool())
                .await
                .context("Failed to update proposal status")?;

        if result.rows_affected() == 0 {
            return Err(anyhow!("Proposal not found"));
        }

        info!("Updated proposal {} status to {}", proposal_id, status);
        let _ = self.invalidate_proposal_cache(proposal_id).await;
        Ok(())
    }

    // ========================================================================
    // On-Chain Event Indexing & Tally Reconciliation (#2822)
    // ========================================================================

    /// Index an on-chain vote event into governance_chain_events
    pub async fn index_chain_vote_event(
        &self,
        proposal_id: &str,
        voter: &str,
        choice: &str,
        weight: i64,
        ledger: i64,
        tx_hash: Option<&str>,
    ) -> Result<()> {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query(
            r"
            INSERT INTO governance_chain_events (
                id, proposal_id, event_type, voter_address, choice, weight, ledger_sequence, tx_hash, recorded_at
            )
            VALUES (?, ?, 'vote_cast', ?, ?, ?, ?, ?, CURRENT_TIMESTAMP)
            ",
        )
        .bind(&id)
        .bind(proposal_id)
        .bind(voter)
        .bind(choice)
        .bind(weight)
        .bind(ledger)
        .bind(tx_hash)
        .execute(self.db.pool())
        .await?;

        let _ = self.invalidate_proposal_cache(proposal_id).await;
        Ok(())
    }

    /// Compute votes for, against, and abstain directly from indexed chain events
    pub async fn compute_tallies_from_chain_events(
        &self,
        proposal_id: &str,
    ) -> Result<(i64, i64, i64)> {
        let rows = sqlx::query(
            r"
            SELECT choice, SUM(weight) as total_weight
            FROM (
                SELECT voter_address, choice, weight,
                       ROW_NUMBER() OVER(PARTITION BY voter_address ORDER BY ledger_sequence DESC, recorded_at DESC) as rn
                FROM governance_chain_events
                WHERE proposal_id = ? AND event_type = 'vote_cast'
            ) latest_votes
            WHERE rn = 1
            GROUP BY choice
            ",
        )
        .bind(proposal_id)
        .fetch_all(self.db.pool())
        .await?;

        let mut votes_for = 0i64;
        let mut votes_against = 0i64;
        let mut votes_abstain = 0i64;

        for r in rows {
            let choice: String = r.get("choice");
            let weight: i64 = r.get("total_weight");
            match choice.to_lowercase().as_str() {
                "for" | "yes" => votes_for += weight,
                "against" | "no" => votes_against += weight,
                "abstain" => votes_abstain += weight,
                _ => {}
            }
        }

        Ok((votes_for, votes_against, votes_abstain))
    }

    /// Reconcile DB vote tallies against on-chain event tallies (#2822)
    pub async fn reconcile_proposal(&self, proposal_id: &str) -> Result<ReconciliationReport> {
        let proposal = self.get_proposal(proposal_id).await?;
        let (chain_for, chain_against, chain_abstain) =
            self.compute_tallies_from_chain_events(proposal_id).await?;

        let db_for = proposal.votes_for;
        let db_against = proposal.votes_against;
        let db_abstain = proposal.votes_abstain;

        let has_chain_events = chain_for > 0 || chain_against > 0 || chain_abstain > 0;
        let is_reconciled = if has_chain_events {
            db_for == chain_for && db_against == chain_against && db_abstain == chain_abstain
        } else {
            true // No chain events to conflict with
        };

        let mut discrepancy_note = None;

        if !is_reconciled {
            let note = format!(
                "Tally mismatch for proposal {}: DB (for={}, against={}) vs Chain (for={}, against={})",
                proposal_id, db_for, db_against, chain_for, chain_against
            );
            discrepancy_note = Some(note.clone());

            let disc_id = uuid::Uuid::new_v4().to_string();
            sqlx::query(
                r"
                INSERT INTO governance_reconciliation_discrepancies (
                    id, proposal_id, db_votes_for, chain_votes_for, db_votes_against, chain_votes_against,
                    db_votes_abstain, chain_votes_abstain, discrepancy_type, details, detected_at, resolved
                )
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'tally_mismatch', ?, CURRENT_TIMESTAMP, 0)
                ",
            )
            .bind(&disc_id)
            .bind(proposal_id)
            .bind(db_for)
            .bind(chain_for)
            .bind(db_against)
            .bind(chain_against)
            .bind(db_abstain)
            .bind(chain_abstain)
            .bind(&note)
            .execute(self.db.pool())
            .await?;
        }

        Ok(ReconciliationReport {
            proposal_id: proposal_id.to_string(),
            db_votes_for: db_for,
            db_votes_against: db_against,
            db_votes_abstain: db_abstain,
            chain_votes_for: chain_for,
            chain_votes_against: chain_against,
            chain_votes_abstain: chain_abstain,
            is_reconciled,
            discrepancy_note,
        })
    }

    /// Retrieve reconciliation discrepancies for admin dashboard (#2822)
    pub async fn get_reconciliation_discrepancies(
        &self,
        limit: i64,
    ) -> Result<Vec<GovernanceDiscrepancy>> {
        let rows = sqlx::query_as::<_, GovernanceDiscrepancy>(
            r"
            SELECT id, proposal_id, db_votes_for, chain_votes_for, db_votes_against, chain_votes_against,
                   db_votes_abstain, chain_votes_abstain, discrepancy_type, details, detected_at, resolved
            FROM governance_reconciliation_discrepancies
            ORDER BY detected_at DESC
            LIMIT ?
            ",
        )
        .bind(limit)
        .fetch_all(self.db.pool())
        .await?;

        Ok(rows)
    }
}

fn proposal_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<ProposalResponse> {
    Ok(ProposalResponse {
        id: row.try_get::<String, _>("id")?,
        title: row.try_get::<String, _>("title")?,
        description: row.try_get("description").ok(),
        proposal_type: row
            .try_get::<String, _>("proposal_type")
            .unwrap_or_else(|_| "contract_upgrade".to_string()),
        target_contract: row.try_get("target_contract").ok(),
        new_wasm_hash: row.try_get("new_wasm_hash").ok(),
        status: row
            .try_get::<String, _>("status")
            .unwrap_or_else(|_| "draft".to_string()),
        created_by: row.try_get::<String, _>("created_by")?,
        on_chain_id: row.try_get("on_chain_id").ok(),
        voting_ends_at: row.try_get("voting_ends_at").ok(),
        finalized_at: row.try_get("finalized_at").ok(),
        executed_at: row.try_get("executed_at").ok(),
        created_at: row.try_get::<String, _>("created_at")?,
        updated_at: row.try_get::<String, _>("updated_at")?,
        votes_for: row.try_get::<i64, _>("votes_for").unwrap_or(0),
        votes_against: row.try_get::<i64, _>("votes_against").unwrap_or(0),
        votes_abstain: row.try_get::<i64, _>("votes_abstain").unwrap_or(0),
    })
}
