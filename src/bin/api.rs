use axum::{
    extract::{Json, Path, State},
    http::StatusCode,
    response::Json as ResponseJson,
    routing::{get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
use std::sync::Arc;
use arc_swap::ArcSwap;
use dashmap::DashMap;
use chrono::Utc;
use uuid::Uuid;
use tracing::{info, error, warn};
use tower_http::trace::TraceLayer;
use tokio::sync::{mpsc, Mutex};
use tokio::time::{timeout, Duration};
use sanctions_screen::matcher::SdnIndex;
use unicode_normalization::UnicodeNormalization;

// Scores >= THRESHOLD         → hard match (auto-block)
// Scores >= REVIEW_LOW        → review band (hold for human review)
// Scores <  REVIEW_LOW        → pass
const REVIEW_LOW: f64 = 0.55;

// Stamped into every audit row for deterministic replay
const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");


/// Per-IP token bucket rate limiter.
/// Each IP gets its own bucket that refills at a fixed rate.
struct RateLimiter {
    /// Map of IP -> (tokens_remaining, last_refill_time)
    buckets:      DashMap<String, (u32, std::time::Instant)>,
    /// Max tokens per bucket
    capacity:     u32,
    /// Tokens added per second
    refill_rate:  u32,
}

impl RateLimiter {
    fn new(capacity: u32, refill_rate: u32) -> Self {
        Self {
            buckets:     DashMap::new(),
            capacity,
            refill_rate,
        }
    }

    /// Returns true if the request is allowed, false if rate limited.
    fn check(&self, ip: &str) -> bool {
        let now = std::time::Instant::now();
        let mut entry = self.buckets
            .entry(ip.to_string())
            .or_insert((self.capacity, now));

        let (tokens, last_refill) = entry.value_mut();
        let elapsed_secs = now.duration_since(*last_refill).as_secs();

        // Refill tokens based on elapsed time
        if elapsed_secs > 0 {
            *tokens = (*tokens + elapsed_secs as u32 * self.refill_rate)
                .min(self.capacity);
            *last_refill = now;
        }

        if *tokens > 0 {
            *tokens -= 1;
            true
        } else {
            false
        }
    }

    /// Prune stale entries older than 5 minutes to prevent unbounded growth
    fn prune(&self) {
        let cutoff = std::time::Instant::now() - std::time::Duration::from_secs(300);
        self.buckets.retain(|_, (_, last_refill)| *last_refill > cutoff);
    }
}

fn duration_to_ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

// Config loaded from config.toml or env vars
#[derive(Debug, Clone)]
struct ProfileConfig {
    threshold:  f64,
    review_low: f64,
}

#[derive(Debug, Clone)]
struct Config {
    sdn_path: String,
    db_path:  String,
    port:     String,
    profiles: std::collections::HashMap<String, ProfileConfig>,
}

impl Config {
    fn load() -> Self {
        // Try config.toml first, fall back to env vars, then defaults
        let config_path = std::env::var("CONFIG_PATH")
            .unwrap_or_else(|_| "/root/sanctions/config.toml".to_string());

        if std::path::Path::new(&config_path).exists() {
            if let Ok(content) = std::fs::read_to_string(&config_path) {
                if let Ok(toml) = content.parse::<toml::Table>() {
                    let get = |section: &str, key: &str, default: &str| -> String {
                        toml.get(section)
                            .and_then(|s| s.get(key))
                            .and_then(|v| v.as_str())
                            .unwrap_or(default)
                            .to_string()
                    };
                    // Set env vars from config — config.toml always wins
                    let list_keys = [
                        ("un_path",  "UN_PATH"),
                        ("eu_path",  "EU_PATH"),
                        ("uk_path",  "UK_PATH"),
                        ("sdn_path", "SDN_PATH"),
                    ];
                    for (key, env) in list_keys.iter() {
                        if let Some(val) = toml.get("lists")
                            .and_then(|s| s.get(*key))
                            .and_then(|v| v.as_str())
                        {
                            unsafe { std::env::set_var(env, val); }
                        }
                    }
                    // Parse profiles
                    let mut profiles = std::collections::HashMap::new();
                    if let Some(toml::Value::Table(prof_table)) = toml.get("profiles") {
                        for (name, vals) in prof_table {
                            let threshold  = vals.get("threshold")
                                .and_then(|v| v.as_float())
                                .unwrap_or(0.85);
                            let review_low = vals.get("review_low")
                                .and_then(|v| v.as_float())
                                .unwrap_or(0.55);
                            profiles.insert(name.clone(), ProfileConfig { threshold, review_low });
                        }
                    }
                    // Always ensure a default profile exists
                    profiles.entry("default".to_string()).or_insert(ProfileConfig {
                        threshold: 0.85, review_low: 0.55,
                    });

                    return Config {
                        sdn_path: std::env::var("SDN_PATH")
                            .unwrap_or_else(|_| get("lists", "sdn_path", "/root/sanctions/SDN.XML")),
                        db_path:  std::env::var("DB_PATH")
                            .unwrap_or_else(|_| get("server", "db_path", "/root/sanctions/audit.db")),
                        port:     std::env::var("PORT")
                            .unwrap_or_else(|_| get("server", "port", "3000")),
                        profiles,
                    };
                }
            }
        }

        // Fall back to env vars / defaults
        let mut profiles = std::collections::HashMap::new();
        profiles.insert("default".to_string(), ProfileConfig { threshold: 0.85, review_low: 0.55 });
        Config {
            sdn_path: std::env::var("SDN_PATH")
                .unwrap_or_else(|_| "/root/sanctions/SDN.XML".to_string()),
            db_path:  std::env::var("DB_PATH")
                .unwrap_or_else(|_| "/root/sanctions/audit.db".to_string()),
            port:     std::env::var("PORT")
                .unwrap_or_else(|_| "3000".to_string()),
            profiles,
        }
    }
}

struct AuditEntry {
    query_id:        String,
    input_name:      String,
    threshold:       f64,
    match_count:     i64,
    matches_json:    String,
    elapsed_ms:      f64,
    created_at:      String,
    requires_review: bool,
    sdn_version:     String,
    engine_version:  String,
}

struct AppState {
    index:       Arc<ArcSwap<SdnIndex>>,  // hot-swappable
    db:          SqlitePool,
    audit_tx:    mpsc::Sender<AuditEntry>,
    sdn_version: Arc<ArcSwap<String>>,    // updated on reload
    reload_lock:    Arc<Mutex<()>>,          // prevent concurrent reloads
    rl_screen:      Arc<RateLimiter>,         // 100 req/min per IP
    rl_batch:       Arc<RateLimiter>,         // 10 req/min per IP
    rl_reload:      Arc<RateLimiter>,         // 5 req/min per IP
    profiles:       std::collections::HashMap<String, ProfileConfig>,
}

#[derive(Deserialize)]
struct ScreenRequest {
    name:      String,
    threshold: Option<f64>,
    top_k:     Option<usize>,
    profile:   Option<String>,   // e.g. "eu", "us", "crypto"
}

impl ScreenRequest {
    fn validate_and_normalise(&mut self) -> Result<(), StatusCode> {
        let cleaned: String = self.name.chars()
            .filter(|c| !c.is_control())
            .collect();

        let normalised: String = cleaned.nfkc().collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");

        if normalised.is_empty() || normalised.len() > 512 {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }

        self.name = normalised;
        Ok(())
    }
}

#[derive(Serialize, Clone)]
struct MatchResult {
    uid:          Option<u32>,
    matched_name: String,
    score:        f64,
    jw:           f64,
    token:        f64,
    phonetic:     f64,
    sdn_type:     String,
    programs:     Vec<String>,
    source_list:  String,
}

#[derive(Serialize)]
struct ScreenResponse {
    query_id:        String,
    input:           String,
    threshold:       f64,
    matches:         Vec<MatchResult>,
    requires_review: bool,
    review_matches:  Vec<MatchResult>,
    elapsed_ms:      f64,
    timestamp:       String,
    sdn_version:     String,
    engine_version:  String,
    profile:         String,
}

#[derive(Serialize, sqlx::FromRow)]
struct ReviewEntry {
    id:             i64,
    query_id:       String,
    input_name:     String,
    threshold:      f64,
    match_count:    i64,
    matches_json:   String,
    elapsed_ms:     f64,
    created_at:     String,
    review_status:  String,
    reviewed_at:    Option<String>,
    sdn_version:    String,
    engine_version: String,
}

#[derive(Deserialize)]
struct ReviewDecision {
    status: String,
    note:   Option<String>,
}

#[derive(Serialize)]
struct ReloadResponse {
    status:      String,
    entries:     usize,
    elapsed_ms:  f64,
    sdn_version: String,
}


#[derive(Deserialize)]
struct BatchRequest {
    names:     Vec<String>,
    threshold: Option<f64>,
    top_k:     Option<usize>,
    profile:   Option<String>,
}

#[derive(Serialize)]
struct BatchResultItem {
    input:           String,
    matches:         Vec<MatchResult>,
    requires_review: bool,
    review_matches:  Vec<MatchResult>,
    elapsed_ms:      f64,
}

#[derive(Serialize)]
struct BatchResponse {
    query_id:       String,
    total:          usize,
    threshold:      f64,
    results:        Vec<BatchResultItem>,
    total_elapsed_ms: f64,
    timestamp:      String,
    sdn_version:    String,
    engine_version: String,
}

fn map_match(r: &sanctions_screen::matcher::ScreenResult) -> MatchResult {
    MatchResult {
        uid:          r.uid,
        matched_name: r.matched_name.clone(),
        score:        r.score,
        jw:           r.breakdown.jw,
        token:        r.breakdown.token,
        phonetic:     r.breakdown.phonetic,
        sdn_type:     r.sdn_type.clone(),
        programs:     r.programs.clone(),
        source_list:  r.source_list.clone(),
    }
}

async fn write_audit(db: &SqlitePool, entry: &AuditEntry) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"INSERT OR IGNORE INTO audit_log
           (query_id, input_name, threshold, match_count, matches_json,
            elapsed_ms, created_at, requires_review, review_status,
            sdn_version, engine_version)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?)"#,
    )
    .bind(&entry.query_id)
    .bind(&entry.input_name)
    .bind(entry.threshold)
    .bind(entry.match_count)
    .bind(&entry.matches_json)
    .bind(entry.elapsed_ms)
    .bind(&entry.created_at)
    .bind(entry.requires_review)
    .bind(&entry.sdn_version)
    .bind(&entry.engine_version)
    .execute(db)
    .await?;
    Ok(())
}

