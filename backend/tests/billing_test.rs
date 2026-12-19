//! End-to-end billing: create a key and an invoice, "pay" it on a fake
//! Horizon, confirm, and check the key's limit goes up. Also covers replaying
//! one payment for a second invoice.

use payraider_backend::billing::{
    active_limit, confirm_invoice, create_invoice, BillingConfig, BillingError, MAINNET_USDC_ISSUER,
};
use payraider_backend::database::Database;
use payraider_backend::models::api_key::CreateApiKeyRequest;
use payraider_backend::rate_limit::RateLimiter;
use rust_decimal::Decimal;
use serde_json::json;
use sqlx::SqlitePool;
use std::str::FromStr;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const WALLET: &str = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";
const TREASURY: &str = "GCJROW3RGUJNOUJZTFSKLWS4YVEROS5A7YBH5JABGW4HK4QN3A37HIKX";

async fn setup() -> (SqlitePool, Database) {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    (pool.clone(), Database::new(pool))
}

fn config(horizon_url: String) -> BillingConfig {
    BillingConfig {
        treasury: TREASURY.to_string(),
        asset_code: "USDC".to_string(),
        asset_issuer: MAINNET_USDC_ISSUER.to_string(),
        price_usdc: Decimal::from_str("50").unwrap(),
        period_days: 30,
        limit_per_minute: 1000,
        horizon_url,
    }
}

/// Serve one transaction paying `amount` USDC to the treasury with `memo`.
async fn horizon_with_payment(hash: &str, memo: &str, amount: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/transactions/{hash}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "hash": hash,
            "successful": true,
            "memo_type": "text",
            "memo": memo,
            "created_at": chrono::Utc::now().to_rfc3339(),
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/transactions/{hash}/operations")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "_embedded": { "records": [{
                "type": "payment",
                "to": TREASURY,
                "asset_type": "credit_alphanum4",
                "asset_code": "USDC",
                "asset_issuer": MAINNET_USDC_ISSUER,
                "amount": amount,
            }]}
        })))
        .mount(&server)
        .await;
    server
}

async fn new_key(db: &Database) -> (String, String) {
    let created = db
        .create_api_key(
            WALLET,
            CreateApiKeyRequest {
                name: "offramp".to_string(),
                scopes: None,
                rate_limit_per_minute: None,
                expires_at: None,
            },
        )
        .await
        .unwrap();
    (created.key.id, created.plain_key)
}

#[tokio::test]
async fn paying_an_invoice_raises_the_keys_limit() {
    let (pool, db) = setup().await;
    let (key_id, _) = new_key(&db).await;
    let limiter = RateLimiter::new_memory_only(Some(pool.clone()));
    assert_eq!(limiter.get_api_key_limit_per_minute(&key_id).await, 200);

    let hash = "a".repeat(64);
    let placeholder = config(String::new());
    let invoice = create_invoice(&pool, &placeholder, &key_id, WALLET)
        .await
        .unwrap();
    assert_eq!(invoice.destination, TREASURY);
    assert_eq!(invoice.amount_usdc, "50");

    let horizon = horizon_with_payment(&hash, &invoice.memo, "50.0000000").await;
    let cfg = config(horizon.uri());
    let (paid, subscription) = confirm_invoice(
        &pool,
        &cfg,
        &reqwest::Client::new(),
        &invoice.id,
        WALLET,
        &hash,
    )
    .await
    .unwrap();

    assert_eq!(paid.status, "paid");
    assert_eq!(paid.paid_amount, "50");
    assert_eq!(paid.transaction_hash.as_deref(), Some(hash.as_str()));
    let subscription = subscription.expect("a fully paid invoice activates the tier");
    assert_eq!(subscription.limit_per_minute, 1000);
    assert_eq!(active_limit(&pool, &key_id).await.unwrap(), Some(1000));
    assert_eq!(limiter.get_api_key_limit_per_minute(&key_id).await, 1000);
}

#[tokio::test]
async fn one_payment_cannot_settle_two_invoices() {
    let (pool, db) = setup().await;
    let (key_id, _) = new_key(&db).await;
    let hash = "b".repeat(64);
    let placeholder = config(String::new());

    let first = create_invoice(&pool, &placeholder, &key_id, WALLET)
        .await
        .unwrap();
    let horizon = horizon_with_payment(&hash, &first.memo, "50").await;
    let cfg = config(horizon.uri());
    confirm_invoice(
        &pool,
        &cfg,
        &reqwest::Client::new(),
        &first.id,
        WALLET,
        &hash,
    )
    .await
    .unwrap();

    // The second invoice has a different memo, so the old payment does not match it.
    let second = create_invoice(&pool, &placeholder, &key_id, WALLET)
        .await
        .unwrap();
    let err = confirm_invoice(
        &pool,
        &cfg,
        &reqwest::Client::new(),
        &second.id,
        WALLET,
        &hash,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, BillingError::Invalid(_)), "{err:?}");

    // Confirming the paid invoice again is a conflict, not a second extension.
    let err = confirm_invoice(
        &pool,
        &cfg,
        &reqwest::Client::new(),
        &first.id,
        WALLET,
        &hash,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, BillingError::Conflict(_)), "{err:?}");
}

