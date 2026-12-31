//! The IS-04 registration of a node with a registry, without HTTP.
//!
//! The HTTP is done by an adapter, such as `adapters/reqwest`, which carries the
//! requests a [`Registration`] hands out and reports what came back.
//!
//! # Examples
//!
//! What an adapter does with a [`Registration`], on a fake sequence of answers:
//!
//! ```
//! # use std::time::Instant;
//! # use uuid::Uuid;
//! # use nmoose::{Endpoint, Host, Node, NodeId, Port, TaiTime};
//! use nmoose::is04::registration::{NextRequest, Registration};
//!
//! let node_endpoint = Endpoint::http(Host::new("node")?, Port::new(8080)?);
//! let made_at = TaiTime::new(0, 0)?;
//! let node = Node::new(NodeId::from(Uuid::new_v4()), node_endpoint, made_at);
//! let registry = Endpoint::http(Host::new("registry")?, Port::new(8010)?);
//! let mut registration = Registration::new(&node, registry);
//! let mut now = Instant::now();
//! let mut answers = [None, Some(503), Some(201)].into_iter();
//!
//! loop {
//!     match registration.next_request(now) {
//!         NextRequest::Now(request) => {
//!             // An adapter would send the `Request` to the registry
//!             // here using `Request::method`, `Request::url`, etc.
//!             match answers.next().unwrap() {
//!                 Some(status) => request.answered(status, now, &mut registration),
//!                 None => request.unanswered(now, &mut registration),
//!             }
//!         }
//!         // A real adapter would sleep for `wait`
//!         NextRequest::Later(wait) => now += wait,
//!         NextRequest::Never => break,
//!     }
//! }
//!
//! assert_eq!(answers.next(), None);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::endpoint::Endpoint;
use crate::node::Node;

/// A node's registration. This is the node's side of the conversation with a
/// registry. It knows what to send to the registry, and when.
///
/// Adapters call [`next_request`](Registration::next_request) in a loop, translate
/// [`NextRequest`] into infrastructure side effects, and tell each [`Request`] what
/// became of it through [`answered`](Request::answered) or
/// [`unanswered`](Request::unanswered) before they ask again. Adapters keep at most
/// one request on the wire.
#[derive(Debug)]
pub struct Registration {
    node: Value,
    registry: Endpoint,
    /// When the node's next request is due. `None` once the registry accepted
    /// the node, or refused it.
    due: Option<Due>,
}

impl Registration {
    /// How long to wait after a request that did not register the node.
    ///
    /// This is a fixed pause, where IS-04 asks for more:
    ///
    /// > "As this issue could affect just one Registration API in a cluster, it is
    /// > advised that clients identify another Registration API to use from their
    /// > discovered list. [...] If a 5xx error is encountered when interacting with
    /// > all discoverable Registration APIs, clients SHOULD implement an exponential
    /// > backoff algorithm in their next attempts until a non-5xx response code is
    /// > received."
    /// >
    /// > [Behaviour: Registration, Node Encounters HTTP 500 (or other 5xx), Inability To Connect, Or A Timeout](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-500-or-other-5xx-inability-to-connect-or-a-timeout)
    ///
    /// Without discovery, there is no other registry to try than the one given.
    /// Exponential backoff is not implemented yet.
    const PAUSE: Duration = Duration::from_secs(1);

    /// Creates a Registration of a [`Node`] at the registry at [`Endpoint`]. A new
    /// registration begins by registering the node, as soon as it is asked.
    pub fn new(node: &Node, registry: Endpoint) -> Self {
        Self {
            node: node.json(),
            registry,
            due: Some(Due::AtOnce),
        }
    }

