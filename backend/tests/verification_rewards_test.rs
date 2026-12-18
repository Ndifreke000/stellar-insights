use anyhow::Result;
use axum::{
    body::to_bytes,
    extract::{Path, Query, State},
    response::IntoResponse,
    Extension, Json,
};
use payraider_backend::api::verification_rewards::{
    self, LeaderboardQuery, ReviewQueueQuery, VerificationsQuery,
};
use payraider_backend::auth::Sep10User;
use payraider_backend::database::Database;
use payraider_backend::services::verification_rewards::{
    VerificationRewardsService, VerifySnapshotRequest,
};
use serde_json::Value;
use sqlx::SqlitePool;
use std::sync::Arc;
use uuid::Uuid;

async fn setup_test_db() -> Result<SqlitePool> {
    let pool = SqlitePool::connect(":memory:").await?;

    sqlx::query(
        r#"
        CREATE TABLE users (
            id TEXT PRIMARY KEY,
            username TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT '2000-01-01 00:00:00',
            updated_at TEXT NOT NULL DEFAULT '2000-01-01 00:00:00'
        )
        "#,
    )
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE snapshots (
            id TEXT PRIMARY KEY,
            entity_id TEXT NOT NULL,
            entity_type TEXT NOT NULL,
            data TEXT NOT NULL,
            hash TEXT,
            epoch INTEGER,
            timestamp TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )
        "#,
    )
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE snapshot_verifications (
            id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            snapshot_id TEXT NOT NULL,
            epoch INTEGER NOT NULL,
            submitted_hash TEXT NOT NULL,
            expected_hash TEXT NOT NULL,
            is_match BOOLEAN NOT NULL,
            reward_points INTEGER DEFAULT 0,
            verified_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE,
            FOREIGN KEY (snapshot_id) REFERENCES snapshots(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE user_rewards (
            user_id TEXT PRIMARY KEY,
            total_points INTEGER DEFAULT 0,
            successful_verifications INTEGER DEFAULT 0,
            failed_verifications INTEGER DEFAULT 0,
            last_verification_at DATETIME,
            created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&pool)
    .await?;

    for index_sql in [
        "CREATE INDEX idx_verifications_user ON snapshot_verifications(user_id)",
        "CREATE INDEX idx_verifications_snapshot ON snapshot_verifications(snapshot_id)",
        "CREATE INDEX idx_verifications_epoch ON snapshot_verifications(epoch DESC)",
        "CREATE INDEX idx_verifications_verified_at ON snapshot_verifications(verified_at DESC)",
        "CREATE INDEX idx_user_rewards_points ON user_rewards(total_points DESC)",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_snapshot_verifications_epoch_user ON snapshot_verifications(epoch, user_id)",
    ] {
        sqlx::query(index_sql).execute(&pool).await?;
    }

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS verifier_account_clusters (
            user_id TEXT PRIMARY KEY,
            cluster_id TEXT NOT NULL,
            funding_account TEXT,
            risk_score REAL NOT NULL DEFAULT 0.0,
            created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS cluster_reward_caps (
            cluster_id TEXT PRIMARY KEY,
            daily_reward_cap INTEGER NOT NULL DEFAULT 100,
            current_day_rewards INTEGER NOT NULL DEFAULT 0,
            last_reset_date TEXT NOT NULL DEFAULT (DATE('now'))
        );
        CREATE TABLE IF NOT EXISTS verification_review_queue (
            id TEXT PRIMARY KEY,
            verification_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            snapshot_id TEXT NOT NULL,
            epoch INTEGER NOT NULL,
            cluster_id TEXT,
            reason TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            reviewed_at DATETIME,
            reviewed_by TEXT
        );
        "#,
    )
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        CREATE VIEW verification_leaderboard AS
        SELECT
            u.id,
            u.username,
            ur.total_points,
            ur.successful_verifications,
            ur.failed_verifications,
            CAST(ur.successful_verifications AS REAL) /
                NULLIF(ur.successful_verifications + ur.failed_verifications, 0) * 100 AS success_rate,
            ur.last_verification_at
        FROM users u
        INNER JOIN user_rewards ur ON u.id = ur.user_id
        ORDER BY ur.total_points DESC
        "#,
    )
    .execute(&pool)
    .await?;

    Ok(pool)
}

