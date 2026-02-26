use std::env;
use std::time::Duration;

use askama::Template;
use axum::{
    extract::State,
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use serde::Deserialize;
use tower_http::services::ServeDir;

#[derive(Clone)]
struct AppState {
    accelerator_url: String,
    client: reqwest::Client,
}

// ---------- Prometheus metric parsing ----------

#[derive(Debug, Clone, Default, Deserialize)]
struct AcceleratorMetrics {
    // Cache
    cache_hits: u64,
    cache_misses: u64,
    cache_hit_ratio: f64,
    // Disk
    disk_used_bytes: u64,
    disk_total_bytes: u64,
    disk_used_display: String,
    disk_total_display: String,
    disk_usage_pct: f64,
    // Network
    bytes_downloaded: u64,
    bytes_uploaded: u64,
    download_display: String,
    upload_display: String,
    // Connections
    connected_agents: u64,
    // System
    cpu_percent: f64,
    mem_used_bytes: u64,
    mem_used_display: String,
    // Eviction (disk pressure)
    evicted_bytes: u64,
    evicted_files: u64,
    // Status
    healthy: bool,
    version: String,
}

fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    const TB: u64 = GB * 1024;

    if bytes >= TB {
        format!("{:.2} TB", bytes as f64 / TB as f64)
    } else if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.2} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn parse_prom_value(text: &str, metric_name: &str) -> Option<f64> {
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        if line.starts_with(metric_name) {
            let rest = &line[metric_name.len()..];
            // Must be followed by whitespace or '{' — avoid partial name matches
            if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('{') {
                continue;
            }
            let value_str = if rest.starts_with('{') {
                rest.split('}').nth(1).and_then(|s| s.trim().split_whitespace().next())
            } else {
                rest.trim().split_whitespace().next()
            };
            if let Some(v) = value_str {
                return v.parse::<f64>().ok();
            }
        }
    }
    None
}

async fn fetch_metrics(state: &AppState) -> AcceleratorMetrics {
    let mut metrics = AcceleratorMetrics::default();

    // Health check via /api/agent-health
    match state
        .client
        .get(format!("{}/api/agent-health", state.accelerator_url))
        .timeout(Duration::from_secs(3))
        .send()
        .await
    {
        Ok(resp) => {
            if resp.status().is_success() {
                metrics.healthy = true;
                // Try to extract version from JSON response
                if let Ok(body) = resp.text().await {
                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                        if let Some(ver) = json.get("agentversion").and_then(|v| v.as_str()) {
                            metrics.version = ver.to_string();
                        }
                    }
                }
            }
        }
        Err(_) => {
            metrics.healthy = false;
            return metrics;
        }
    }

    // Prometheus metrics from /metrics endpoint
    let prom_text = match state
        .client
        .get(format!("{}/metrics", state.accelerator_url))
        .timeout(Duration::from_secs(5))
        .send()
        .await
    {
        Ok(resp) => resp.text().await.unwrap_or_default(),
        Err(_) => return metrics,
    };

    // --- Cache ---
    metrics.cache_hits = parse_prom_value(&prom_text, "uta_agent_protobuf_cache_hits")
        .unwrap_or(0.0) as u64;

    metrics.cache_misses = parse_prom_value(&prom_text, "uta_agent_protobuf_cache_misses")
        .unwrap_or(0.0) as u64;

    let total = metrics.cache_hits + metrics.cache_misses;
    metrics.cache_hit_ratio = if total > 0 {
        (metrics.cache_hits as f64 / total as f64) * 100.0
    } else {
        0.0
    };

    // --- Network I/O ---
    metrics.bytes_downloaded = parse_prom_value(&prom_text, "uta_agent_protobuf_bytes_in")
        .unwrap_or(0.0) as u64;

    metrics.bytes_uploaded = parse_prom_value(&prom_text, "uta_agent_protobuf_bytes_out")
        .unwrap_or(0.0) as u64;

    metrics.download_display = format_bytes(metrics.bytes_downloaded);
    metrics.upload_display = format_bytes(metrics.bytes_uploaded);

    // --- Connections ---
    metrics.connected_agents = parse_prom_value(&prom_text, "uta_agent_protobuf_connects")
        .unwrap_or(0.0) as u64;

    // --- System ---
    metrics.cpu_percent = parse_prom_value(&prom_text, "uta_agent_sys_cpu_percent")
        .unwrap_or(0.0);

    metrics.mem_used_bytes = parse_prom_value(&prom_text, "uta_agent_sys_mem_bytes_used")
        .or_else(|| parse_prom_value(&prom_text, "process_resident_memory_bytes"))
        .unwrap_or(0.0) as u64;
    metrics.mem_used_display = format_bytes(metrics.mem_used_bytes);

    // --- Eviction (disk pressure) ---
    metrics.evicted_bytes =
        parse_prom_value(&prom_text, "uta_agent_cache_bytes_evicted_unscheduled")
            .unwrap_or(0.0) as u64;

    metrics.evicted_files =
        parse_prom_value(&prom_text, "uta_agent_cache_files_evicted_unscheduled")
            .unwrap_or(0.0) as u64;

    // --- Disk (cache bytes in/out as proxy for usage) ---
    metrics.disk_used_bytes =
        parse_prom_value(&prom_text, "uta_agent_protobuf_cache_bytes_in")
            .unwrap_or(0.0) as u64;

    metrics.disk_used_display = format_bytes(metrics.disk_used_bytes);
    metrics.disk_total_display = format_bytes(metrics.disk_total_bytes);
    metrics.disk_usage_pct = if metrics.disk_total_bytes > 0 {
        (metrics.disk_used_bytes as f64 / metrics.disk_total_bytes as f64) * 100.0
    } else {
        0.0
    };

    metrics
}

// ---------- Templates ----------

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    metrics: AcceleratorMetrics,
}

#[derive(Template)]
#[template(path = "metrics_fragment.html")]
struct MetricsFragmentTemplate {
    metrics: AcceleratorMetrics,
}

// ---------- Handlers ----------

async fn index_handler(State(state): State<AppState>) -> impl IntoResponse {
    let metrics = fetch_metrics(&state).await;
    let template = IndexTemplate { metrics };
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(e) => {
            tracing::error!("Template render error: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn metrics_fragment_handler(State(state): State<AppState>) -> impl IntoResponse {
    let metrics = fetch_metrics(&state).await;
    let template = MetricsFragmentTemplate { metrics };
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(e) => {
            tracing::error!("Template render error: {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn health_handler() -> impl IntoResponse {
    StatusCode::OK
}

// ---------- Main ----------

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let accelerator_host =
        env::var("ACCELERATOR_HOST").unwrap_or_else(|_| "accelerator".to_string());
    let accelerator_port =
        env::var("ACCELERATOR_METRICS_PORT").unwrap_or_else(|_| "80".to_string());
    let accelerator_url = format!("http://{accelerator_host}:{accelerator_port}");
    let listen_port = env::var("DASHBOARD_PORT").unwrap_or_else(|_| "3000".to_string());

    tracing::info!("Accelerator URL: {accelerator_url}");
    tracing::info!("Dashboard listening on 0.0.0.0:{listen_port}");

    let state = AppState {
        accelerator_url,
        client: reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("Failed to create HTTP client"),
    };

    let app = Router::new()
        .route("/", get(index_handler))
        .route("/fragments/metrics", get(metrics_fragment_handler))
        .route("/health", get(health_handler))
        .nest_service("/static", ServeDir::new("static"))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{listen_port}"))
        .await
        .expect("Failed to bind");

    axum::serve(listener, app).await.expect("Server failed");
}
