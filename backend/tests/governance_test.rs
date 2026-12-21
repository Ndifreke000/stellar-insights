//! Integration tests for the governance service and API handlers.
//!
//! Requires the `governance` cargo feature:
//! `cargo test --features governance --test governance_test`
//!
//! Design notes:
//! - Quorum and finalization are enforced by the on-chain governance contract;
//!   the backend mirrors proposals/votes and reconciles DB tallies against
//!   indexed chain events (#2822). These tests cover the off-chain lifecycle:
//!   draft -> active -> voted -> executed/expired, one-vote-per-wallet,
//!   tally math, and DB-vs-chain reconciliation.
//! - Mutating API endpoints sit behind `sep10_auth_middleware`; router-level
//!   tests assert unauthenticated calls are rejected with 401.

use anyhow::Result;
use axum::{
    body::{to_bytes, Body},
    extract::{OriginalUri, Path, Query, State},
    http::{Request, StatusCode, Uri},
    response::IntoResponse,
    Extension, Json, Router,
};
use payraider_backend::api::governance::{
    self, ActivateRequest, AddCommentRequest, CastVoteRequest, CommentsQuery,
    CreateProposalRequest, DiscrepancyQuery, ListProposalsQuery, VotesQuery,
};
use payraider_backend::auth::sep10_simple::Sep10Service;
use payraider_backend::auth::Sep10User;
use payraider_backend::cache::{CacheConfig, CacheManager};
use payraider_backend::database::Database;
use payraider_backend::services::governance::{GovernanceService, ProposalResponse};
use serde_json::Value;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use std::sync::Arc;
use tower::util::ServiceExt;

const ADDR_A: &str = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF";
const ADDR_B: &str = "GBRPYHIL2CI3WHZ2DVOKFST42B2IHZ2J3M2EJ3KQWQZ4K6N2KZ6QWHF";
const ADDR_C: &str = "GCZHNOB7Q6J4M3YQ7M4D7J5V4K7P2W7Q7Q7Q7Q7Q7Q7Q7Q7Q7Q7Q7WHF";

