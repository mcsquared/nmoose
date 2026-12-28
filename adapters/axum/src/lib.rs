//! Serves a node's [`NodeApi`] with `axum`.
//!
//! [`router`] turns each HTTP request below [`NodeApi::ROOT`] into a [`node_api::Request`] and
//! the [`node_api::Answer`] into an HTTP response. The Node API decides what is found at a
//! path, and with which status.
//!
//! # Examples
//! ```no_run
//! # use nmoose::{Endpoint, Host, Node, NodeId, Port, TaiTime, is04::node_api::NodeApi};
//! # use uuid::Uuid;
//! # #[tokio::main]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let endpoint = Endpoint::http(Host::new("node")?, Port::new(8010)?);
//! # let node = Node::new(NodeId::from(Uuid::new_v4()), endpoint, TaiTime::new(0, 0)?);
//! let node_api = NodeApi::new(node);
//!
//! let router = nmoose_axum::router(node_api);
//!
//! let listener = tokio::net::TcpListener::bind(("0.0.0.0", 8010)).await?;
//! axum::serve(listener, router).await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(missing_debug_implementations)]

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::State,
    http::{StatusCode, Uri},
    response::{AppendHeaders, IntoResponse, Response},
    routing::any,
};
use nmoose::is04::node_api::{self, NodeApi};

/// Transforms the [`NodeApi`] into an `axum` [`Router`] that claims the subtree
/// below [`NodeApi::ROOT`]. It currently accepts any method there. The returned
/// [`Router`] can be merged into a user-supplied [`Router`] with [`Router::merge`],
/// which serves the root itself and everything outside the subtree.
pub fn router(api: NodeApi) -> Router {
    Router::new()
        .route(&format!("{}/{{*path}}", NodeApi::ROOT), any(answer))
        .with_state(Arc::new(api))
}

async fn answer(State(api): State<Arc<NodeApi>>, uri: Uri) -> Response {
    let request = node_api::Request::new(uri.path());
    let answer = api.answer(&request);
    let status =
        StatusCode::from_u16(answer.status().code()).expect("an API status as HTTP status");

    let headers = AppendHeaders(answer.headers().to_vec());
    let body = Body::from(answer.body().to_string());

    (status, headers, body).into_response()
}