async fn create_test_user(pool: &SqlitePool, user_id: &str) -> Result<()> {
    create_test_user_with_created_at(pool, user_id, "2000-01-01 00:00:00").await
}

async fn create_test_user_with_created_at(
    pool: &SqlitePool,
    user_id: &str,
    created_at: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO users (id, username, created_at) VALUES (?, ?, ?)")
        .bind(user_id)
        .bind(format!("user_{}", user_id))
        .bind(created_at)
        .execute(pool)
        .await?;
    Ok(())
}

async fn create_test_snapshot(
    pool: &SqlitePool,
    snapshot_id: &str,
    hash: &str,
    epoch: i64,
) -> Result<()> {
    create_test_snapshot_with_created_at(
        pool,
        snapshot_id,
        hash,
        epoch,
        &chrono::Utc::now().to_rfc3339(),
    )
    .await
}

async fn create_test_snapshot_with_created_at(
    pool: &SqlitePool,
    snapshot_id: &str,
    hash: &str,
    epoch: i64,
    created_at: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO snapshots (id, entity_id, entity_type, data, hash, epoch, timestamp, created_at) 
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(snapshot_id)
    .bind("test-entity")
    .bind("test")
    .bind("{}")
    .bind(hash)
    .bind(epoch)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(created_at)
    .execute(pool)
    .await?;
    Ok(())
}

fn sep10_user(account: &str) -> Extension<Sep10User> {
    Extension(Sep10User {
        account: account.to_string(),
        client_domain: None,
    })
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body");
    serde_json::from_slice(&bytes).expect("response JSON")
}

async fn setup_api_service() -> Result<(SqlitePool, Arc<VerificationRewardsService>)> {
    let pool = setup_test_db().await?;
    let service = Arc::new(VerificationRewardsService::new(Arc::new(Database::new(
        pool.clone(),
    ))));
    Ok((pool, service))
}

#[tokio::test]
async fn test_successful_verification() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "test-user-1";
    let snapshot_id = Uuid::new_v4().to_string();
    let hash = "abc123def456";

    create_test_user(&pool, user_id).await?;
    create_test_snapshot(&pool, &snapshot_id, hash, 1).await?;

    let request = VerifySnapshotRequest {
        snapshot_id: snapshot_id.clone(),
        submitted_hash: hash.to_string(),
    };

    let response = service.verify_and_reward(user_id, request).await?;

    assert!(response.is_match);
    assert!(response.reward_points >= 10); // Base reward
    assert_eq!(response.total_points, response.reward_points);

    Ok(())
}

#[tokio::test]
async fn test_failed_verification() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "test-user-2";
    let snapshot_id = Uuid::new_v4().to_string();
    let correct_hash = "abc123def456";
    let wrong_hash = "wrong_hash";

    create_test_user(&pool, user_id).await?;
    create_test_snapshot(&pool, &snapshot_id, correct_hash, 1).await?;

    let request = VerifySnapshotRequest {
        snapshot_id: snapshot_id.clone(),
        submitted_hash: wrong_hash.to_string(),
    };

    let response = service.verify_and_reward(user_id, request).await?;

    assert!(!response.is_match);
    assert_eq!(response.reward_points, 0);
    assert_eq!(response.total_points, 0);

    Ok(())
}

#[tokio::test]
async fn test_user_stats() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "test-user-3";
    let snapshot_id = Uuid::new_v4().to_string();
    let hash = "test_hash_123";

    create_test_user(&pool, user_id).await?;
    create_test_snapshot(&pool, &snapshot_id, hash, 1).await?;

    // Perform successful verification
    let request = VerifySnapshotRequest {
        snapshot_id: snapshot_id.clone(),
        submitted_hash: hash.to_string(),
    };
    service.verify_and_reward(user_id, request).await?;

    // Check stats
    let stats = service.get_user_stats(user_id).await?;

    assert_eq!(stats.user_id, user_id);
    assert_eq!(stats.successful_verifications, 1);
    assert_eq!(stats.failed_verifications, 0);
    assert!(stats.total_points >= 10);
    assert_eq!(stats.success_rate, 100.0);

    Ok(())
}