async fn setup_test_db() -> Result<SqlitePool> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await?;

    // Mirrors migrations/021_create_governance.sql.
    sqlx::query(
        r#"
        CREATE TABLE governance_proposals (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            description TEXT,
            proposal_type TEXT DEFAULT 'contract_upgrade',
            target_contract TEXT,
            new_wasm_hash TEXT,
            status TEXT DEFAULT 'draft',
            created_by TEXT NOT NULL,
            on_chain_id INTEGER,
            voting_ends_at DATETIME,
            finalized_at DATETIME,
            executed_at DATETIME,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
        )
        "#,
    )
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE governance_votes (
            id TEXT PRIMARY KEY,
            proposal_id TEXT NOT NULL,
            voter_address TEXT NOT NULL,
            choice TEXT NOT NULL,
            tx_hash TEXT,
            voted_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY (proposal_id) REFERENCES governance_proposals(id),
            UNIQUE(proposal_id, voter_address)
        )
        "#,
    )
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE governance_comments (
            id TEXT PRIMARY KEY,
            proposal_id TEXT NOT NULL,
            author_address TEXT NOT NULL,
            content TEXT NOT NULL,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY (proposal_id) REFERENCES governance_proposals(id)
        )
        "#,
    )
    .execute(&pool)
    .await?;

    // Mirrors the governance tables in migrations/063_...sql.
    sqlx::query(
        r#"
        CREATE TABLE governance_chain_events (
            id TEXT PRIMARY KEY,
            proposal_id TEXT NOT NULL,
            event_type TEXT NOT NULL,
            voter_address TEXT,
            choice TEXT,
            weight INTEGER NOT NULL DEFAULT 1,
            ledger_sequence INTEGER NOT NULL,
            tx_hash TEXT,
            recorded_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            FOREIGN KEY (proposal_id) REFERENCES governance_proposals(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE governance_reconciliation_discrepancies (
            id TEXT PRIMARY KEY,
            proposal_id TEXT NOT NULL,
            db_votes_for INTEGER NOT NULL,
            chain_votes_for INTEGER NOT NULL,
            db_votes_against INTEGER NOT NULL,
            chain_votes_against INTEGER NOT NULL,
            db_votes_abstain INTEGER NOT NULL DEFAULT 0,
            chain_votes_abstain INTEGER NOT NULL DEFAULT 0,
            discrepancy_type TEXT NOT NULL,
            details TEXT,
            detected_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
            resolved BOOLEAN NOT NULL DEFAULT 0,
            FOREIGN KEY (proposal_id) REFERENCES governance_proposals(id) ON DELETE CASCADE
        )
        "#,
    )
    .execute(&pool)
    .await?;

    Ok(pool)
}

fn make_service(pool: &SqlitePool) -> GovernanceService {
    GovernanceService::new(
        Arc::new(Database::new(pool.clone())),
        Arc::new(CacheManager::new_in_memory_for_tests(CacheConfig::default())),
    )
}

fn make_request(title: &str) -> CreateProposalRequest {
    CreateProposalRequest {
        title: title.to_string(),
        description: Some("test proposal".to_string()),
        proposal_type: Some("parameter_change".to_string()),
        target_contract: Some(
            "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAD2KM".to_string(),
        ),
        new_wasm_hash: None,
    }
}

fn vote_request(choice: &str) -> CastVoteRequest {
    CastVoteRequest {
        choice: choice.to_string(),
        tx_hash: Some(format!("tx_{choice}")),
    }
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

async fn create_active_proposal(
    service: &GovernanceService,
    creator: &str,
    title: &str,
) -> Result<ProposalResponse> {
    let proposal = service
        .create_proposal(creator, make_request(title))
        .await?;
    service
        .activate_proposal(&proposal.id, 3600)
        .await
        .map(|p| {
            assert_eq!(p.status, "active");
            assert!(p.voting_ends_at.is_some());
            p
        })
}

// ── Service: lifecycle ────────────────────────────────────────────────────────

#[tokio::test]
async fn test_create_activate_vote_tally_lifecycle() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = make_service(&pool);

    let created = service
        .create_proposal(ADDR_A, make_request("Upgrade router"))
        .await?;
    assert_eq!(created.status, "draft");
    assert_eq!(created.created_by, ADDR_A);
    assert_eq!(created.votes_for, 0);

    // Votes are rejected while the proposal is still a draft.
    assert!(service
        .cast_vote(&created.id, ADDR_B, vote_request("for"))
        .await
        .is_err());

    let active = service.activate_proposal(&created.id, 3600).await?;
    assert_eq!(active.status, "active");
    assert!(active.voting_ends_at.is_some());

    // A second activation must fail: only drafts can be activated.
    assert!(service.activate_proposal(&created.id, 3600).await.is_err());

    service
        .cast_vote(&created.id, ADDR_A, vote_request("for"))
        .await?;
    service
        .cast_vote(&created.id, ADDR_B, vote_request("for"))
        .await?;
    service
        .cast_vote(&created.id, ADDR_C, vote_request("against"))
        .await?;

    let proposal = service.get_proposal(&created.id).await?;
    assert_eq!(proposal.votes_for, 2);
    assert_eq!(proposal.votes_against, 1);
    assert_eq!(proposal.votes_abstain, 0);

    let votes = service.get_votes(&created.id, 50).await?;
    assert_eq!(votes.len(), 3);
    assert!(votes.iter().any(|v| v.voter_address == ADDR_A));

    assert!(service.has_voted(&created.id, ADDR_A).await?);
    assert!(!service.has_voted(&created.id, "GUNKNOWN").await?);

    let listed = service.list_proposals(Some("active"), 10, 0).await?;
    assert_eq!(listed.total, 1);
    assert_eq!(listed.proposals[0].id, created.id);
    assert_eq!(listed.proposals[0].votes_for, 2);

    // Comments round-trip.
    let comment = service
        .add_comment(
            &created.id,
            ADDR_B,
            AddCommentRequest {
                content: "looks good".to_string(),
            },
        )
        .await?;
    assert_eq!(comment.author_address, ADDR_B);
    let comments = service.get_comments(&created.id, 10).await?;
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].content, "looks good");

    Ok(())
}

#[tokio::test]
async fn test_double_vote_rejected() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = make_service(&pool);

    let proposal = create_active_proposal(&service, ADDR_A, "Param tweak").await?;

    service
        .cast_vote(&proposal.id, ADDR_B, vote_request("for"))
        .await?;

    // Same wallet, same proposal: UNIQUE(proposal_id, voter_address) rejects it.
    let err = service
        .cast_vote(&proposal.id, ADDR_B, vote_request("against"))
        .await
        .expect_err("second vote from same wallet must fail");
    assert!(err.to_string().contains("already voted"));

    // The tally still reflects exactly one vote.
    let proposal = service.get_proposal(&proposal.id).await?;
    assert_eq!(proposal.votes_for, 1);
    assert_eq!(proposal.votes_against, 0);

    // A different wallet can still vote.
    service
        .cast_vote(&proposal.id, ADDR_C, vote_request("abstain"))
        .await?;
    let proposal = service.get_proposal(&proposal.id).await?;
    assert_eq!(proposal.votes_abstain, 1);

    Ok(())
}

