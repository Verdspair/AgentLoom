<p align="center">
  <img src="docs/assets/logo.svg" width="96" height="96" alt="AgentLoom" />
</p>

<h1 align="center">AgentLoom</h1>

<p align="center">
  Decentralized, local-first session synchronization and cross-agent handoff for AI coding agents.
</p>

<p align="center">
  <a href="https://github.com/Verdspair/AgentLoom/actions/workflows/ci.yml"><img src="https://github.com/Verdspair/AgentLoom/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <img src="https://img.shields.io/badge/rust-edition%202024-orange" alt="Rust Edition 2024" />
  <img src="https://img.shields.io/badge/desktop-Tauri%202-24C8DB" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT License" />
</p>

---

**AgentLoom** synchronizes conversation history and structured handoff context across devices and heterogeneous AI coding agents over your local network. It runs as a single multi-mode Rust binary (`loom`) with an embedded web console and a Tauri 2 desktop launcher—requiring no cloud accounts, no central server, no SSH setup, and no hardcoded vendor presets.

## Key Features

- **Decentralized LAN P2P Sync, Multi-Layer Discovery & LWW Route/Policy Sync**: Equal peer nodes discover each other automatically via parallel **UDP LAN Broadcast (`UDP 18791`) + mDNS (`_agentloom._tcp.local.`) + bounded active LAN/upstream `/24` HTTP probing (`TCP 18790`)**, with first-class **asymmetric double-NAT** inbound catalog push and inbound-aware connection/diagnostics. Configure AI-app-centric **`SyncRoute`** rules (`/api/v1/routes`) for **1-to-many fan-out**, **same-device cross-app routes**, scope selection (**all sessions or selected workspaces / standalone / sessions**), direction (**one-way / bidirectional / paused**), target placement (**library-only / auto-match / specific folder / `new_dir` workspace creation / standalone**), plus per-peer pause and multi-hop relay toggles—all routes and policies replicate across peers via deterministic **Last-Write-Wins (LWW)** convergence.
- **Cross-Version Compatibility**: Peers negotiate protocol ranges via `/api/v1/peer/info` and request headers (`X-AgentLoom-Protocol`, `X-AgentLoom-Version`) with tolerant JSON deserialization.
- **Zero-Preset Guided Discovery, Git Repo Matching & Conversational AI Setup**: Connect any open-source or closed-source AI tool via a 2-step flow (user-triggered generic local app finder -> mirrored `Workspace / Standalone -> Session` sync-scope picker), automatic sanitized Git `origin` remote fingerprinting across differing local folder names (plus 1-click binding for unmapped remote workspaces), conversational AI-assisted setup over the local service (`http://127.0.0.1:18790` or `loom mcp --mode adapter`), validated Adapter YAML v1 definitions, or one-click sanitized template reuse from connected peers.
- **Universal Handoff Layer (UHL v1.0) & Full-Text Search**: Normalizes extracted logs and SQLite allowlist slices into deterministic JCS-hashed records indexed in local `catalog.sqlite` (FTS5), exportable as Markdown/JSON, local MCP resources (`loom mcp --mode handoff`), or optional OpenAI-compatible refinement.
- **Safe Native Writeback, Cross-App Handoff, Consolidation & Rollback**: Write sessions back manually or via **route-driven auto-delivery** as **native JSONL** (for transparent text/JSONL agents, with subdirectory preservation, case-insensitive cross-OS path rewriting, and `materialized-ledger.json` echo-loop prevention), **cross-app safe UHL handoff JSONL** or **AI-consolidated Markdown** (`.agentloom/handoffs`, leaving target app databases untouched), or **baseline-device / AI-consolidated overwrite** (including automatic `new_dir` target workspace creation), plus multi-device workspace alignment (`GET /api/v1/workspaces/{id}/multi-device-context`, `POST /api/v1/workspaces/{id}/consolidate` supporting baseline-device override, discuss-with-AI prompts, or auto consolidation)—guarded by active-write queueing and automatic pre-write snapshots (`RollbackVault`, default retention 10).
- **Zero-Install Mobile WebUI & Native Desktop Shell**: `loom` embeds the React/Vite console (`--features embed-webui`) with an offline SVG QR code for instant phone browser access; the Tauri 2 launcher (`AgentLoom.app` / `AgentLoom.exe`) auto-starts the bundled sidecar, stays resident in the system tray, and provides native OS folder pickers.