#[tokio::test]
async fn test_leaderboard() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    // Create multiple users with verifications
    for i in 1..=3 {
        let user_id = format!("test-user-{}", i);
        let snapshot_id = Uuid::new_v4().to_string();
        let hash = format!("hash_{}", i);

        create_test_user(&pool, &user_id).await?;
        create_test_snapshot(&pool, &snapshot_id, &hash, i as i64).await?;

        let request = VerifySnapshotRequest {
            snapshot_id: snapshot_id.clone(),
            submitted_hash: hash.clone(),
        };
        service.verify_and_reward(&user_id, request).await?;
    }

    let leaderboard = service.get_leaderboard(10).await?;

    assert_eq!(leaderboard.len(), 3);
    assert!(leaderboard[0].total_points >= 10);

    Ok(())
}

#[tokio::test]
async fn test_daily_limit() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "test-user-limit";
    create_test_user(&pool, user_id).await?;

    // Try to exceed daily limit (50 verifications)
    for i in 0..51 {
        let snapshot_id = Uuid::new_v4().to_string();
        let hash = format!("hash_{}", i);
        create_test_snapshot(&pool, &snapshot_id, &hash, i as i64).await?;

        let request = VerifySnapshotRequest {
            snapshot_id: snapshot_id.clone(),
            submitted_hash: hash.clone(),
        };

        let result = service.verify_and_reward(user_id, request).await;

        if i < 50 {
            assert!(result.is_ok(), "Verification {} should succeed", i);
        } else {
            assert!(
                result.is_err(),
                "Verification {} should fail (daily limit)",
                i
            );
        }
    }

    Ok(())
}

#[tokio::test]
async fn test_verification_history() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "test-user-history";
    create_test_user(&pool, user_id).await?;

    // Create multiple verifications
    for i in 0..5 {
        let snapshot_id = Uuid::new_v4().to_string();
        let hash = format!("hash_{}", i);
        create_test_snapshot(&pool, &snapshot_id, &hash, i as i64).await?;

        let request = VerifySnapshotRequest {
            snapshot_id: snapshot_id.clone(),
            submitted_hash: hash.clone(),
        };
        service.verify_and_reward(user_id, request).await?;
    }

    let history = service.get_user_verifications(user_id, 10).await?;

    assert_eq!(history.len(), 5);
    // History should be in reverse chronological order
    assert!(history[0].epoch >= history[4].epoch);

    Ok(())
}

#[tokio::test]
async fn test_double_claim_prevention() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "test-user-double-claim";
    create_test_user(&pool, user_id).await?;

    let snapshot_id = "snapshot-double-claim";
    let hash = "valid_hash_12345";
    create_test_snapshot(&pool, snapshot_id, hash, 100).await?;

    let req1 = VerifySnapshotRequest {
        snapshot_id: snapshot_id.to_string(),
        submitted_hash: hash.to_string(),
    };
    let res1 = service.verify_and_reward(user_id, req1).await?;
    assert!(res1.is_match);
    assert_eq!(res1.reward_points, 15); // base 10 + early 5

    // Second claim attempt for the same epoch should be rejected
    let req2 = VerifySnapshotRequest {
        snapshot_id: snapshot_id.to_string(),
        submitted_hash: hash.to_string(),
    };
    let res2 = service.verify_and_reward(user_id, req2).await;
    assert!(res2.is_err(), "Second claim for same epoch must fail");
    let err_str = res2.unwrap_err().to_string();
    assert!(err_str.contains("already claimed"));

    Ok(())
}