#[tokio::test]
async fn test_execute_and_expire_close_voting() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = make_service(&pool);

    // "Executed" lifecycle end state.
    let executed = create_active_proposal(&service, ADDR_A, "Executed proposal").await?;
    service
        .cast_vote(&executed.id, ADDR_B, vote_request("for"))
        .await?;
    service.update_status(&executed.id, "executed").await?;
    assert!(service
        .cast_vote(&executed.id, ADDR_C, vote_request("for"))
        .await
        .is_err());

    // "Expired" lifecycle end state (voting period elapsed without finalize).
    let expired = create_active_proposal(&service, ADDR_A, "Expired proposal").await?;
    service.update_status(&expired.id, "expired").await?;
    assert!(service
        .cast_vote(&expired.id, ADDR_B, vote_request("for"))
        .await
        .is_err());

    // Unknown proposal id errors rather than silently succeeding.
    assert!(service
        .update_status("missing-id", "executed")
        .await
        .is_err());
    assert!(service.get_proposal("missing-id").await.is_err());

    Ok(())
}

#[tokio::test]
async fn test_cached_tally_reflects_new_votes() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = make_service(&pool);

    let proposal = create_active_proposal(&service, ADDR_A, "Cached tally").await?;

    // Prime the cache while the tally is still zero.
    let (cached, age) = service.get_proposal_cached(&proposal.id).await?;
    assert_eq!(cached.votes_for, 0);
    assert!(age.is_none(), "first read is a cache miss");

    // A cached second read serves the stale (zero) tally with an age.
    let (cached, age) = service.get_proposal_cached(&proposal.id).await?;
    assert_eq!(cached.votes_for, 0);
    assert!(age.is_some(), "second read is a cache hit");

    service
        .cast_vote(&proposal.id, ADDR_B, vote_request("for"))
        .await?;

    // The vote must invalidate the cached tally: next read is a fresh miss.
    let (fresh, age) = service.get_proposal_cached(&proposal.id).await?;
    assert_eq!(fresh.votes_for, 1);
    assert!(age.is_none(), "post-vote read must refetch from the DB");

    Ok(())
}

// ── Service: on-chain tally reconciliation (#2822) ────────────────────────────

#[tokio::test]
async fn test_chain_tally_uses_latest_vote_per_voter() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = make_service(&pool);

    let proposal = create_active_proposal(&service, ADDR_A, "Chain tally").await?;

    // Voter X changes their vote on-chain: only the latest ledger entry counts.
    service
        .index_chain_vote_event(&proposal.id, ADDR_B, "for", 5, 100, Some("tx1"))
        .await?;
    service
        .index_chain_vote_event(&proposal.id, ADDR_B, "against", 5, 200, Some("tx2"))
        .await?;
    service
        .index_chain_vote_event(&proposal.id, ADDR_C, "yes", 3, 150, None)
        .await?;

    let (for_votes, against_votes, abstain_votes) = service
        .compute_tallies_from_chain_events(&proposal.id)
        .await?;
    assert_eq!(
        for_votes, 3,
        "'yes' aliases to for; X's latest vote is against"
    );
    assert_eq!(against_votes, 5);
    assert_eq!(abstain_votes, 0);

    Ok(())
}