## Architecture

```mermaid
flowchart LR
  subgraph DeviceA["Device A (macOS / Windows / Linux)"]
    UI_A["Desktop Shell (Tauri 2) / Browser"] -->|"Tauri IPC / HTTP + WS"| DA["loom daemon (:18790)"]
    DA -->|"read-only allowlist"| AG_A["Local Agent Data"]
    DA -->|"FTS5 / snapshots"| ST_A["Local Data Dir (catalog.sqlite, outbox/inbox, rollback)"]
  end

  subgraph DeviceB["Device B / Mobile Browser"]
    DA <-->|"UDP Broadcast (18791) + mDNS (5353) + HTTP/JSON (18790)"| DB["loom daemon (:18790)"]
    DB --> UI_B["Desktop Shell / Mobile Browser"]
  end
```

### Workspace Layout

| Path | Responsibility |
|---|---|
| `crates/loom-adapter` | Declarative Adapter YAML v1 (offline Draft 2020-12 Schema), 4-layer inheritance, cross-OS `PathRef`, directory inspector, and 4 collection blocks (`TextLogBlock`, `SqliteSliceBlock`, `WorkspaceAssetBlock`, `AgentGraphBlock`). |
| `crates/loom-core` | `LoomEngine`, content-addressed `AuthorityStore`, `SyncPipeline` (with bounded `raw_sessions` & echo-loop `materialized-ledger`), LWW `MeshPolicyStore` (`SyncRoute`, `PairSyncPolicy`, `DeliveryPolicy` in `policy.rs`), generic JSONL & Git `origin` `session_meta`, UHL v1.0 extraction & optional refiner, FTS5 `catalog.sqlite`, `EventBus`, `RollbackVault`, `ApplyCoordinator`, native/UHL `materialize`, and `EnvCoordinator`. |
| `crates/loom-net` | Direct HTTP/JSON `PeerClient`, cross-version compatibility negotiation, interface-aware LAN/overlay IPv4 detection (`lan_ip`), 3-layer LAN discovery (UDP broadcast `18791` + mDNS + bounded active subnet probe), DHCP peer roaming, and hostname/IP diagnostics. |
| `crates/loom-bin` | Single multi-mode `loom` binary (`daemon`, `inspect`, `adapter`, `mcp`, `sync`, `env`) with modular HTTP/WS daemon (`peers`, `policies`, `routes`, `delivery`, `consolidate`, `sessions`, `adapters`, `workspaces`, `settings`), generic `local_preview`, and optional compile-time `embed-webui` embedding. |
| `apps/web-console` | Flattened bilingual (`zh-CN`/`en`) 4-nav console (`会话` / `同步` / `设备` / `设置`, max 1 sub-view, client-native adaptation) built with React 19, TypeScript, Vite 6, Tailwind v4, CodeMirror 6, `@xyflow/react`, ECharts, and offline `qrcode` SVG. |
| `apps/desktop-mobile` | Tauri 2 shell bundling `loom` via official `externalBin` sidecar, locale-aware system tray, native close/Dock behaviors, and OS folder picker (`tauri-plugin-dialog`). |
| `scripts/` | `repo_check.py` (zero-comment & privacy gate) and `stage_sidecar.py` (cross-platform `embed-webui` sidecar staging). |

## Quick Start

### Prerequisites

- Rust stable toolchain (Edition 2024)
- Node.js 22+ and `pnpm` 10
- Python 3 (for `scripts/repo_check.py` and `scripts/stage_sidecar.py`)

### Run Locally from Source

```bash
pnpm install
pnpm build:web
cargo run -p loom-bin --features embed-webui -- daemon --enable-webui --enable-mdns
```

Open the printed LAN URL (default `http://127.0.0.1:18790` or `http://<LAN-IP>:18790`) in a browser, or click **Mobile QR / 手机扫码** in **Devices / 设备** from a desktop client to scan from a phone on the same Wi-Fi.

### Build Desktop Launcher

```bash
pnpm tauri:build
```

This builds `apps/web-console/dist`, compiles `loom` with `--features embed-webui`, stages it as the Tauri sidecar, and produces the native platform installer (`.app` / `.dmg` on macOS, bilingual NSIS `-setup.exe` on Windows with Desktop + Start Menu shortcuts and automatic program-bound LAN-only `TCP 18790` / `UDP 18791` / `UDP 5353` firewall setup, and `.deb` / `.AppImage` on Linux).

