mod cli;
mod daemon;
mod embedded_webui;
mod local_preview;
mod mcp;
mod state_io;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use daemon::DaemonConfig;
use mcp::{McpNamespace, McpServer};

#[derive(Parser)]
#[command(name = "loom", version, about = "AgentLoom single multi-mode binary")]
struct LoomCli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    Daemon {
        #[arg(long)]
        data_dir: Option<PathBuf>,
        #[arg(long, default_value = "0.0.0.0:18790")]
        bind: SocketAddr,
        #[arg(long)]
        enable_webui: bool,
        #[arg(long)]
        webui_dist: Option<PathBuf>,
        #[arg(long, default_value = "local-device")]
        device_name: String,
        #[arg(long, default_value_t = daemon::DEFAULT_SYNC_INTERVAL_SECS)]
        sync_interval_secs: u64,
        #[arg(long)]
        enable_mdns: bool,
    },
    Inspect {
        dir: PathBuf,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    Adapter {
        #[command(subcommand)]
        action: AdapterAction,
    },
    Mcp {
        #[arg(long, value_enum, default_value_t = McpModeArg::Handoff)]
        mode: McpModeArg,
        #[arg(long)]
        data_dir: Option<PathBuf>,
        #[arg(long = "grant")]
        grants: Vec<String>,
    },
    Sync {
        #[command(subcommand)]
        action: SyncAction,
    },
    Env {
        #[command(subcommand)]
        action: EnvAction,
    },
}

#[derive(Subcommand)]
enum AdapterAction {
    Schema {
        #[arg(long)]
        json: bool,
    },
    Validate {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        workspace: Option<String>,
        #[arg(long)]
        device: Option<String>,
    },
    DryRun {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    Apply {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum McpModeArg {
    Handoff,
    Adapter,
}

#[derive(Subcommand)]
enum SyncAction {
    Status {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    Diagnose {
        #[arg(long)]
        peer: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Materialize {
        #[arg(long)]
        session: String,
        #[arg(long)]
        target_dir: PathBuf,
        #[arg(long)]
        filename: Option<String>,
        #[arg(long)]
        rewrite_from: Option<String>,
        #[arg(long)]
        rewrite_to: Option<String>,
        #[arg(long)]
        data_dir: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum EnvAction {
    Diff {
        dir: PathBuf,
        #[arg(long, default_value = "default-workspace")]
        workspace: String,
        #[arg(long)]
        source_fp: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

fn default_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("agentloom")
}

#[tokio::main]
async fn main() -> ExitCode {
    let parsed = LoomCli::parse();
    match parsed.command {
        Commands::Daemon {
            data_dir,
            bind,
            enable_webui,
            webui_dist,
            device_name,
            sync_interval_secs,
            enable_mdns,
        } => {
            tracing_subscriber::fmt()
                .with_env_filter("info")
                .with_writer(std::io::stderr)
                .init();
            let dist = if enable_webui {
                webui_dist.or_else(|| {
                    let candidate = PathBuf::from("apps/web-console/dist");
                    if candidate.exists() {
                        Some(candidate)
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let cfg = DaemonConfig {
                data_dir: data_dir.unwrap_or_else(default_data_dir),
                bind_addr: bind,
                enable_webui,
                webui_dist: dist,
                device_name,
                sync_interval_secs,
                enable_mdns,
            };
            match daemon::run_daemon(cfg).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("loom daemon error: {err}");
                    ExitCode::from(4)
                }
            }
        }
        Commands::Inspect { dir, data_dir, .. } => {
            ExitCode::from(cli::run_inspect(&dir, data_dir.as_deref()) as u8)
        }
        Commands::Adapter { action } => match action {
            AdapterAction::Schema { .. } => ExitCode::from(cli::run_adapter_schema() as u8),
            AdapterAction::Validate {
                workspace, device, ..
            } => ExitCode::from(
                cli::run_adapter_validate(workspace.as_deref(), device.as_deref()) as u8,
            ),
            AdapterAction::DryRun { data_dir, .. } => {
                let dir = data_dir.unwrap_or_else(default_data_dir);
                ExitCode::from(cli::run_adapter_dry_run(&dir) as u8)
            }
            AdapterAction::Apply { data_dir, .. } => {
                let dir = data_dir.unwrap_or_else(default_data_dir);
                ExitCode::from(cli::run_adapter_apply(&dir) as u8)
            }
        },
        Commands::Mcp {
            mode,
            data_dir,
            grants,
        } => {
            let ns = match mode {
                McpModeArg::Handoff => McpNamespace::Handoff,
                McpModeArg::Adapter => McpNamespace::Adapter,
            };
            let dir = data_dir.unwrap_or_else(default_data_dir);
            match McpServer::open(ns, &dir).and_then(|mut s| {
                for spec in grants {
                    if let Some((grant_id, path)) = spec.split_once('=') {
                        s.register_root_grant(grant_id, PathBuf::from(path));
                    }
                }
                Ok(s.run_stdio()?)
            }) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("loom mcp error: {err}");
                    ExitCode::from(4)
                }
            }
        }
        Commands::Sync { action } => match action {
            SyncAction::Status { data_dir, .. } => {
                let dir = data_dir.unwrap_or_else(default_data_dir);
                ExitCode::from(cli::run_sync_status(&dir) as u8)
            }
            SyncAction::Diagnose { peer, .. } => {
                ExitCode::from(cli::run_sync_diagnose(peer.as_deref()) as u8)
            }
            SyncAction::Materialize {
                session,
                target_dir,
                filename,
                rewrite_from,
                rewrite_to,
                data_dir,
                ..
            } => {
                let dir = data_dir.unwrap_or_else(default_data_dir);
                ExitCode::from(cli::run_sync_materialize(
                    &dir,
                    &session,
                    &target_dir,
                    filename.as_deref(),
                    rewrite_from.as_deref(),
                    rewrite_to.as_deref(),
                ) as u8)
            }
        },
        Commands::Env { action } => match action {
            EnvAction::Diff {
                dir,
                workspace,
                source_fp,
                ..
            } => ExitCode::from(cli::run_env_diff(&workspace, &dir, source_fp.as_deref()) as u8),
        },
    }
}