#[tokio::test]
async fn test_reconcile_matched_and_mismatched_tallies() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = make_service(&pool);

    let proposal = create_active_proposal(&service, ADDR_A, "Reconcile me").await?;
    service
        .cast_vote(&proposal.id, ADDR_B, vote_request("for"))
        .await?;
    service
        .cast_vote(&proposal.id, ADDR_C, vote_request("against"))
        .await?;

    // No chain events indexed yet: nothing to conflict with.
    let report = service.reconcile_proposal(&proposal.id).await?;
    assert!(report.is_reconciled);
    assert!(report.discrepancy_note.is_none());
    assert_eq!(report.db_votes_for, 1);
    assert_eq!(report.db_votes_against, 1);

    // Mirror the same tallies on-chain -> still reconciled.
    service
        .index_chain_vote_event(&proposal.id, ADDR_B, "for", 1, 10, None)
        .await?;
    service
        .index_chain_vote_event(&proposal.id, ADDR_C, "against", 1, 11, None)
        .await?;
    let report = service.reconcile_proposal(&proposal.id).await?;
    assert!(report.is_reconciled);

    // An extra on-chain vote that never reached the DB creates a discrepancy.
    service
        .index_chain_vote_event(&proposal.id, ADDR_A, "for", 1, 12, None)
        .await?;
    let report = service.reconcile_proposal(&proposal.id).await?;
    assert!(!report.is_reconciled);
    assert!(report.discrepancy_note.is_some());
    assert_eq!(report.chain_votes_for, 2);
    assert_eq!(report.db_votes_for, 1);

    let discrepancies = service.get_reconciliation_discrepancies(10).await?;
    assert_eq!(discrepancies.len(), 1);
    assert_eq!(discrepancies[0].proposal_id, proposal.id);
    assert_eq!(discrepancies[0].discrepancy_type, "tally_mismatch");
    assert!(!discrepancies[0].resolved);

    Ok(())
}

// ── API handlers ──────────────────────────────────────────────────────────────

#[tokio::test]
async fn test_api_proposal_write_handlers_use_session_identity() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = Arc::new(make_service(&pool));

    let response = governance::create_proposal(
        State(service.clone()),
        sep10_user(ADDR_A),
        Json(make_request("API proposal")),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = response_json(response).await;
    let proposal_id = body["id"].as_str().expect("proposal id").to_string();
    assert_eq!(body["status"], "draft");
    // Identity comes from the SEP-10 session, never from the request body.
    assert_eq!(body["created_by"], ADDR_A);

    let response = governance::activate_proposal(
        State(service.clone()),
        Path(proposal_id.clone()),
        sep10_user(ADDR_A),
        Json(ActivateRequest {
            voting_duration_secs: 3600,
        }),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["status"], "active");

    let response = governance::cast_vote(
        State(service.clone()),
        Path(proposal_id.clone()),
        sep10_user(ADDR_B),
        Json(vote_request("for")),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["voter_address"], ADDR_B);
    assert_eq!(body["choice"], "for");

    // Double vote through the API maps to 400.
    let err = governance::cast_vote(
        State(service.clone()),
        Path(proposal_id.clone()),
        sep10_user(ADDR_B),
        Json(vote_request("against")),
    )
    .await
    .expect_err("duplicate vote must be rejected");
    assert_eq!(err.into_response().status(), StatusCode::BAD_REQUEST);

    let response = governance::add_comment(
        State(service.clone()),
        Path(proposal_id.clone()),
        sep10_user(ADDR_C),
        Json(AddCommentRequest {
            content: "api comment".to_string(),
        }),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::CREATED);

    let response = governance::refresh_tally(
        State(service.clone()),
        Path(proposal_id.clone()),
        sep10_user(ADDR_A),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["invalidated"], true);

    Ok(())
}

#[tokio::test]
async fn test_api_read_handlers_and_error_mapping() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = Arc::new(make_service(&pool));

    let created = service
        .create_proposal(ADDR_A, make_request("Read handlers"))
        .await?;
    service.activate_proposal(&created.id, 3600).await?;
    service
        .cast_vote(&created.id, ADDR_B, vote_request("for"))
        .await?;
    service
        .add_comment(
            &created.id,
            ADDR_C,
            AddCommentRequest {
                content: "hello".to_string(),
            },
        )
        .await?;

    // GET proposal: 200 with cache-age header.
    let response =
        governance::get_proposal(State(service.clone()), Path(created.id.clone())).await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response
        .headers()
        .contains_key(axum::http::header::HeaderName::from_static("x-cache-age")));
    let body = response_json(response).await;
    assert_eq!(body["votes_for"], 1);

    // Missing proposal maps RowNotFound to 404, not 500.
    let err = governance::get_proposal(State(service.clone()), Path("nope".to_string()))
        .await
        .expect_err("missing proposal must error");
    assert_eq!(err.into_response().status(), StatusCode::NOT_FOUND);

    // Paginated list.
    let response = governance::list_proposals(
        State(service.clone()),
        OriginalUri(Uri::from_static("/proposals?status=active")),
        Query(ListProposalsQuery {
            status: Some("active".to_string()),
            limit: Some(10),
            cursor: None,
            offset: None,
        }),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["pagination"]["total"], 1);
    assert_eq!(body["data"][0]["id"], created.id);

    let response = governance::get_votes(
        State(service.clone()),
        Path(created.id.clone()),
        Query(VotesQuery { limit: 50 }),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body.as_array().expect("votes array").len(), 1);

    let response = governance::has_voted(
        State(service.clone()),
        Path((created.id.clone(), ADDR_B.to_string())),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["has_voted"], true);

    let response = governance::get_comments(
        State(service.clone()),
        Path(created.id.clone()),
        Query(CommentsQuery { limit: 50 }),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body.as_array().expect("comments array").len(), 1);

    // Reconcile + discrepancy endpoints.
    let response =
        governance::reconcile_proposal(State(service.clone()), Path(created.id.clone())).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["is_reconciled"], true);

    let response = governance::get_reconciliation_discrepancies(
        State(service.clone()),
        Query(DiscrepancyQuery { limit: Some(50) }),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body.as_array().expect("discrepancies array").len(), 0);

    Ok(())
}

