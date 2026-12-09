use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use quorumlens::network::{request, WireRequest, WireResponse};
use quorumlens::service::{start_node, NodeConfig};
use quorumlens::types::Node;

#[derive(Parser)]
#[command(
    version,
    about = "Experimental replicated storage and crash-recovery investigations"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start one trusted loopback node. Membership is fixed to node IDs 1, 2, 3.
    Node {
        #[arg(long)]
        id: u64,
        #[arg(long)]
        listen: SocketAddr,
        #[arg(long)]
        data_dir: PathBuf,
        /// Repeat exactly three times: --peer 1=127.0.0.1:7401
        #[arg(long = "peer", required = true)]
        peers: Vec<String>,
    },
    /// Initialize the configured cluster once, through one node.
    Init {
        #[arg(long)]
        address: SocketAddr,
    },
    /// Store a value. A timeout or write_unknown response does not prove absence.
    Put {
        #[arg(long)]
        address: SocketAddr,
        key: String,
        value: String,
    },
    /// Read through the current leader with a quorum barrier.
    Get {
        #[arg(long)]
        address: SocketAddr,
        key: String,
    },
    Status {
        #[arg(long)]
        address: SocketAddr,
    },
    /// Run the controlled faulty/correct durability comparison and write a report.
    Demo {
        #[arg(long)]
        output: PathBuf,
    },
    /// Check a bounded JSON operation history (exit 0 pass, 1 fail, 2 unknown).
    Check { path: PathBuf },
    /// Execute an explicit native workload once and save observations, not a verdict.
    Record {
        #[arg(long)]
        address: SocketAddr,
        #[arg(long)]
        workload: PathBuf,
        /// New history file, reserved before any request is sent.
        #[arg(long)]
        output: PathBuf,
    },
    /// Isolate a failing whole-key history as JSON (same exit codes as check).
    Isolate {
        path: PathBuf,
        /// Exclusively write a proven failing projection as a directly checkable history.
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() {
    match run(Cli::parse()).await {
        Ok(code) => std::process::exit(code),
        Err(_) => {
            eprintln!("quorumlens: operation failed; check arguments, node availability, and storage permissions");
            std::process::exit(2);
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<i32> {
    let response = match cli.command {
        Command::Record {
            address,
            workload,
            output,
        } => {
            use quorumlens::recording::{Workload, MAX_WORKLOAD_BYTES};
            use std::io::{Read, Write};
            if cfg!(feature = "simulation") {
                anyhow::bail!("native_recording_required");
            }
            quorumlens::network::validate_address(address)?;
            let metadata = std::fs::symlink_metadata(&workload)?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                anyhow::bail!("regular_workload_required");
            }
            let mut bytes = Vec::new();
            std::fs::File::open(workload)?
                .take(MAX_WORKLOAD_BYTES as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > MAX_WORKLOAD_BYTES {
                anyhow::bail!("workload_too_large");
            }
            let workload: Workload = serde_json::from_slice(&bytes)?;
            workload.validate()?;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(output)?;
            let history = quorumlens::recording::record(address, &workload).await?;
            let mut bytes = serde_json::to_vec(&history)?;
            bytes.push(b'\n');
            file.write_all(&bytes)?;
            file.sync_all()?;
            let unknown = history
                .operations
                .iter()
                .filter(|op| matches!(op.outcome, quorumlens::history::Outcome::Unknown))
                .count();
            let rejected = history
                .operations
                .iter()
                .filter(|op| matches!(op.outcome, quorumlens::history::Outcome::Rejected))
                .count();
            println!(
                "{}",
                serde_json::json!({"recorded":history.operations.len(),"unknown_writes":unknown,"rejected":rejected,"checked":false})
            );
            return Ok(0);
        }
        Command::Demo { output } => {
            quorumlens::demo::run(&output).await?;
            println!(
                "{}",
                serde_json::json!({"demo":"complete","report":"report.html"})
            );
            return Ok(0);
        }
        Command::Check { .. } | Command::Isolate { .. } => {
            let (path, isolate, output) = match cli.command {
                Command::Check { path } => (path, false, None),
                Command::Isolate { path, output } => (path, true, output),
                _ => unreachable!(),
            };
            use std::io::Read;
            let metadata = std::fs::symlink_metadata(&path)?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                anyhow::bail!("regular_history_file_required");
            }
            let file = std::fs::File::open(path)?;
            if file.metadata()?.len() > 256 * 1024 {
                anyhow::bail!("history_too_large");
            }
            let mut bytes = Vec::new();
            file.take(256 * 1024 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > 256 * 1024 {
                anyhow::bail!("history_too_large");
            }
            let history = serde_json::from_slice(&bytes)?;
            if isolate {
                let result =
                    quorumlens::isolation::isolate(&history, quorumlens::history::DEFAULT_BUDGET)
                        .map_err(|_| anyhow::anyhow!("invalid_history"))?;
                if let (Some(path), Some(projection)) = (output, &result.isolated_history) {
                    write_history_new(&path, projection)?;
                }
                println!("{}", serde_json::to_string(&result)?);
                return Ok(match result.original.verdict {
                    quorumlens::history::Verdict::Pass => 0,
                    quorumlens::history::Verdict::Fail => 1,
                    quorumlens::history::Verdict::Unknown => 2,
                });
            }
            let result = quorumlens::history::check(&history, quorumlens::history::DEFAULT_BUDGET)
                .map_err(|_| anyhow::anyhow!("invalid_history"))?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(match result.verdict {
                quorumlens::history::Verdict::Pass => 0,
                quorumlens::history::Verdict::Fail => 1,
                quorumlens::history::Verdict::Unknown => 2,
            });
        }
        Command::Node {
            id,
            listen,
            data_dir,
            peers,
        } => {
            let peers = parse_peers(&peers)?;
            let node = start_node(NodeConfig {
                id,
                listen,
                peers,
                data_dir,
            })
            .await?;
            println!(
                "{}",
                serde_json::json!({"node":id,"listening":node.addr.to_string()})
            );
            tokio::signal::ctrl_c().await?;
            node.shutdown().await?;
            return Ok(0);
        }
        Command::Init { address } => request(address, WireRequest::Init).await?,
        Command::Put {
            address,
            key,
            value,
        } => request(address, WireRequest::Put { key, value }).await?,
        Command::Get { address, key } => request(address, WireRequest::Get { key }).await?,
        Command::Status { address } => request(address, WireRequest::Status).await?,
    };
    println!("{}", serde_json::to_string(&response)?);
    Ok(if matches!(response, WireResponse::Error { .. }) {
        1
    } else {
        0
    })
}

fn write_history_new(
    path: &std::path::Path,
    history: &quorumlens::history::History,
) -> anyhow::Result<()> {
    use std::io::Write;
    let mut bytes = serde_json::to_vec(history)?;
    bytes.push(b'\n');
    if bytes.len() > 256 * 1024 {
        anyhow::bail!("history_too_large");
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(())
}

fn parse_peers(peers: &[String]) -> anyhow::Result<BTreeMap<u64, Node>> {
    let mut result = BTreeMap::new();
    for peer in peers {
        let (id, address) = peer
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("peer_format"))?;
        let id = id.parse()?;
        let address: SocketAddr = address.parse()?;
        if result
            .insert(
                id,
                Node {
                    addr: address.to_string(),
                },
            )
            .is_some()
        {
            anyhow::bail!("duplicate_peer_id");
        }
    }
    quorumlens::service::validate_members(&result)?;
    Ok(result)
}