#[tokio::test]
async fn split_payments_accumulate_until_the_invoice_is_paid() {
    let (pool, db) = setup().await;
    let (key_id, _) = new_key(&db).await;
    let placeholder = config(String::new());
    let invoice = create_invoice(&pool, &placeholder, &key_id, WALLET)
        .await
        .unwrap();

    // A first payment below the amount due is recorded, not rejected.
    let first_hash = "c".repeat(64);
    let first_horizon = horizon_with_payment(&first_hash, &invoice.memo, "10").await;
    let (partial, subscription) = confirm_invoice(
        &pool,
        &config(first_horizon.uri()),
        &reqwest::Client::new(),
        &invoice.id,
        WALLET,
        &first_hash,
    )
    .await
    .unwrap();
    assert_eq!(partial.status, "partially_paid");
    assert_eq!(partial.paid_amount, "10");
    assert!(subscription.is_none());
    assert_eq!(active_limit(&pool, &key_id).await.unwrap(), None);

    // Replaying the same transaction cannot be counted twice.
    let err = confirm_invoice(
        &pool,
        &config(first_horizon.uri()),
        &reqwest::Client::new(),
        &invoice.id,
        WALLET,
        &first_hash,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, BillingError::Conflict(_)), "{err:?}");

    // A second payment with the same memo tops the invoice up to exactly the
    // amount due and activates the subscription.
    let second_hash = "e".repeat(64);
    let second_horizon = horizon_with_payment(&second_hash, &invoice.memo, "40").await;
    let (paid, subscription) = confirm_invoice(
        &pool,
        &config(second_horizon.uri()),
        &reqwest::Client::new(),
        &invoice.id,
        WALLET,
        &second_hash,
    )
    .await
    .unwrap();
    assert_eq!(paid.status, "paid");
    assert_eq!(paid.paid_amount, "50");
    assert_eq!(
        subscription.expect("fully paid").limit_per_minute,
        1000
    );
    assert_eq!(active_limit(&pool, &key_id).await.unwrap(), Some(1000));
}

#[tokio::test]
async fn unsubmitted_payments_with_the_memo_are_found_by_the_scan() {
    let (pool, db) = setup().await;
    let (key_id, _) = new_key(&db).await;
    let placeholder = config(String::new());
    let invoice = create_invoice(&pool, &placeholder, &key_id, WALLET)
        .await
        .unwrap();

    // The payer sent 30 and 20 in two transactions but only submits the
    // first hash. The confirmation scan of the treasury account finds the
    // second payment through the shared memo.
    let submitted = "a".repeat(64);
    let unsubmitted = "b".repeat(64);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/transactions/{submitted}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "hash": submitted,
            "successful": true,
            "memo_type": "text",
            "memo": invoice.memo.clone(),
            "created_at": chrono::Utc::now().to_rfc3339(),
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/transactions/{submitted}/operations")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "_embedded": { "records": [{
                "type": "payment",
                "to": TREASURY,
                "asset_type": "credit_alphanum4",
                "asset_code": "USDC",
                "asset_issuer": MAINNET_USDC_ISSUER,
                "amount": "30",
            }]}
        })))
        .mount(&server)
        .await;

    let payment_record = |hash: &str, amount: &str, token: &str| {
        json!({
            "id": token,
            "paging_token": token,
            "type": "payment",
            "transaction_hash": hash,
            "transaction_successful": true,
            "created_at": chrono::Utc::now().to_rfc3339(),
            "to": TREASURY,
            "asset_type": "credit_alphanum4",
            "asset_code": "USDC",
            "asset_issuer": MAINNET_USDC_ISSUER,
            "amount": amount,
            "transaction": {
                "successful": true,
                "memo_type": "text",
                "memo": invoice.memo.clone(),
            },
        })
    };
    Mock::given(method("GET"))
        .and(path(format!("/accounts/{TREASURY}/payments")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "_embedded": { "records": [
                payment_record(&unsubmitted, "20", "t2"),
                payment_record(&submitted, "30", "t1"),
            ]},
            "_links": {},
        })))
        .mount(&server)
        .await;

    let (paid, subscription) = confirm_invoice(
        &pool,
        &config(server.uri()),
        &reqwest::Client::new(),
        &invoice.id,
        WALLET,
        &submitted,
    )
    .await
    .unwrap();

    assert_eq!(paid.status, "paid");
    assert_eq!(paid.paid_amount, "50");
    assert!(subscription.is_some());
    assert_eq!(active_limit(&pool, &key_id).await.unwrap(), Some(1000));
}

#[tokio::test]
async fn an_overpayment_is_recorded_and_still_activates_the_subscription() {
    let (pool, db) = setup().await;
    let (key_id, _) = new_key(&db).await;
    let placeholder = config(String::new());
    let invoice = create_invoice(&pool, &placeholder, &key_id, WALLET)
        .await
        .unwrap();

    let hash = "f".repeat(64);
    let horizon = horizon_with_payment(&hash, &invoice.memo, "60").await;
    let (paid, subscription) = confirm_invoice(
        &pool,
        &config(horizon.uri()),
        &reqwest::Client::new(),
        &invoice.id,
        WALLET,
        &hash,
    )
    .await
    .unwrap();

    assert_eq!(paid.status, "overpaid");
    assert_eq!(paid.paid_amount, "60");
    assert!(subscription.is_some());
    assert_eq!(active_limit(&pool, &key_id).await.unwrap(), Some(1000));
}

#[tokio::test]
async fn another_wallet_cannot_invoice_or_confirm_for_a_key() {
    let (pool, db) = setup().await;
    let (key_id, _) = new_key(&db).await;
    let placeholder = config(String::new());
    let other = "GBOTHERXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX";

    let err = create_invoice(&pool, &placeholder, &key_id, other)
        .await
        .unwrap_err();
    assert!(matches!(err, BillingError::NotFound(_)));

    let invoice = create_invoice(&pool, &placeholder, &key_id, WALLET)
        .await
        .unwrap();
    let err = confirm_invoice(
        &pool,
        &placeholder,
        &reqwest::Client::new(),
        &invoice.id,
        other,
        &"d".repeat(64),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, BillingError::NotFound(_)));
}