#[tokio::test]
async fn test_sybil_cluster_cap_and_review_queue() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user1 = "sybil-user-1";
    let user2 = "sybil-user-2";
    let funding_parent = "parent-funder-account";
    create_test_user(&pool, user1).await?;
    create_test_user(&pool, user2).await?;

    // Link both users to the same funding account cluster
    let c1 = service
        .set_account_funding_source(user1, funding_parent)
        .await?;
    let c2 = service
        .set_account_funding_source(user2, funding_parent)
        .await?;
    assert_eq!(c1, c2);

    let cluster_info = service.get_cluster_info(user1).await?;
    assert_eq!(cluster_info.accounts_in_cluster, 2);
    assert_eq!(cluster_info.daily_reward_cap, 100);

    // Manually fill cluster cap to near limit (95 points)
    sqlx::query(
        "INSERT INTO cluster_reward_caps (cluster_id, daily_reward_cap, current_day_rewards, last_reset_date) VALUES (?, 100, 95, DATE('now'))",
    )
    .bind(&c1)
    .execute(&pool)
    .await?;

    // Verification attempt by user2: 15 points will exceed cap of 100 => routed to review queue
    let snapshot_id = "snapshot-sybil-cap";
    let hash = "hash_sybil_test";
    create_test_snapshot(&pool, snapshot_id, hash, 999).await?;

    let req = VerifySnapshotRequest {
        snapshot_id: snapshot_id.to_string(),
        submitted_hash: hash.to_string(),
    };
    let res = service.verify_and_reward(user2, req).await?;
    assert!(res.is_match);
    assert_eq!(res.reward_points, 0); // Withheld
    assert!(res.message.contains("Flagged for anti-sybil review"));

    // Check review queue
    let queue = service.get_review_queue(Some("pending"), 10).await?;
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].user_id, user2);
    assert!(queue[0].reason.contains("Cluster reward cap exceeded"));

    // Admin approves review
    service
        .approve_review(&queue[0].id, "admin-reviewer")
        .await?;
    let remaining_pending = service.get_review_queue(Some("pending"), 10).await?;
    assert_eq!(remaining_pending.len(), 0);

    let stats = service.get_user_stats(user2).await?;
    assert_eq!(stats.total_points, 10); // Base points granted upon review approval

    Ok(())
}

#[tokio::test]
async fn test_late_snapshot_gets_base_reward_without_early_bonus() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "late-verifier";
    let snapshot_id = "snapshot-late";
    let hash = "late_hash";
    let created_at = (chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339();

    create_test_user(&pool, user_id).await?;
    create_test_snapshot_with_created_at(&pool, snapshot_id, hash, 1_001, &created_at).await?;

    let response = service
        .verify_and_reward(
            user_id,
            VerifySnapshotRequest {
                snapshot_id: snapshot_id.to_string(),
                submitted_hash: hash.to_string(),
            },
        )
        .await?;

    assert!(response.is_match);
    assert_eq!(response.reward_points, 10);
    assert_eq!(response.total_points, 10);

    Ok(())
}

#[tokio::test]
async fn test_new_account_first_success_is_flagged_for_review() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user_id = "brand-new-verifier";
    let snapshot_id = "snapshot-new-account";
    let hash = "new_account_hash";
    let created_at = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

    create_test_user_with_created_at(&pool, user_id, &created_at).await?;
    create_test_snapshot(&pool, snapshot_id, hash, 1_002).await?;

    let response = service
        .verify_and_reward(
            user_id,
            VerifySnapshotRequest {
                snapshot_id: snapshot_id.to_string(),
                submitted_hash: hash.to_string(),
            },
        )
        .await?;

    assert!(response.is_match);
    assert_eq!(response.reward_points, 0);
    assert!(response.message.contains("New account velocity check triggered"));

    let queue = service.get_review_queue(Some("pending"), 10).await?;
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].reason, "New account velocity check triggered");

    Ok(())
}