### CLI Reference

```bash
# Start the local daemon with embedded WebUI and mDNS discovery
loom daemon --bind 0.0.0.0:18790 --enable-webui --enable-mdns

# Inspect an agent directory read-only (bounded structural report, no record values)
loom inspect <dir> --json

# Adapter schema, validation, dry-run, and apply
loom adapter schema --json
loom adapter validate --json < candidate.json
loom adapter dry-run --json < candidate.json
loom adapter apply --json < apply.json

# Expose local stdio MCP server (handoff read-only or adapter configuration)
loom mcp --mode handoff
loom mcp --mode adapter --grant root1=<dir>

# Sync status, peer diagnostics, and safe JSONL materialization
loom sync status --json
loom sync diagnose --peer 192.0.2.10:18790 --json
loom sync materialize --session <id> --target-dir <dir> --json

# Inspect workspace lockfile fingerprint and local environment delta preview
loom env diff <dir> --json
```

## Networking & Permissions

AgentLoom communicates over **UDP LAN Broadcast (`UDP 18791`)**, **mDNS (`UDP 5353`)**, and **LAN HTTP/JSON (`TCP 18790`)**—plus automatic DHCP peer IP roaming by persistent `deviceId` and secondary support for Mesh VPN overlay addresses (Tailscale `100.64.0.0/10` / ZeroTier / WireGuard). It does **not** use SSH or cloud accounts.

| Platform | In-App Auth | First-Run OS Permission |
|---|---|---|
| macOS | None | Allow Local Network access when prompted by macOS |
| Windows | None | Program-bound LAN-only `TCP 18790` / `UDP 18791` / `UDP 5353` rules configured automatically by NSIS installer |
| Linux | None | Allow LAN `TCP 18790` if `ufw` / `firewalld` is enabled |
| Mobile Browser | None | None (connect to the same Wi-Fi and scan the QR code) |

## Platform Support & Verification

| Target | Status | Notes |
|---|---|---|
| macOS (`aarch64`) | Verified on hardware | Full test suite, `AgentLoom.app` / `.dmg` launcher (~13 MiB idle daemon RSS), mDNS, embedded WebUI |
| Windows 11 (`x86_64`) | Verified on hardware | Full native Rust test suite, `AgentLoom.exe` + `loom.exe` silent sidecar launch, cross-subnet Mac ↔ Windows sync |
| Linux (`x86_64`) | Verified in CI | `ubuntu-latest` GitHub Actions (`repo_check`, `fmt`, `clippy`, workspace & `embed-webui` tests); desktop GUI bundle untested on hardware |
| Mobile Browser | Verified on mobile viewport | Zero-install access via embedded WebUI + offline QR code |
| Android APK / Termux | Planned / untested | Tauri mobile Cargo gating ready; hardware APK/Termux build pending |

## Development & Quality Checks

Run the full repository gate before pushing:

```bash
pnpm check
```

This executes:
1. `python3 scripts/repo_check.py` (zero source comments, privacy/path/token leak scan, ignored artifact checks)
2. `cargo fmt --all -- --check`
3. `cargo clippy --workspace --all-targets -- -D warnings`
4. `cargo test --workspace`
5. `pnpm typecheck`, `pnpm test:web`, and `pnpm build:web`

## Documentation

- [ADR-0003 · Decentralized Keyless Architecture](docs/adr/0003-radical-simplicity-no-keys-no-admin.md)
- [Boundaries & Verification Status](docs/architecture/00-boundaries.md)
- [System Overview](docs/architecture/01-system-overview.md)
- [Sync Engine & Declarative Adapters](docs/architecture/02-sync-and-adapters.md)
- [Networking, Multi-Hop Gossip & Compatibility](docs/architecture/04-networking-and-devices.md)
- [Console Specification](docs/architecture/05-gui-console-spec.md)
- [Adapter YAML v1 Specification](docs/specs/adapter-schema.md)
- [UHL v1.0 & Materialization Specification](docs/specs/uhl-handoff-schema.md)
- [Roadmap](docs/roadmap.md)

## License

[MIT](Cargo.toml)
