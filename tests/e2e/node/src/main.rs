use std::env;
use std::time::Duration;

use reqwest::Client;

use nmoose::is04::node_api::NodeApi;
use nmoose::is04::registration::Registration;
use nmoose::{Endpoint, Host, Node, Port, TaiTime};
use nmoose_reqwest::ReqwestRegistration;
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
    tokio::spawn(ReqwestRegistration::new(client, registration).run());

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    axum::serve(listener, nmoose_axum::router(NodeApi::new(node))).await?;

    Ok(())
}