#[tokio::test]
async fn test_cluster_cap_exact_fit_then_withholds_next_claim() -> Result<()> {
    let pool = setup_test_db().await?;
    let db = Arc::new(Database::new(pool.clone()));
    let service = VerificationRewardsService::new(db);

    let user1 = "cap-user-1";
    let user2 = "cap-user-2";
    let funding_parent = "cap-funder";
    create_test_user(&pool, user1).await?;
    create_test_user(&pool, user2).await?;

    let cluster_id = service
        .set_account_funding_source(user1, funding_parent)
        .await?;
    service
        .set_account_funding_source(user2, funding_parent)
        .await?;

    sqlx::query(
        "INSERT INTO cluster_reward_caps (cluster_id, daily_reward_cap, current_day_rewards, last_reset_date) VALUES (?, 100, 85, DATE('now'))",
    )
    .bind(&cluster_id)
    .execute(&pool)
    .await?;

    create_test_snapshot(&pool, "snapshot-cap-1", "cap_hash_1", 1_003).await?;
    let first = service
        .verify_and_reward(
            user1,
            VerifySnapshotRequest {
                snapshot_id: "snapshot-cap-1".to_string(),
                submitted_hash: "cap_hash_1".to_string(),
            },
        )
        .await?;
    assert_eq!(first.reward_points, 15);

    let current_rewards: i32 =
        sqlx::query_scalar("SELECT current_day_rewards FROM cluster_reward_caps WHERE cluster_id = ?")
            .bind(&cluster_id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(current_rewards, 100);

    create_test_snapshot(&pool, "snapshot-cap-2", "cap_hash_2", 1_004).await?;
    let second = service
        .verify_and_reward(
            user2,
            VerifySnapshotRequest {
                snapshot_id: "snapshot-cap-2".to_string(),
                submitted_hash: "cap_hash_2".to_string(),
            },
        )
        .await?;
    assert_eq!(second.reward_points, 0);
    assert!(second.message.contains("Cluster reward cap exceeded"));

    let current_rewards: i32 =
        sqlx::query_scalar("SELECT current_day_rewards FROM cluster_reward_caps WHERE cluster_id = ?")
            .bind(&cluster_id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(current_rewards, 100);

    Ok(())
}

#[tokio::test]
async fn test_api_verify_snapshot_success_and_double_claim_error() -> Result<()> {
    let (pool, service) = setup_api_service().await?;
    let user_id = "api-verifier";
    let snapshot_id = "api-snapshot";
    let hash = "api_hash";

    create_test_user(&pool, user_id).await?;
    create_test_snapshot(&pool, snapshot_id, hash, 2_001).await?;

    let request = || VerifySnapshotRequest {
        snapshot_id: snapshot_id.to_string(),
        submitted_hash: hash.to_string(),
    };

    let response = verification_rewards::verify_snapshot(
        State(service.clone()),
        sep10_user(user_id),
        Json(request()),
    )
    .await?;

    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["is_match"], true);
    assert_eq!(body["reward_points"], 15);
    assert_eq!(body["total_points"], 15);
    assert!(body["verification_id"].is_string());

    let err = verification_rewards::verify_snapshot(
        State(service),
        sep10_user(user_id),
        Json(request()),
    )
    .await
    .expect_err("second claim must be rejected");
    let response = err.into_response();
    assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);

    let body = response_json(response).await;
    assert!(body["error"]
        .as_str()
        .expect("error message")
        .contains("already claimed"));

    Ok(())
}