// ── Router: authorization on mutating endpoints ───────────────────────────────

fn test_sep10_service() -> Result<Arc<Sep10Service>> {
    let service = Sep10Service::new(
        ADDR_A.to_string(),
        "Test SDF Network ; September 2015".to_string(),
        "localhost".to_string(),
        Arc::new(tokio::sync::RwLock::new(None)),
    )?;
    Ok(Arc::new(service))
}

fn authed_router(pool: &SqlitePool) -> Result<Router> {
    let service = Arc::new(make_service(pool));
    Ok(governance::routes(service, test_sep10_service()?))
}

async fn request(app: &Router, method: &str, uri: &str, body: &str) -> StatusCode {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("request");
    app.clone().oneshot(req).await.expect("oneshot").status()
}

#[tokio::test]
async fn test_mutating_endpoints_reject_unauthenticated_calls() -> Result<()> {
    let pool = setup_test_db().await?;
    let service = make_service(&pool);
    let proposal = service
        .create_proposal(ADDR_A, make_request("Auth test"))
        .await?;
    drop(service);

    let app = authed_router(&pool)?;
    let pid = &proposal.id;

    // Every mutating endpoint requires a SEP-10 session; missing or bogus
    // bearer tokens are rejected before the handler runs.
    for (method, uri, body) in [
        ("POST", "/proposals", r#"{"title":"x"}"#),
        (
            "PUT",
            &format!("/proposals/{pid}/activate"),
            r#"{"voting_duration_secs":60}"#,
        ),
        (
            "POST",
            &format!("/proposals/{pid}/vote"),
            r#"{"choice":"for"}"#,
        ),
        (
            "POST",
            &format!("/proposals/{pid}/comments"),
            r#"{"content":"hi"}"#,
        ),
        ("POST", &format!("/proposals/{pid}/refresh"), "{}"),
    ] {
        assert_eq!(
            request(&app, method, uri, body).await,
            StatusCode::UNAUTHORIZED,
            "{method} {uri} must require auth"
        );
    }

    // Bogus bearer token is also rejected.
    let req = Request::builder()
        .method("POST")
        .uri("/proposals")
        .header("content-type", "application/json")
        .header("authorization", "Bearer bogus-token")
        .body(Body::from(r#"{"title":"x"}"#))
        .expect("request");
    assert_eq!(
        app.oneshot(req).await.expect("oneshot").status(),
        StatusCode::UNAUTHORIZED
    );

    // Public read endpoints stay reachable without auth.
    assert_eq!(request(&app, "GET", "/proposals", "").await, StatusCode::OK);
    assert_eq!(
        request(&app, "GET", &format!("/proposals/{pid}"), "").await,
        StatusCode::OK
    );
    assert_eq!(
        request(&app, "GET", &format!("/proposals/{pid}/votes"), "").await,
        StatusCode::OK
    );
    assert_eq!(
        request(
            &app,
            "GET",
            &format!("/proposals/{pid}/has-voted/{ADDR_B}"),
            ""
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        request(&app, "GET", &format!("/proposals/{pid}/comments"), "").await,
        StatusCode::OK
    );
    assert_eq!(
        request(&app, "GET", "/proposals/reconciliation", "").await,
        StatusCode::OK
    );

    Ok(())
}
