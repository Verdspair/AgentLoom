use std::io::{self, Read};
use std::net::SocketAddr;
use std::path::Path;

use loom_adapter::{
    ApplyRequest, Candidate, Envelope, Issue, IssueCode, MAX_STDIN_REQUEST_BYTES, Operation,
    PolicyCaps, SCHEMA_DIALECT, SCHEMA_VERSION, ScanLimits, SchemaResult, Scope, Status,
    ValidationContext, adapter_schema_digest, adapter_schema_json, inspect_directory,
    validate_candidate,
};
use loom_core::engine::{DryRunLayerOptions, LoomEngine};
use loom_net::diagnostics::{
    CandidateObservation, DataPlaneObservation, DnsObservation, FakeIpCidr, NetworkDiagnostics,
    NetworkObservations, PolicyObservation, RouteObservation, TcpObservation, TlsObservation,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub fn run_inspect(dir: &Path, data_dir: Option<&Path>) -> i32 {
    let env = if let Some(state_dir) = data_dir {
        match LoomEngine::open(state_dir) {
            Ok(mut engine) => engine.inspect_dir(
                dir,
                Scope {
                    workspace_id: "local-inspect".into(),
                    device_id: "local-device".into(),
                },
                &ScanLimits::default(),
            ),
            Err(err) => Envelope::error(
                Operation::Inspect,
                Status::Unavailable,
                vec![Issue::error(IssueCode::Unavailable, err.to_string())],
            ),
        }
    } else {
        match inspect_directory(dir, &ScanLimits::default()) {
            Ok(res) => Envelope::ok(Operation::Inspect, res),
            Err(err) => Envelope::error(
                Operation::Inspect,
                err.code.default_status(),
                vec![err.issue()],
            ),
        }
    };
    println!("{}", env.to_bounded_json_line());
    env.exit_code()
}

pub fn run_adapter_schema() -> i32 {
    let env = Envelope::ok(
        Operation::Schema,
        SchemaResult {
            schema_version: SCHEMA_VERSION,
            dialect: SCHEMA_DIALECT.to_string(),
            schema_digest: adapter_schema_digest().to_string(),
            schema: adapter_schema_json().clone(),
        },
    );
    println!("{}", env.to_bounded_json_line());
    env.exit_code()
}

pub fn run_adapter_validate(workspace: Option<&str>, device: Option<&str>) -> i32 {
    let candidate: Candidate = match read_stdin_json(Operation::Validate) {
        Ok(c) => c,
        Err(line_and_code) => {
            println!("{}", line_and_code.0);
            return line_and_code.1;
        }
    };
    let scope = Scope {
        workspace_id: workspace
            .unwrap_or(&candidate.scope.workspace_id)
            .to_string(),
        device_id: device.unwrap_or(&candidate.scope.device_id).to_string(),
    };
    let env = validate_candidate(
        &candidate,
        &ValidationContext {
            authorized_scope: scope,
        },
    );
    println!("{}", env.to_bounded_json_line());
    env.exit_code()
}

pub fn run_adapter_dry_run(data_dir: &Path) -> i32 {
    let candidate: Candidate = match read_stdin_json(Operation::DryRun) {
        Ok(c) => c,
        Err((line, code)) => {
            println!("{line}");
            return code;
        }
    };
    let mut engine = match LoomEngine::open(data_dir) {
        Ok(e) => e,
        Err(err) => {
            let env: Envelope<Value> = Envelope::error(
                Operation::DryRun,
                Status::Unavailable,
                vec![Issue::error(IssueCode::Unavailable, err.to_string())],
            );
            println!("{}", env.to_bounded_json_line());
            return env.exit_code();
        }
    };
    let scope = candidate.scope.clone();
    let env = engine.dry_run_adapter(
        &candidate,
        scope,
        &DryRunLayerOptions::default(),
        &PolicyCaps::default(),
        &ScanLimits::default(),
    );
    println!("{}", env.to_bounded_json_line());
    env.exit_code()
}

pub fn run_adapter_apply(data_dir: &Path) -> i32 {
    let req: ApplyRequest = match read_stdin_json(Operation::Apply) {
        Ok(r) => r,
        Err((line, code)) => {
            println!("{line}");
            return code;
        }
    };
    let mut engine = match LoomEngine::open(data_dir) {
        Ok(e) => e,
        Err(err) => {
            let env: Envelope<Value> = Envelope::error(
                Operation::Apply,
                Status::Unavailable,
                vec![Issue::error(IssueCode::Unavailable, err.to_string())],
            );
            println!("{}", env.to_bounded_json_line());
            return env.exit_code();
        }
    };
    let env = engine.apply_adapter(&req);
    println!("{}", env.to_bounded_json_line());
    env.exit_code()
}

pub fn run_sync_status(data_dir: &Path) -> i32 {
    match LoomEngine::open(data_dir) {
        Ok(engine) => {
            let snapshots = engine.rollback.list_snapshots(None).unwrap_or_default();
            let pending_commits = engine
                .rollback
                .recover_pending_commits()
                .unwrap_or_default();
            let out = json!({
                "apiVersion": 1,
                "status": "ok",
                "activeAdapters": engine.active_adapters().len(),
                "pendingDrafts": engine.pending_drafts().len(),
                "rollbackSnapshots": snapshots.len(),
                "pendingJournalCommits": pending_commits.len(),
                "latestEventSeq": engine.event_bus.latest_seq(),
            });
            println!("{}", serde_json::to_string(&out).unwrap_or_default());
            0
        }
        Err(err) => {
            let out = json!({
                "apiVersion": 1,
                "status": "unavailable",
                "error": err.to_string(),
            });
            println!("{}", serde_json::to_string(&out).unwrap_or_default());
            4
        }
    }
}

pub fn run_sync_diagnose(peer_addr: Option<&str>) -> i32 {
    let diag = NetworkDiagnostics::new([FakeIpCidr::default()]);
    let parsed: Option<SocketAddr> = peer_addr.and_then(|s| s.parse().ok());
    let observations = match parsed {
        Some(addr) => {
            let tcp_ok =
                std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(600))
                    .is_ok();
            NetworkObservations {
                policy: PolicyObservation::Allowed,
                candidate: CandidateObservation::Static(addr),
                dns: DnsObservation::LiteralAddress,
                route: RouteObservation::Permitted {
                    destination: addr,
                    source: addr.ip(),
                },
                tcp: if tcp_ok {
                    TcpObservation::Connected
                } else {
                    TcpObservation::Refused
                },
                tls: TlsObservation::NotObserved,
                data_plane: DataPlaneObservation::NotObserved,
            }
        }
        None => NetworkObservations {
            policy: PolicyObservation::Allowed,
            candidate: CandidateObservation::NotFound,
            dns: DnsObservation::NotObserved,
            route: RouteObservation::NotObserved,
            tcp: TcpObservation::NotObserved,
            tls: TlsObservation::NotObserved,
            data_plane: DataPlaneObservation::NotObserved,
        },
    };
    let report = diag.evaluate(&observations);
    println!("{}", serde_json::to_string(&report).unwrap_or_default());
    0
}

fn read_stdin_json<T: DeserializeOwned>(op: Operation) -> Result<T, (String, i32)> {
    let mut buf = Vec::new();
    let limit = (MAX_STDIN_REQUEST_BYTES + 1) as u64;
    if io::stdin().take(limit).read_to_end(&mut buf).is_err() {
        let env: Envelope<Value> = Envelope::error(
            op,
            Status::Invalid,
            vec![Issue::error(IssueCode::BadInput, "failed to read stdin")],
        );
        return Err((env.to_bounded_json_line(), env.exit_code()));
    }
    if buf.len() > MAX_STDIN_REQUEST_BYTES {
        let env: Envelope<Value> = Envelope::error(
            op,
            Status::Invalid,
            vec![Issue::error(
                IssueCode::Limit,
                "stdin payload exceeded 512 KiB limit",
            )],
        );
        return Err((env.to_bounded_json_line(), env.exit_code()));
    }
    serde_json::from_slice(&buf).map_err(|_| {
        let env: Envelope<Value> = Envelope::error(
            op,
            Status::Invalid,
            vec![Issue::error(
                IssueCode::BadInput,
                "stdin must be a single valid JSON object",
            )],
        );
        (env.to_bounded_json_line(), env.exit_code())
    })
}