async fn write_audit_with_retry(db: &SqlitePool, entry: &AuditEntry, query_id: &str) {
    for attempt in 0..3u64 {
        match write_audit(db, entry).await {
            Ok(_) => return,
            Err(e) => {
                warn!(
                    query_id = %query_id,
                    attempt  = attempt + 1,
                    error    = ?e,
                    "Audit fallback write failed, retrying"
                );
                tokio::time::sleep(Duration::from_millis(50 * (attempt + 1))).await;
            }
        }
    }
    error!(query_id = %query_id, "Audit record permanently lost after 3 retries");
}

fn extract_ip(headers: &axum::http::HeaderMap, conn_info: Option<&str>) -> String {
    // Check X-Forwarded-For first (for reverse proxy setups)
    if let Some(forwarded) = headers.get("x-forwarded-for") {
        if let Ok(val) = forwarded.to_str() {
            if let Some(ip) = val.split(',').next() {
                return ip.trim().to_string();
            }
        }
    }
    // Fall back to direct connection IP
    conn_info.unwrap_or("unknown").to_string()
}

async fn screen_handler(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Json(mut req): Json<ScreenRequest>,
) -> Result<ResponseJson<ScreenResponse>, StatusCode> {
    let ip = extract_ip(&headers, None);
    if !state.rl_screen.check(&ip) {
        warn!(ip = %ip, "Rate limit exceeded on /screen");
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    req.validate_and_normalise()?;

    // Resolve profile thresholds — explicit values override profile
    let profile_name = req.profile.as_deref().unwrap_or("default");
    let prof = state.profiles.get(profile_name)
        .or_else(|| state.profiles.get("default"));
    let prof_threshold  = prof.map(|p| p.threshold).unwrap_or(0.85);
    let prof_review_low = prof.map(|p| p.review_low).unwrap_or(REVIEW_LOW);
    let threshold       = req.threshold.unwrap_or(prof_threshold).clamp(0.0, 1.0);
    let effective_review_low = prof_review_low.min(threshold);
    let top_k           = req.top_k.unwrap_or(10).clamp(1, 100);
    let query_id            = Uuid::new_v4().to_string();
    let timestamp           = Utc::now().to_rfc3339();
    let name                = req.name.clone();
    let start               = std::time::Instant::now();
    let effective_threshold = effective_review_low;

    // Load current index snapshot — zero-cost, no blocking
    let index = state.index.load_full();
    let sdn_version = state.sdn_version.load_full();

    let handle = tokio::task::spawn_blocking(move || {
        sanctions_screen::matcher::screen(&name, &index, effective_threshold, top_k)
    });

    let all_results = match timeout(Duration::from_millis(500), handle).await {
        Ok(Ok(r))  => r,
        Ok(Err(e)) => {
            error!("Screen task failed: {:?}", e);
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        Err(_) => {
            error!("Screen timeout for query {}", query_id);
            return Err(StatusCode::REQUEST_TIMEOUT);
        }
    };

    let elapsed_ms = duration_to_ms(start.elapsed());

    let matches: Vec<MatchResult> = all_results.iter()
        .filter(|r| r.score >= threshold)
        .map(map_match)
        .collect();

    let review_matches: Vec<MatchResult> = all_results.iter()
        .filter(|r| r.score >= effective_review_low && r.score < threshold && r.breakdown.token >= 0.3)
        .map(map_match)
        .collect();

    let requires_review      = matches.is_empty() && !review_matches.is_empty();
    let candidate_count      = all_results.len();
    let all_matches_for_log: Vec<MatchResult> = all_results.iter().map(map_match).collect();
    let match_count          = all_matches_for_log.len() as i64;

    let matches_json = serde_json::to_string(&all_matches_for_log)
        .map_err(|e| {
            error!("Failed to serialize matches: {:?}", e);
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    let audit_entry = AuditEntry {
        query_id:       query_id.clone(),
        input_name:     req.name.clone(),
        threshold,
        match_count,
        matches_json,
        elapsed_ms,
        created_at:     timestamp.clone(),
        requires_review,
        sdn_version:    sdn_version.as_ref().clone(),
        engine_version: ENGINE_VERSION.to_string(),
    };

    if let Err(e) = state.audit_tx.try_send(audit_entry) {
        error!("Audit channel full, falling back to direct write: {:?}", e);
        let fallback_entry = e.into_inner();
        let db  = state.db.clone();
        let qid = query_id.clone();
        tokio::spawn(async move {
            write_audit_with_retry(&db, &fallback_entry, &qid).await;
        });
    }

    info!(
        query_id        = %query_id,
        input           = %req.name,
        hard_matches    = matches.len(),
        review_matches  = review_matches.len(),
        requires_review = requires_review,
        candidate_count = candidate_count,
        elapsed_ms      = elapsed_ms,
        sdn_version     = %sdn_version,
        "screen query"
    );

    Ok(ResponseJson(ScreenResponse {
        query_id,
        input: req.name,
        threshold,
        matches,
        requires_review,
        review_matches,
        elapsed_ms,
        timestamp,
        sdn_version:    sdn_version.as_ref().clone(),
        engine_version: ENGINE_VERSION.to_string(),
        profile:        profile_name.to_string(),
    }))
}

async fn batch_handler(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Json(req): Json<BatchRequest>,
) -> Result<ResponseJson<BatchResponse>, StatusCode> {
    let ip = extract_ip(&headers, None);
    if !state.rl_batch.check(&ip) {
        warn!(ip = %ip, "Rate limit exceeded on /batch");
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    // Cap at 1000 names per batch
    if req.names.is_empty() || req.names.len() > 1000 {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }

    // Resolve profile thresholds — explicit values override profile
    let profile_name = req.profile.as_deref().unwrap_or("default");
    let prof = state.profiles.get(profile_name)
        .or_else(|| state.profiles.get("default"));
    let prof_threshold  = prof.map(|p| p.threshold).unwrap_or(0.85);
    let prof_review_low = prof.map(|p| p.review_low).unwrap_or(REVIEW_LOW);
    let threshold       = req.threshold.unwrap_or(prof_threshold).clamp(0.0, 1.0);
    let effective_review_low = prof_review_low.min(threshold);
    let top_k           = req.top_k.unwrap_or(10).clamp(1, 100);
    let query_id            = Uuid::new_v4().to_string();
    let timestamp           = Utc::now().to_rfc3339();
    let effective_threshold = REVIEW_LOW.min(threshold);
    let start               = std::time::Instant::now();
    let index               = state.index.load_full();
    let sdn_version         = state.sdn_version.load_full();

    // Validate and normalise all names upfront
    let names: Vec<String> = req.names.iter().map(|n| {
        let cleaned: String = n.chars().filter(|c| !c.is_control()).collect();
        cleaned.nfkc().collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }).collect();

    // Run all queries in parallel via Rayon inside a single spawn_blocking
    let threshold_cap  = threshold;
    let review_low_cap = REVIEW_LOW;

    let handle = tokio::task::spawn_blocking(move || {
        use rayon::prelude::*;
        names.par_iter().map(|name| {
            if name.is_empty() || name.len() > 512 {
                return BatchResultItem {
                    input:           name.clone(),
                    matches:         vec![],
                    requires_review: false,
                    review_matches:  vec![],
                    elapsed_ms:      0.0,
                };
            }
            let item_start = std::time::Instant::now();
            let results = sanctions_screen::matcher::screen(
                name, &index, effective_threshold, top_k
            );
            let elapsed_ms = duration_to_ms(item_start.elapsed());

            let matches: Vec<MatchResult> = results.iter()
                .filter(|r| r.score >= threshold_cap)
                .map(map_match)
                .collect();

            let review_matches: Vec<MatchResult> = results.iter()
                .filter(|r| r.score >= review_low_cap && r.score < threshold_cap && r.breakdown.token >= 0.3)
                .map(map_match)
                .collect();

            let requires_review = matches.is_empty() && !review_matches.is_empty();

            BatchResultItem {
                input: name.clone(),
                matches,
                requires_review,
                review_matches,
                elapsed_ms,
            }
        }).collect::<Vec<_>>()
    });

    // 30 second timeout for batch
    let results = match tokio::time::timeout(
        tokio::time::Duration::from_secs(30), handle
    ).await {
        Ok(Ok(r))  => r,
        Ok(Err(e)) => {
            error!("Batch task failed: {:?}", e);
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        Err(_) => {
            error!("Batch timeout for query {}", query_id);
            return Err(StatusCode::REQUEST_TIMEOUT);
        }
    };

    let total_elapsed_ms = duration_to_ms(start.elapsed());

    // Log each name to audit
    let created_at = Utc::now().to_rfc3339();
    for item in &results {
        let all_matches: Vec<MatchResult> = item.matches.iter()
            .chain(item.review_matches.iter())
            .cloned()
            .collect();
        let match_count  = all_matches.len() as i64;
        let matches_json = serde_json::to_string(&all_matches).unwrap_or_default();
        let audit_entry  = AuditEntry {
            query_id:       Uuid::new_v4().to_string(),
            input_name:     item.input.clone(),
            threshold,
            match_count,
            matches_json,
            elapsed_ms:     item.elapsed_ms,
            created_at:     created_at.clone(),
            requires_review: item.requires_review,
            sdn_version:    sdn_version.as_ref().clone(),
            engine_version: ENGINE_VERSION.to_string(),
        };
        if let Err(e) = state.audit_tx.try_send(audit_entry) {
            let fallback = e.into_inner();
            let db  = state.db.clone();
            let qid = fallback.query_id.clone();
            tokio::spawn(async move {
                write_audit_with_retry(&db, &fallback, &qid).await;
            });
        }
    }

    let total = results.len();

    info!(
        query_id         = %query_id,
        total            = total,
        total_elapsed_ms = total_elapsed_ms,
        "batch query"
    );

    Ok(ResponseJson(BatchResponse {
        query_id,
        total,
        threshold,
        results,
        total_elapsed_ms,
        timestamp,
        sdn_version:    sdn_version.as_ref().clone(),
        engine_version: ENGINE_VERSION.to_string(),
    }))
}

/// POST /reload — rebuilds the index from current list files and hot-swaps it in.
/// Protected by a mutex so concurrent reload requests are serialised.
/// Zero downtime — screening continues against the old index during rebuild.
async fn reload_handler(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Result<ResponseJson<ReloadResponse>, StatusCode> {
    let ip = extract_ip(&headers, None);
    if !state.rl_reload.check(&ip) {
        warn!(ip = %ip, "Rate limit exceeded on /reload");
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    // Only one reload at a time
    let _lock = state.reload_lock.try_lock().map_err(|_| {
        warn!("Reload already in progress");
        StatusCode::CONFLICT
    })?;

    info!("Reload requested — rebuilding index");
    let start = std::time::Instant::now();

    let (entries, stats) = tokio::task::spawn_blocking(|| {
        sanctions_screen::loader::load_all()
    })
    .await
    .map_err(|e| {
        error!("Reload task panicked: {:?}", e);
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map_err(|e| {
        error!("Reload failed to load lists: {:?}", e);
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let entry_count = stats.total;

    let new_index = tokio::task::spawn_blocking(move || {
        SdnIndex::build(entries)
    })
    .await
    .map_err(|e| {
        error!("Index build panicked: {:?}", e);
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let elapsed_ms = duration_to_ms(start.elapsed());

    // Detect new SDN version
    let sdn_path = std::env::var("SDN_PATH")
        .unwrap_or_else(|_| "/root/sanctions/SDN.XML".to_string());
    let new_version = detect_sdn_version(&sdn_path);

    // Atomic swap — in-flight requests finish against old index unaffected
    state.index.store(Arc::new(new_index));
    state.sdn_version.store(Arc::new(new_version.clone()));

    info!(
        entries    = entry_count,
        elapsed_ms = elapsed_ms,
        sdn_version = %new_version,
        "Index reloaded successfully"
    );

    Ok(ResponseJson(ReloadResponse {
        status:      "ok".to_string(),
        entries:     entry_count,
        elapsed_ms,
        sdn_version: new_version,
    }))
}

async fn review_pending_handler(
    State(state): State<Arc<AppState>>,
) -> Result<ResponseJson<Vec<ReviewEntry>>, StatusCode> {
    let rows = sqlx::query_as::<_, ReviewEntry>(
        r#"SELECT id, query_id, input_name, threshold, match_count,
                  matches_json, elapsed_ms, created_at,
                  review_status, reviewed_at, sdn_version, engine_version
           FROM audit_log
           WHERE requires_review = 1 AND review_status = 'pending'
           ORDER BY created_at DESC
           LIMIT 200"#
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| {
        error!("Failed to fetch pending reviews: {:?}", e);
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    Ok(ResponseJson(rows))
}

async fn review_decision_handler(
    State(state): State<Arc<AppState>>,
    Path(query_id): Path<String>,
    Json(decision): Json<ReviewDecision>,
) -> Result<StatusCode, StatusCode> {
    if decision.status != "cleared" && decision.status != "escalated" {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }

    let reviewed_at = Utc::now().to_rfc3339();

    let result = sqlx::query(
        r#"UPDATE audit_log
           SET review_status = ?, reviewed_at = ?, review_note = ?
           WHERE query_id = ? AND requires_review = 1"#
    )
    .bind(&decision.status)
    .bind(&reviewed_at)
    .bind(&decision.note)
    .bind(&query_id)
    .execute(&state.db)
    .await
    .map_err(|e| {
        error!("Failed to update review for {}: {:?}", query_id, e);
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    if result.rows_affected() == 0 {
        return Err(StatusCode::NOT_FOUND);
    }

    info!(query_id = %query_id, status = %decision.status, "review decision recorded");
    Ok(StatusCode::NO_CONTENT)
}

async fn health_handler(
    State(state): State<Arc<AppState>>,
) -> (StatusCode, ResponseJson<serde_json::Value>) {
    let sdn_version = state.sdn_version.load_full();
    (StatusCode::OK, ResponseJson(serde_json::json!({
        "status":         "ok",
        "sdn_version":    sdn_version.as_ref(),
        "engine_version": ENGINE_VERSION,
    })))
}

async fn audit_writer(db: SqlitePool, mut rx: mpsc::Receiver<AuditEntry>) {
    while let Some(entry) = rx.recv().await {
        if let Err(e) = write_audit(&db, &entry).await {
            error!("Audit write failed for {}: {:?}", entry.query_id, e);
        }
    }
}

async fn shutdown_signal() {
    use tokio::signal;

    #[cfg(unix)]
    {
        use signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate())
            .expect("Failed to install SIGTERM handler");
        tokio::select! {
            _ = signal::ctrl_c() => {},
            _ = sigterm.recv() => {},
        }
    }

    #[cfg(not(unix))]
    {
        signal::ctrl_c().await.expect("Failed to install CTRL+C handler");
    }

    info!("Shutdown signal received");
}

fn detect_sdn_version(sdn_path: &str) -> String {
    use std::io::{BufRead, BufReader};
    if let Ok(f) = std::fs::File::open(sdn_path) {
        let reader = BufReader::new(f);
        for line in reader.lines().take(20) {
            if let Ok(l) = line {
                if let Some(start) = l.find("<Publish_Date>") {
                    let rest = &l[start + "<Publish_Date>".len()..];
                    if let Some(end) = rest.find("</Publish_Date>") {
                        return rest[..end].trim().to_string();
                    }
                }
            }
        }
        if let Ok(meta) = std::fs::metadata(sdn_path) {
            if let Ok(modified) = meta.modified() {
                let dt: chrono::DateTime<Utc> = modified.into();
                return dt.format("%Y-%m-%d").to_string();
            }
        }
    }
    "unknown".to_string()
}

#[tokio::main]
async fn main() -> eyre::Result<()> {
    tracing_subscriber::fmt::init();

    let rayon_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .saturating_sub(1)
        .max(1);
    rayon::ThreadPoolBuilder::new()
        .num_threads(rayon_threads)
        .build_global()
        .expect("Failed to configure Rayon thread pool");
    info!("Rayon thread pool: {} threads", rayon_threads);

    // Load config — reads config.toml and sets env vars for the loader
    let config = Config::load();
    info!("Config loaded — port={} db={}", config.port, config.db_path);

    let sdn_version = detect_sdn_version(&config.sdn_path);
    info!("SDN version: {}", sdn_version);
    info!("Engine version: {}", ENGINE_VERSION);

    info!("Loading sanctions lists...");
    let (entries, stats) = sanctions_screen::loader::load_all()?;
    info!("Loaded {} total entries", stats.total);

    info!("Building index...");
    let index = SdnIndex::build(entries);
    info!("Index ready");

    let db = SqlitePoolOptions::new()
        .max_connections(4)
        .connect(&format!("sqlite://{}?mode=rwc", config.db_path))
        .await?;

    sqlx::query("PRAGMA journal_mode=WAL;").execute(&db).await?;
    sqlx::query("PRAGMA synchronous=NORMAL;").execute(&db).await?;
    sqlx::query("PRAGMA temp_store=MEMORY;").execute(&db).await?;
    sqlx::query("PRAGMA journal_size_limit=67108864;").execute(&db).await?;
    sqlx::query("PRAGMA busy_timeout=5000;").execute(&db).await?;

    sqlx::query(
        r#"CREATE TABLE IF NOT EXISTS audit_log (
            id               INTEGER PRIMARY KEY AUTOINCREMENT,
            query_id         TEXT NOT NULL,
            input_name       TEXT NOT NULL,
            threshold        REAL NOT NULL,
            match_count      INTEGER NOT NULL,
            matches_json     TEXT NOT NULL,
            elapsed_ms       REAL NOT NULL,
            created_at       TEXT NOT NULL,
            requires_review  INTEGER NOT NULL DEFAULT 0,
            review_status    TEXT NOT NULL DEFAULT 'pending',
            reviewed_at      TEXT,
            review_note      TEXT,
            sdn_version      TEXT NOT NULL DEFAULT 'unknown',
            engine_version   TEXT NOT NULL DEFAULT 'unknown'
        )"#
    )
    .execute(&db)
    .await?;

    for col in &[
        "ALTER TABLE audit_log ADD COLUMN requires_review INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE audit_log ADD COLUMN review_status TEXT NOT NULL DEFAULT 'pending'",
        "ALTER TABLE audit_log ADD COLUMN reviewed_at TEXT",
        "ALTER TABLE audit_log ADD COLUMN review_note TEXT",
        "ALTER TABLE audit_log ADD COLUMN sdn_version TEXT NOT NULL DEFAULT 'unknown'",
        "ALTER TABLE audit_log ADD COLUMN engine_version TEXT NOT NULL DEFAULT 'unknown'",
    ] {
        let _ = sqlx::query(col).execute(&db).await;
    }

    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_query_id_unique
         ON audit_log (query_id)"
    )
    .execute(&db)
    .await?;

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_review_pending
         ON audit_log (requires_review, review_status, created_at DESC)"
    )
    .execute(&db)
    .await?;

    let (audit_tx, audit_rx) = mpsc::channel::<AuditEntry>(5000);
    let audit_db = db.clone();
    tokio::spawn(audit_writer(audit_db, audit_rx));

    // Spawn periodic pruning task to prevent unbounded IP map growth
    let screen_rl = Arc::new(RateLimiter::new(100, 2));  // 100 cap, 2/sec refill
    let batch_rl  = Arc::new(RateLimiter::new(10, 1));   // 10 cap, 1/10sec refill
    let reload_rl = Arc::new(RateLimiter::new(5, 1));    // 5 cap, 1/5sec refill

    {
        let s = screen_rl.clone();
        let b = batch_rl.clone();
        let r = reload_rl.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(60));
            loop {
                interval.tick().await;
                s.prune(); b.prune(); r.prune();
            }
        });
    }

    let state = Arc::new(AppState {
        index:       Arc::new(ArcSwap::from_pointee(index)),
        db,
        audit_tx,
        sdn_version: Arc::new(ArcSwap::from_pointee(sdn_version)),
        reload_lock: Arc::new(Mutex::new(())),
        rl_screen:   screen_rl,
        rl_batch:    batch_rl,
        rl_reload:   reload_rl,
        profiles:    config.profiles,
    });

    let app = Router::new()
        .route("/screen",           post(screen_handler))
        .route("/batch",            post(batch_handler))
        .route("/health",           get(health_handler))
        .route("/reload",           post(reload_handler))
        .route("/review/pending",   get(review_pending_handler))
        .route("/review/:query_id", post(review_decision_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let addr = format!("0.0.0.0:{}", config.port);
    info!("Listening on {}", addr);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}
