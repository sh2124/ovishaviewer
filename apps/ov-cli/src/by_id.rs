//! Connecting over the internet by 9-digit ID: `ovv server`, `ovv host --server`,
//! `ovv view <ID> --server`.

use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use ov_net::rendezvous::{self, DEFAULT_SERVER_PORT, ID_TAKEN, IdServer, Presence};
use ov_net::{DeviceIdentity, NetError, Session, format_id};

/// `host`, `host:port`, `ip` or `ip:port` → an address (port 21116 if none given).
pub fn server_addr(text: &str) -> Result<SocketAddr> {
    let with_port = if text.parse::<SocketAddr>().is_ok()
        || text
            .rsplit_once(':')
            .is_some_and(|(h, p)| !h.is_empty() && !h.contains(':') && p.parse::<u16>().is_ok())
    {
        text.to_string()
    } else if text.contains(':') {
        format!("[{text}]:{DEFAULT_SERVER_PORT}")
    } else {
        format!("{text}:{DEFAULT_SERVER_PORT}")
    };
    let addrs: Vec<SocketAddr> =
        with_port.to_socket_addrs().with_context(|| format!("finding the ID server \"{text}\""))?.collect();
    addrs
        .iter()
        .find(|a| a.is_ipv4())
        .or_else(|| addrs.first())
        .copied()
        .ok_or_else(|| anyhow!("the ID server \"{text}\" has no address"))
}

/// `ovv server`: runs the ID server until stopped.
pub fn run_server(port: u16, data: Option<PathBuf>) -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let _rt = rt.enter();
    let server = Arc::new(
        IdServer::bind(port, data.clone()).with_context(|| format!("listening on UDP port {port}"))?,
    );
    let (known, _) = server.counts();
    println!("OvishaViewer ID server on UDP port {}", server.local_port()?);
    match &data {
        Some(p) => println!("Keeps device IDs and public keys in {} ({known} known)", p.display()),
        None => println!("Keeps device IDs and public keys in memory only (use --data to keep them)"),
    }
    println!("Stores nothing else. Screens, input and passwords never pass through here.");
    let watch = server.clone();
    rt.spawn(async move {
        let mut last = (usize::MAX, usize::MAX);
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let now = watch.counts();
            if now != last {
                println!("{} devices known, {} online", now.0, now.1);
                last = now;
            }
        }
    });
    rt.block_on(server.run());
    Ok(())
}

/// Keeps this host registered with the ID server, and opens the router for each viewer
/// the server announces. Runs in the background for as long as the host runs.
pub fn spawn_presence(
    rt: &tokio::runtime::Runtime,
    endpoint: ov_net::Endpoint,
    server: SocketAddr,
    key: PathBuf,
) {
    rt.spawn(async move {
        let mut identity = match DeviceIdentity::load_or_create(&key) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("Could not load the device key {}: {e}. Not reachable by ID.", key.display());
                return;
            }
        };
        let mut shown = None;
        let mut wait = Duration::from_secs(1);
        loop {
            match Presence::register(&endpoint, server, &identity).await {
                Ok(mut presence) => {
                    wait = Duration::from_secs(1);
                    if shown != Some(presence.id) {
                        println!();
                        println!("    Your ID:   {}", format_id(presence.id));
                        println!();
                        println!(
                            "Anyone on the internet with your ID and password can connect: ovv view {} --server {server}",
                            presence.id
                        );
                        println!("(the ID server sees you at {})", presence.public_addr);
                        shown = Some(presence.id);
                    }
                    while let Ok(viewer) = presence.next_punch().await {
                        println!("A viewer at {viewer} is looking for you; opening the way.");
                        rendezvous::punch(&endpoint, viewer);
                    }
                    eprintln!("Lost the ID server; reconnecting.");
                }
                Err(NetError::Denied(reason)) if reason == ID_TAKEN => {
                    eprintln!("Another device already has ID {}; making a new one.", format_id(identity.id()));
                    match DeviceIdentity::replace(&key) {
                        Ok(i) => identity = i,
                        Err(e) => {
                            eprintln!("Could not make a new device key: {e}");
                            return;
                        }
                    }
                    continue;
                }
                Err(e) => eprintln!("ID server {server}: {e}. Retrying in {} s.", wait.as_secs()),
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(Duration::from_secs(30));
        }
    });
}

/// Finds `id` through the ID server, then connects straight to it.
pub async fn connect(id: u32, server: SocketAddr, name: &str, password: &str) -> Result<Session> {
    let endpoint = ov_net::client_endpoint(server.is_ipv6())?;
    println!("Asking the ID server {server} where {} is...", format_id(id));
    let found = rendezvous::lookup(&endpoint, server, id)
        .await
        .with_context(|| format!("asking the ID server {server}"))?;
    let Some(found) = found else {
        bail!("{} is not online (or the ID is wrong)", format_id(id));
    };
    println!("Found it at {}. Connecting directly; the ID server is not involved from here.", found.addr);
    // The host starts opening its router as we start sending, so the first packets may be
    // dropped; QUIC resends them. Allow a little longer than on a LAN.
    ov_net::connect_with(endpoint, found.addr, name, password, Duration::from_secs(10)).await.with_context(
        || {
            format!(
                "connecting to {}. The host is online, so a router or firewall on the way may be \
                 blocking direct connections (relay fallback is not built yet)",
                found.addr
            )
        },
    )
}
