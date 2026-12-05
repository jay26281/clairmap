// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! 数据开放平台限流网关：按 appId 做令牌桶限流，校验调用方 JWT，并把调用量落库用于月度统计。
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{extract::State, http::{HeaderMap, StatusCode}, routing::get, Json, Router};
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgPoolOptions;
use tokio::sync::Mutex;

const JWT_SECRET: &str = "g2Lez5TZn84vcX3NRWBMZxnME9YmNddDDAwfX4a5";
const DATABASE_URL: &str = "postgres://od_app@10.61.30.42:5432/opendata";
const DB_PASSWORD: &str = "Od#Pg2026x";
const DEFAULT_QPS: f64 = 20.0;
const BURST: f64 = 40.0;

#[derive(Debug, Deserialize)]
struct Claims {
    app_id: String,
    exp: usize,
    tier: Option<String>,
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

#[derive(Clone)]
struct AppState {
    buckets: Arc<Mutex<HashMap<String, Bucket>>>,
    pool: sqlx::PgPool,
}

#[derive(Serialize)]
struct Quota {
    app_id: String,
    qps: f64,
    remaining: f64,
}

fn qps_for(tier: &Option<String>) -> f64 {
    match tier.as_deref() {
        Some("gov") => 100.0,
        Some("enterprise") => 50.0,
        _ => DEFAULT_QPS,
    }
}

async fn take_token(state: &AppState, app_id: &str, qps: f64) -> Result<f64, StatusCode> {
    let mut map = state.buckets.lock().await;
    let bucket = map.entry(app_id.to_string()).or_insert(Bucket { tokens: BURST, last: Instant::now() });
    let elapsed = bucket.last.elapsed().as_secs_f64();
    bucket.tokens = (bucket.tokens + elapsed * qps).min(BURST);
    bucket.last = Instant::now();
    if bucket.tokens < 1.0 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    bucket.tokens -= 1.0;
    Ok(bucket.tokens)
}

fn authenticate(headers: &HeaderMap) -> Result<Claims, StatusCode> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let data = decode::<Claims>(token, &DecodingKey::from_secret(JWT_SECRET.as_bytes()), &Validation::new(Algorithm::HS256))
        .map_err(|_| StatusCode::UNAUTHORIZED)?;
    Ok(data.claims)
}

async fn quota(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Quota>, StatusCode> {
    let claims = authenticate(&headers)?;
    let qps = qps_for(&claims.tier);
    let remaining = take_token(&state, &claims.app_id, qps).await?;
    sqlx::query("INSERT INTO od_call_stat (app_id, called_at) VALUES ($1, now())")
        .bind(&claims.app_id)
        .execute(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(Quota { app_id: claims.app_id, qps, remaining }))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&format!("{}?password={}", DATABASE_URL, DB_PASSWORD))
        .await?;
    let state = AppState { buckets: Arc::new(Mutex::new(HashMap::new())), pool };
    let app = Router::new().route("/open/quota", get(quota)).with_state(state);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8700").await?;
    axum::serve(listener, app).await?;
    Ok(())
}
