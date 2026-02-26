# Unity Accelerator + Rust Dashboard

Self-hosted [Unity Accelerator](https://docs.unity3d.com/Manual/UnityAccelerator.html) with a lightweight Rust-based status dashboard.

The accelerator caches imported assets so team members don't re-import them locally — significantly speeding up Unity Editor workflows.

## Architecture

```
┌─────────────────┐     ┌──────────────────┐
│  Unity Editors   │────▶│   Accelerator    │
│  (port 10080)    │     │  unity/accelerator│
└─────────────────┘     └────────┬─────────┘
                                 │ :80 (internal)
                        ┌────────▼─────────┐
                        │    Dashboard      │
                        │  Axum + HTMX      │
                        │  (port 3000)      │
                        └──────────────────┘
```

- **Accelerator** — `0.0.0.0:10080` (exposed) for Unity Editor connections
- **Dashboard** — `127.0.0.1:3000` (localhost only) for monitoring
- Dashboard scrapes Prometheus metrics from the accelerator's internal port 80

## Quick Start

```bash
# Clone
git clone https://github.com/<your-user>/unity-accelerator.git
cd unity-accelerator

# Configure
cp .env.example accelerator.env
# Edit accelerator.env if needed

# Run
docker compose up -d
```

## Unity Editor Setup

In Unity Editor, go to **Edit → Preferences → Cache Server** (or **Project Settings → Editor → Cache Server**):

| Setting | Value |
|---------|-------|
| Mode | Enabled |
| IP Address | `<your-server-ip>` |
| Port | `10080` |

## Dashboard

Open `http://localhost:3000` on the host machine. The dashboard shows:

- **Cache hit ratio** — hits vs misses
- **Editor connections** — active Unity Editor connections
- **CPU & Memory** — accelerator resource usage
- **Cache storage** — bytes stored, eviction pressure
- **Network I/O** — bytes in/out

Auto-refreshes every 5 seconds via HTMX.

## Configuration

### accelerator.env

| Variable | Description | Default |
|----------|-------------|---------|
| `COLLAB_REGISTRATION_TOKEN` | Auth token for the accelerator | _(none)_ |
| `DISABLE_USAGE_STATS` | Disable anonymous telemetry | `yes` |

### Dashboard environment (docker-compose.yml)

| Variable | Description | Default |
|----------|-------------|---------|
| `ACCELERATOR_HOST` | Accelerator hostname | `accelerator` |
| `ACCELERATOR_METRICS_PORT` | Metrics port on accelerator | `80` |
| `DASHBOARD_PORT` | Dashboard listen port | `3000` |
| `RUST_LOG` | Log level | `info` |

## Ports

| Port | Binding | Purpose |
|------|---------|---------|
| `10080` | `0.0.0.0` | Unity Editor ↔ Accelerator (Protobuf) |
| `3000` | `127.0.0.1` | Dashboard web UI (localhost only) |

## Tech Stack

- **Accelerator**: [unity/accelerator](https://hub.docker.com/r/unity/accelerator) Docker image
- **Dashboard**: Rust (Axum + Askama + HTMX)
- **Deployment**: Docker Compose

## License

MIT
