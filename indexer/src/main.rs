use std::path::PathBuf;
use std::time::Duration;

use indexer::feed::{Feed, router};
use indexer::pipeline::{Source, Stream, run_connection};
use indexer::program::Program;
use indexer::store::{Store, StoredRow, database_url};
use indexer::websocket::WebSocketLogs;
use indexer::yellowstone::Yellowstone;
use tokio::sync::broadcast;

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

const GRPC: &str = "yellowstone-grpc";
const WEBSOCKET: &str = "websocket-logs";

/// Keeps one source connected until the process is told to stop.
async fn keep_running<S: Source>(
    mut source: S,
    store: &Store,
    stream: &Stream,
    rows: &broadcast::Sender<StoredRow>,
) {
    let mut wait = Duration::from_secs(1);
    loop {
        let started = tokio::time::Instant::now();
        tokio::select! {
            end = run_connection(&mut source, store, stream, rows) => {
                eprintln!("indexer: connection ended ({end}); reconnecting in {}s", wait.as_secs());
            }
            _ = tokio::signal::ctrl_c() => {
                println!("indexer: stopping");
                return;
            }
        }
        // A connection that lasted earns a quick retry; one that fails at once backs off.
        if started.elapsed() > Duration::from_secs(60) {
            wait = Duration::from_secs(1);
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}

/// What to read, from where. Refuses a combination that cannot work, before anything is opened.
fn plan() -> Result<(String, &'static str, Stream), String> {
    // Each source has its own network: the owner's key streams gRPC on devnet only (D-20),
    // and the standard WebSocket on mainnet (D-21).
    let source = env_or("SOURCE", GRPC);
    let (default_network, key_variable) = match source.as_str() {
        GRPC => ("devnet", "GRPC_X_TOKEN"),
        WEBSOCKET => ("mainnet", "HELIUS_API_KEY"),
        other => {
            return Err(format!(
                "SOURCE is {other:?}; it must be {GRPC} or {WEBSOCKET}"
            ));
        }
    };
    let network = env_or("NETWORK", default_network);
    let mut programs = Vec::new();
    for name in env_or("PROGRAMS", "raydium-cpmm").split(',') {
        let program = Program::named(name.trim(), &network)?;
        if source == WEBSOCKET && !program.readable_from_logs() {
            return Err(format!(
                "{} cannot be read from {WEBSOCKET}: it writes its events as inner instructions, which a log does not carry",
                program.name()
            ));
        }
        if !programs.contains(&program) {
            programs.push(program);
        }
    }
    if source == WEBSOCKET && programs.len() != 1 {
        return Err(format!(
            "{WEBSOCKET} reads one program; PROGRAMS names {}",
            programs.len()
        ));
    }
    Ok((
        source.clone(),
        key_variable,
        Stream::new(&network, &source, programs),
    ))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let (source, key_variable, stream) = plan()?;

    let store = Store::connect(&database_url()).await?;
    store.migrate().await?;
    let version = store.server_version_num().await?;
    println!(
        "indexer: reached Postgres {}.{}",
        version / 10_000,
        version % 10_000
    );

    let (rows, _) = broadcast::channel(1024);
    let feed = Feed {
        store: store.clone(),
        subscribed: stream.clone(),
        rows: rows.clone(),
    };
    let page = PathBuf::from(env_or("FEED_DIST", "web/dist"));
    let page = page.is_dir().then_some(page);
    let address = env_or("FEED_ADDR", "127.0.0.1:8787");
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!(
        "indexer: feed on http://{address}{}",
        if page.is_some() {
            ""
        } else {
            " (API only: web/dist is not built)"
        }
    );
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router(feed, page)).await {
            eprintln!("indexer: the feed stopped: {error}");
        }
    });

    let Ok(key) = std::env::var(key_variable) else {
        // What is already stored can still be read; nothing new will arrive.
        println!(
            "indexer: {key_variable} is not set, so nothing is subscribed. Serving what is stored."
        );
        tokio::signal::ctrl_c().await?;
        return Ok(());
    };

    let names: Vec<&str> = stream.programs.iter().map(Program::name).collect();
    let ids: Vec<String> = stream
        .programs
        .iter()
        .map(|program| program.id.clone())
        .collect();
    match source.as_str() {
        GRPC => {
            let endpoint = env_or(
                "GRPC_ENDPOINT",
                "https://laserstream-devnet-ewr.helius-rpc.com",
            );
            println!(
                "indexer: {} on {} from {endpoint}",
                names.join(" and "),
                stream.scope.network
            );
            let source = Yellowstone::new(endpoint, key, ids);
            keep_running(source, &store, &stream, &rows).await;
        }
        _ => {
            // The key goes into these two addresses as a query parameter, so only the hosts are printed.
            let ws_host = env_or("WS_HOST", "wss://mainnet.helius-rpc.com");
            let rpc_host = env_or("RPC_HOST", "https://mainnet.helius-rpc.com");
            println!(
                "indexer: {} on {} from {ws_host} (log subscription; no replay, swaps only)",
                names.join(" and "),
                stream.scope.network
            );
            let source = WebSocketLogs::new(&ws_host, &rpc_host, key, ids[0].clone());
            keep_running(source, &store, &stream, &rows).await;
        }
    }
    Ok(())
}
