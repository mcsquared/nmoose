//! Carries a node's [`Registration`] to a registry with `reqwest`.
//!
//! [`ReqwestRegistration::run`] asks the registration what to do next, sends each
//! [`NextRequest::Now`] over HTTP, sleeps for each [`NextRequest::Later`], and returns on
//! [`NextRequest::Never`]. It tells each request what came back, a status or no response,
//! as it is. The request decides what a status means, and the registration when to send
//! again.
//!
//! # Examples
//!
//! ```no_run
//! # use std::time::Duration;
//! # use nmoose::{Endpoint, Host, Node, NodeId, Port, TaiTime, is04::registration::Registration};
//! # use reqwest::Client;
//! # use uuid::Uuid;
//! # #[tokio::main]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let endpoint = Endpoint::http(Host::new("node")?, Port::new(8080)?);
//! # let node = Node::new(NodeId::from(Uuid::new_v4()), endpoint, TaiTime::new(0, 0)?);
//! let registry = Endpoint::http(Host::new("127.0.0.1")?, Port::new(8010)?);
//!
//! let registration = Registration::new(&node, registry);
//!
//! let client = Client::builder().timeout(Duration::from_secs(2)).build()?;
//! let reqwest_adapter = nmoose_reqwest::ReqwestRegistration::new(client, registration);
//!
//! reqwest_adapter.run().await;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(missing_debug_implementations)]

use std::error::Error;

use reqwest::Client;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};

use nmoose::is04::registration::{self, NextRequest, Registration};

/// Wraps a registration and carries its requests to a registry, feeds back responses, and sleeps
/// until a next request is due.
#[derive(Debug)]
pub struct ReqwestRegistration {
    client: Client,
    registration: Registration,
}

impl ReqwestRegistration {
    /// Creates a [`ReqwestRegistration`] with a user-supplied [`reqwest::Client`]. TLS, proxy and
    /// timeouts are configured on the [`Client`].
    ///
    /// The adapter waits for the answer to a request before it sends the next one. A heartbeat
    /// is late when the answer to the request before it takes longer than the 5 seconds between
    /// them, and without a timeout on the [`Client`], no heartbeat follows a request that is
    /// never answered. IS-04 says:
    ///
    /// > "It is therefore advised that Nodes use the heartbeat interval to define their
    /// > connection timeouts for `/health/nodes/{nodeId}` POST requests."
    /// >
    /// > [Behaviour: Registration, Node Encounters HTTP 500 (or other 5xx), Inability To Connect, Or A Timeout](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-500-or-other-5xx-inability-to-connect-or-a-timeout)
    pub fn new(client: Client, registration: Registration) -> Self {
        Self {
            client,
            registration,
        }
    }

    /// Carries the registration to a registry, asking [`Registration::next_request`] in a loop.
    /// It returns only when the registration returns [`NextRequest::Never`], which a
    /// registration that sends heartbeats does not.
    ///
    /// It is usually spawned next to the Node API server.
    pub async fn run(mut self) {
        loop {
            match self.registration.next_request(now()) {
                NextRequest::Now(request) => {
                    let answer = self.send(&request).await;
                    self.tell(request, answer);
                }
                NextRequest::Later(wait) => tokio::time::sleep(wait).await,
                NextRequest::Never => return,
            }
        }
    }

    /// Tells the `request` what came back: a status, or no answer.
    fn tell(&mut self, request: registration::Request, answer: Result<u16, reqwest::Error>) {
        match answer {
            Ok(status) => {
                log::info!("{} {} -> {status}", method(&request), request.url());
                request.answered(status, now(), &mut self.registration);
            }
            Err(error) => {
                log::warn!(
                    "{} {} -> no answer: {}",
                    method(&request),
                    request.url(),
                    with_causes(&error.without_url())
                );
                request.unanswered(now(), &mut self.registration);
            }
        }
    }

    /// Sends the `request`.
    fn send(
        &self,
        request: &registration::Request,
    ) -> impl Future<Output = Result<u16, reqwest::Error>> + use<> {
        let builder = self.client.request(method(request), request.url());
        let builder = match (request.body(), request.method()) {
            (Some(body), _) => builder
                .header(CONTENT_TYPE, request.content_type())
                .body(body.to_string()),
            // reqwest leaves the length out where there is no body.
            (None, registration::Method::Post) => builder.header(CONTENT_LENGTH, 0),
            (None, registration::Method::Delete) => builder,
        };

        async move { builder.send().await.map(|answer| answer.status().as_u16()) }
    }
}

fn method(request: &registration::Request) -> reqwest::Method {
    match request.method() {
        registration::Method::Post => reqwest::Method::POST,
        registration::Method::Delete => reqwest::Method::DELETE,
    }
}

/// Tests run on tokio's clock, which they may pause. The core only knows `std::time`,
/// so its `now` comes from tokio's clock too.
fn now() -> std::time::Instant {
    tokio::time::Instant::now().into_std()
}

fn with_causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }

    text
}

#[cfg(test)]
mod tests;