#[tokio::test]
async fn test_api_stats_history_and_leaderboard_handlers() -> Result<()> {
    let (pool, service) = setup_api_service().await?;
    let user_id = "api-stats-user";
    let snapshot_id = "api-stats-snapshot";
    let hash = "api_stats_hash";

    create_test_user(&pool, user_id).await?;
    create_test_snapshot(&pool, snapshot_id, hash, 2_002).await?;
    service
        .verify_and_reward(
            user_id,
            VerifySnapshotRequest {
                snapshot_id: snapshot_id.to_string(),
                submitted_hash: hash.to_string(),
            },
        )
        .await?;

    let stats_response = verification_rewards::get_user_stats(
        State(service.clone()),
        sep10_user(user_id),
    )
    .await?;
    assert_eq!(stats_response.status(), axum::http::StatusCode::OK);
    let stats = response_json(stats_response).await;
    assert_eq!(stats["user_id"], user_id);
    assert_eq!(stats["successful_verifications"], 1);
    assert_eq!(stats["total_points"], 15);

    let history_response = verification_rewards::get_user_verifications(
        State(service.clone()),
        sep10_user(user_id),
        Query(VerificationsQuery { limit: 10 }),
    )
    .await?;
    assert_eq!(history_response.status(), axum::http::StatusCode::OK);
    let history = response_json(history_response).await;
    assert_eq!(history.as_array().expect("history array").len(), 1);
    assert_eq!(history[0]["snapshot_id"], snapshot_id);

    let leaderboard_response = verification_rewards::get_leaderboard(
        State(service.clone()),
        Query(LeaderboardQuery { limit: 0 }),
    )
    .await?;
    assert_eq!(
        leaderboard_response.status(),
        axum::http::StatusCode::OK
    );
    let leaderboard = response_json(leaderboard_response).await;
    assert_eq!(leaderboard.as_array().expect("leaderboard array").len(), 1);
    assert_eq!(leaderboard[0]["username"], format!("user_{}", user_id));

    let public_stats_response = verification_rewards::get_public_user_stats(
        State(service),
        Path(user_id.to_string()),
    )
    .await?;
    assert_eq!(
        public_stats_response.status(),
        axum::http::StatusCode::OK
    );
    let public_stats = response_json(public_stats_response).await;
    assert_eq!(public_stats["user_id"], user_id);

    Ok(())
}

#[tokio::test]
async fn test_api_review_queue_cluster_and_review_actions() -> Result<()> {
    let (pool, service) = setup_api_service().await?;
    let created_at = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let mut pending_ids = Vec::new();
    for (index, user_id) in ["api-review-1", "api-review-2"].iter().enumerate() {
        let snapshot_id = format!("api-review-snapshot-{index}");
        let hash = format!("api_review_hash_{index}");
        create_test_user_with_created_at(&pool, user_id, &created_at).await?;
        create_test_snapshot(&pool, &snapshot_id, &hash, 2_010 + index as i64).await?;
        service
            .verify_and_reward(
                user_id,
                VerifySnapshotRequest {
                    snapshot_id,
                    submitted_hash: hash,
                },
            )
            .await?;
    }

    let queue_response = verification_rewards::get_review_queue(
        State(service.clone()),
        Query(ReviewQueueQuery {
            status: Some("pending".to_string()),
            limit: 10,
        }),
    )
    .await?;
    assert_eq!(queue_response.status(), axum::http::StatusCode::OK);
    let queue = response_json(queue_response).await;
    let items = queue.as_array().expect("review queue array");
    assert_eq!(items.len(), 2);
    pending_ids.extend(
        items
            .iter()
            .map(|item| item["id"].as_str().expect("review id").to_string()),
    );

    let approve_response = verification_rewards::approve_review(
        State(service.clone()),
        Path(pending_ids[0].clone()),
    )
    .await?;
    assert_eq!(approve_response.status(), axum::http::StatusCode::OK);
    let approved = response_json(approve_response).await;
    assert_eq!(approved["status"], "approved");

    let reject_response = verification_rewards::reject_review(
        State(service.clone()),
        Path(pending_ids[1].clone()),
    )
    .await?;
    assert_eq!(reject_response.status(), axum::http::StatusCode::OK);
    let rejected = response_json(reject_response).await;
    assert_eq!(rejected["status"], "rejected");

    let pending_response = verification_rewards::get_review_queue(
        State(service.clone()),
        Query(ReviewQueueQuery {
            status: Some("pending".to_string()),
            limit: 10,
        }),
    )
    .await?;
    let pending = response_json(pending_response).await;
    assert_eq!(pending.as_array().expect("pending array").len(), 0);

    let cluster_response = verification_rewards::get_cluster_info(
        State(service),
        Path("api-review-1".to_string()),
    )
    .await?;
    assert_eq!(cluster_response.status(), axum::http::StatusCode::OK);
    let cluster = response_json(cluster_response).await;
    assert_eq!(cluster["user_id"], "api-review-1");
    assert_eq!(cluster["accounts_in_cluster"], 1);

    Ok(())
}
