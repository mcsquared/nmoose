//! Carries a node's [`Registration`] to a registry with `reqwest`.
//!
//! [`ReqwestRegistration::run_until`] asks the registration what to do next, sends each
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
//! # use nmoose_reqwest::{ReqwestRegistration, Shutdown};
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
//! let reqwest_adapter = ReqwestRegistration::new(client, registration);
//!
//! // On Ctrl-C, the node has 4 seconds to remove itself from the registry.
//! let ctrl_c = async {
//!     tokio::signal::ctrl_c()
//!         .await
//!         .expect("Ctrl-C can be listened for");
//! };
//! let shutdown = Shutdown::on(ctrl_c, Duration::from_secs(4));
//!
//! reqwest_adapter.run_until(shutdown).await;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(missing_debug_implementations)]

use std::error::Error;
use std::fmt;
use std::pin::Pin;
use std::time::Duration;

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

    /// Carries the registration to a registry, asking [`Registration::next_request`] in a
    /// loop, until the `shutdown` begins. Then it tells the registration that the node shuts
    /// down, carries what the registration still sends, and returns. See
    /// [`Registration::shut_down`].
    ///
    /// A shutdown ends the wait for the next request. The adapter still waits for the answer
    /// to a request that is on the wire, and tells it to the registration. Once the grace
    /// period of the `shutdown` is over, the adapter returns, and does not wait for an
    /// answer that is still due.
    ///
    /// It also returns once the registration has nothing left to send, see
    /// [`NextRequest::Never`].
    ///
    /// It is usually spawned next to the Node API server.
    pub async fn run_until(mut self, mut shutdown: Shutdown) {
        // The request that is on the wire when the node shuts down, if there is one.
        let on_the_wire = loop {
            match self.registration.next_request(now()) {
                NextRequest::Now(request) => {
                    let mut answer = Box::pin(self.send(&request));
                    tokio::select! {
                        // An answer that has arrived counts, even if the node shuts down.
                        biased;
                        answer = &mut answer => self.tell(request, answer),
                        () = shutdown.begins() => break Some((request, answer)),
                    }
                }
                NextRequest::Later(wait) => tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = shutdown.begins() => break None,
                },
                NextRequest::Never => return,
            }
        };

        self.registration.shut_down();
        shutdown.allows(self.finish(on_the_wire)).await;
    }

    /// Ends the conversation with the registry once the node shuts down: waits for the
    /// answer to the request `on_the_wire`, and carries what the registration still sends.
    async fn finish(
        mut self,
        on_the_wire: Option<(
            registration::Request,
            impl Future<Output = Result<u16, reqwest::Error>>,
        )>,
    ) {
        if let Some((request, answer)) = on_the_wire {
            let answer = answer.await;
            self.tell(request, answer);
        }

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

/// When a node shuts down, and how long it may take to end its conversation with the
/// registry.
pub struct Shutdown {
    signal: Pin<Box<dyn Future<Output = ()> + Send>>,
    grace_period: Duration,
}

impl Shutdown {
    /// A shutdown that begins once `signal` resolves. From then on, the node has the
    /// `grace_period` to end its conversation with the registry: to wait for the answer to
    /// a request on the wire, and to delete its record. Each takes no longer than the
    /// timeout of the [`Client`], so twice that timeout covers both. A vendor chooses the
    /// period to fit what stops the node, such as the stop timeout of a container or of a
    /// service manager.
    pub fn on(signal: impl Future<Output = ()> + Send + 'static, grace_period: Duration) -> Self {
        Self {
            signal: Box::pin(signal),
            grace_period,
        }
    }

    /// No shutdown: the node runs for as long as its process does.
    pub fn never() -> Self {
        Self::on(std::future::pending(), Duration::ZERO)
    }

    /// Waits until the shutdown begins.
    async fn begins(&mut self) {
        self.signal.as_mut().await;
    }

    /// Lets the adapter `finish`, for as long as the grace period. Once that is over, what
    /// the adapter still waits for is dropped.
    async fn allows(self, finish: impl Future<Output = ()>) {
        if tokio::time::timeout(self.grace_period, finish)
            .await
            .is_err()
        {
            log::warn!(
                "the grace period of {:?} is over: no longer waiting for the registry",
                self.grace_period
            );
        }
    }
}

impl fmt::Debug for Shutdown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shutdown")
            .field("grace_period", &self.grace_period)
            .finish_non_exhaustive()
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
