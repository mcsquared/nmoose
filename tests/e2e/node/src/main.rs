use std::env;
use std::io;
use std::time::Duration;

use reqwest::Client;
use tokio::signal::unix::{SignalKind, signal};

use nmoose::is04::node_api::NodeApi;
use nmoose::is04::registration::Registration;
use nmoose::{Endpoint, Host, Node, Port, TaiTime};
use nmoose_reqwest::{ReqwestRegistration, Shutdown};
use uuid::Uuid;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        .parse_default_env()
        .init();

    let host = Host::new(&env::var("NMOOSE_HOST")?)?;
    let port: u16 = env::var("NMOOSE_PORT")?.parse()?;
    let registry = Endpoint::http(
        Host::new(&env::var("NMOOSE_REGISTRY_HOST")?)?,
        Port::new(env::var("NMOOSE_REGISTRY_PORT")?.parse()?)?,
    );

    let node = Node::new(
        Uuid::parse_str("160fccc7-62b0-46ba-a53b-5e97959c33c4")?.into(),
        Endpoint::http(host, Port::new(port)?),
        TaiTime::new(0, 0)?,
    );
    let registration = Registration::new(&node, registry);

    let client = Client::builder().timeout(Duration::from_secs(2)).build()?;
    let registration_adapter = ReqwestRegistration::new(client, registration);
    let shutdown = Shutdown::on(sigterm()?, Duration::from_secs(2));
    let registration_run = tokio::spawn(registration_adapter.run_until(shutdown));

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    axum::serve(listener, nmoose_axum::router(NodeApi::new(node)))
        .with_graceful_shutdown(sigterm()?)
        .await?;

    registration_run.await?;

    Ok(())
}

/// Resolves on SIGTERM, which `docker stop` sends. The node listens for it from
/// now on, and not only once the signal is awaited.
fn sigterm() -> io::Result<impl Future<Output = ()>> {
    let mut sigterm = signal(SignalKind::terminate())?;

    Ok(async move {
        sigterm.recv().await;
    })
}