    /// Tells adapters what to do next: send a [`Request`] now, wait, or nothing anymore.
    ///
    /// `now` is the current monotonic time. The registration decides whether a
    /// request is due at `now`. If not, it answers [`NextRequest::Later`] with how
    /// long to wait before asking again.
    pub fn next_request(&self, now: Instant) -> NextRequest {
        let Some(due) = self.due else {
            return NextRequest::Never;
        };

        match due.wait(now) {
            Some(wait) => NextRequest::Later(wait),
            None => NextRequest::Now(Request::register("node", &self.registry, &self.node)),
        }
    }

    /// The registry created a record of the node. The node is registered, and no
    /// request follows.
    fn record_created(&mut self) {
        self.due = None;
    }

    /// The registry refused a request. Of a 400, IS-04 says:
    ///
    /// > "The same request MUST NOT be re-attempted without corrective action
    /// > being taken first."
    /// >
    /// > [Behaviour: Registration, Node Encounters HTTP 400 (Or Other Undocumented 4xx) On Registration](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-400-or-other-undocumented-4xx-on-registration)
    ///
    /// There is no corrective action yet, so no request follows. Every 4xx is
    /// treated alike, the documented 409 included: unregistering at the other
    /// API version, which it asks for, is not possible yet.
    fn refused(&mut self) {
        self.due = None;
    }

    /// The registry did not do what a request asked, or did not answer it, as
    /// of `now`. The same request is due again after a pause.
    ///
    /// This includes a 200, which on a first registration means a stale
    /// record that IS-04 asks to DELETE. That is not implemented yet, so
    /// the registration tries again.
    /// See <https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-200-on-first-registration>
    fn failed(&mut self, now: Instant) {
        self.due = Some(Due::At(now + Self::PAUSE));
    }
}

/// When a request is due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    /// As soon as an adapter asks for it.
    AtOnce,
    /// At this time, and not before.
    At(Instant),
}

impl Due {
    /// How long there is to wait at `now`, if it is not time yet.
    fn wait(self, now: Instant) -> Option<Duration> {
        match self {
            Self::At(due) if now < due => Some(due - now),
            Self::AtOnce | Self::At(_) => None,
        }
    }
}

/// What a registration wants adapters to do.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum NextRequest {
    /// A request to be sent to the registry now.
    Now(Request),
    /// How long to wait before asking [`Registration::next_request`] again.
    Later(Duration),
    /// Nothing: the registry accepted the node, or refused it.
    Never,
}

/// A Request to a registry. Adapters send it as it is, by `method`, `url`, `body`,
/// and `content_type`, and tell it what came back through
/// [`answered`](Request::answered) or [`unanswered`](Request::unanswered).
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct Request {
    method: Method,
    url: String,
    body: Option<String>,
}

impl Request {
    /// Creates a registration request for a `resource` of kind `kind` to a registry
    /// identified by `endpoint`.
    fn register(kind: &str, endpoint: &Endpoint, resource: &Value) -> Self {
        Self {
            // The Registration API's `POST /resource`: "Create or update a registered resource",
            // with a body of "type", the "Singular form of the resource type to be registered",
            // and "data", the resource.
            // See https://specs.amwa.tv/is-04/v1.3.3/APIs/RegistrationAPI/
            // and https://specs.amwa.tv/is-04/v1.3.3/schemas/registrationapi-resource-post-request/
            method: Method::Post,
            url: endpoint.url_for("/x-nmos/registration/v1.3/resource"),
            body: Some(json!({ "type": kind, "data": resource }).to_string()),
        }
    }

    /// Returns the request's HTTP method.
    pub fn method(&self) -> Method {
        self.method
    }

    /// Returns the request's URL. It is absolute, with the scheme, host and port of
    /// the registry, so adapters need no base URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns the request's body, a JSON document that adapters send unchanged,
    /// or `None` for a request that has no body.
    pub fn body(&self) -> Option<&str> {
        self.body.as_deref()
    }

    /// Returns the content type of the request's body, for the `Content-Type`
    /// header. Adapters send it with a body only. The Registration API's RAML
    /// declares `mediaType: application/json`, see
    /// <https://specs.amwa.tv/is-04/v1.3.3/APIs/RegistrationAPI/>.
    pub fn content_type(&self) -> &'static str {
        "application/json"
    }

    /// Tells the request that the registry answered it with the HTTP status code
    /// `status`, at `now`. The request tells `registration`, which handed it out,
    /// what the registry did.
    ///
    /// Adapters pass every status as it is. The request reads it as the
    /// Registration API defines it, and the registration decides what follows. A
    /// node whose record was created is registered. After a 4xx no request
    /// follows, and after any other status the same request follows after a
    /// pause.
    pub fn answered(self, status: u16, now: Instant, registration: &mut Registration) {
        // The quote is from the Registration API's RAML.
        // See https://specs.amwa.tv/is-04/v1.3.3/APIs/RegistrationAPI/
        match status {
            // "The expected response for a create operation performed for a
            // previously unregistered resource"
            201 => registration.record_created(),
            // The registry refused the request.
            400..=499 => registration.refused(),
            // The registry did not do what the request asked.
            _ => registration.failed(now),
        }
    }

    /// Tells the request that it was not answered, e.g. due to a timeout or an
    /// infrastructure error, as of `now`. The request tells `registration`, which
    /// handed it out, that it failed.
    pub fn unanswered(self, now: Instant, registration: &mut Registration) {
        registration.failed(now);
    }
}

/// The HTTP method of a [`Request`] to the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// HTTP POST
    Post,
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;

    use crate::endpoint::fixtures::endpoint;
    use crate::node::fixtures::{NODE_ID, node};

    static START: LazyLock<Instant> = LazyLock::new(Instant::now);

    fn at(seconds: u64) -> Instant {
        *START + Duration::from_secs(seconds)
    }

    fn registration() -> Registration {
        Registration::new(&node(), endpoint("registry", 8235))
    }

    fn due(next: NextRequest) -> Request {
        match next {
            NextRequest::Now(request) => request,
            later => panic!("no request due: {later:?}"),
        }
    }

    /// A registration whose first request is on the wire, along with that request.
    fn registration_waiting_for_an_answer() -> (Registration, Request) {
        let registration = registration();
        let on_the_wire = due(registration.next_request(at(0)));

        (registration, on_the_wire)
    }

    #[test]
    fn a_registration_begins_by_registering_the_node() {
        let request = due(registration().next_request(at(0)));

        assert_eq!(request.method(), Method::Post);
        assert_eq!(
            request.url(),
            "http://registry:8235/x-nmos/registration/v1.3/resource"
        );

        let body: Value = serde_json::from_str(request.body().unwrap()).unwrap();
        assert_eq!(body["type"], "node");
        assert_eq!(body["data"]["id"], NODE_ID);
    }

    #[test]
    fn a_registration_declares_its_body_as_json() {
        let request = due(registration().next_request(at(0)));

        assert_eq!(request.content_type(), "application/json");
    }

    #[test]
    fn a_registration_answered_200_is_not_registered_yet() {
        let (mut registration, request) = registration_waiting_for_an_answer();

        request.answered(200, at(0), &mut registration);

        // A 200 looks like success, but on a first registration it is not.
        // See `Request::answered` for what IS-04 asks for instead.
        assert_ne!(registration.next_request(at(0)), NextRequest::Never);
    }

    #[test]
    fn a_registration_asking_again_says_how_long_to_wait() {
        let (mut registration, request) = registration_waiting_for_an_answer();

        request.answered(503, at(0), &mut registration);

        let NextRequest::Later(wait) = registration.next_request(at(0)) else {
            panic!("the registration waits before it asks again");
        };
        // Still waiting just before `wait` has passed, and a request is due once it has
        let before = at(0) + wait - Duration::from_millis(1);
        assert!(matches!(
            registration.next_request(before),
            NextRequest::Later(_)
        ));
        assert!(matches!(
            registration.next_request(at(0) + wait),
            NextRequest::Now(_)
        ));
    }
}
