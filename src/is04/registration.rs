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
//!                 Some(status) => registration.answered(status, now),
//!                 None => registration.unanswered(now),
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
/// [`NextRequest`] into infrastructure side effects, and tell the registration what
/// became of the request through [`answered`](Registration::answered) or
/// [`unanswered`](Registration::unanswered) before they ask again. Adapters keep at most
/// one request on the wire.
///
/// All three methods take an [`Instant`] time point, which has to relate to the same
/// monotonic clock.
#[derive(Debug)]
pub struct Registration {
    node: Value,
    registry: Endpoint,
    phase: Phase,
}

/// Where the registration is in its conversation with the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Nothing has been sent yet. The first request is due at once.
    New,
    /// The last request did not register the node. The next one is due at `due`.
    Retrying { due: Instant },
    /// The registry answered 201. No further request is due.
    Registered,
    /// The registry answered a 4xx. Of a 400, IS-04 says:
    ///
    /// > "The same request MUST NOT be re-attempted without corrective action
    /// > being taken first."
    /// >
    /// > [Behaviour: Registration, Node Encounters HTTP 400 (Or Other Undocumented 4xx) On Registration](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-400-or-other-undocumented-4xx-on-registration)
    ///
    /// There is no corrective action yet, so nothing follows. Every 4xx is
    /// treated alike, the documented 409 included: unregistering at the other
    /// API version, which it asks for, is not possible yet.
    Refused,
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
            phase: Phase::New,
        }
    }

    /// Tells adapters what to do next: send a [`Request`] now, wait, or nothing anymore.
    ///
    /// `now` is the current monotonic time. The registration decides whether a
    /// request is due at `now`. If not, it answers [`NextRequest::Later`] with how
    /// long to wait before asking again.
    pub fn next_request(&self, now: Instant) -> NextRequest {
        match self.phase {
            Phase::Retrying { due } if now < due => NextRequest::Later(due - now),
            Phase::New | Phase::Retrying { .. } => {
                NextRequest::Now(Request::register("node", &self.registry, &self.node))
            }
            Phase::Registered | Phase::Refused => NextRequest::Never,
        }
    }

    /// Tells the registration that the registry answered the request on the wire
    /// with the HTTP status code `status`, at `now`.
    ///
    /// Adapters pass every status as it is, and the registration evaluates it because
    /// it knows what it asked. A 201 registers the node, a 4xx refuses it, and any
    /// other status makes it try again after a pause.
    ///
    /// The registration does not check that the answer belongs to the request
    /// it handed out last.
    pub fn answered(&mut self, status: u16, now: Instant) {
        self.phase = match status {
            201 => Phase::Registered,
            400..=499 => Phase::Refused,
            // This includes a 200, which on a first registration means a stale
            // record that IS-04 asks to DELETE. That is not implemented yet, so
            // the registration tries again.
            // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-200-on-first-registration
            _ => Phase::Retrying {
                due: now + Self::PAUSE,
            },
        };
    }

    /// Tells the registration that the request on the wire was not answered, e.g.
    /// due to a timeout or an infrastructure error, as of `now`.
    pub fn unanswered(&mut self, now: Instant) {
        self.phase = Phase::Retrying {
            due: now + Self::PAUSE,
        };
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
/// and `content_type`.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct Request {
    method: Method,
    url: String,
    body: String,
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
            body: json!({ "type": kind, "data": resource }).to_string(),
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

    /// Returns the request's body, a JSON document that adapters send unchanged.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// Returns the request's content type, for the `Content-Type` header. The
    /// Registration API's RAML declares `mediaType: application/json`, see
    /// <https://specs.amwa.tv/is-04/v1.3.3/APIs/RegistrationAPI/>.
    pub fn content_type(&self) -> &'static str {
        "application/json"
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

    /// A registration whose first request is on the wire.
    fn registration_waiting_for_an_answer() -> Registration {
        let registration = registration();
        let _on_the_wire = due(registration.next_request(at(0)));

        registration
    }

    #[test]
    fn a_registration_begins_by_registering_the_node() {
        let request = due(registration().next_request(at(0)));

        assert_eq!(request.method(), Method::Post);
        assert_eq!(
            request.url(),
            "http://registry:8235/x-nmos/registration/v1.3/resource"
        );

        let body: Value = serde_json::from_str(request.body()).unwrap();
        assert_eq!(body["type"], "node");
        assert_eq!(body["data"]["id"], NODE_ID);
    }

    #[test]
    fn a_registration_declares_its_body_as_json() {
        let request = due(registration().next_request(at(0)));

        assert_eq!(request.content_type(), "application/json");
    }

    #[test]
    fn a_registration_answered_503_asks_again_later() {
        let mut registration = registration_waiting_for_an_answer();

        registration.answered(503, at(0));

        assert!(matches!(
            registration.next_request(at(0)),
            NextRequest::Later(_)
        ));
    }

    #[test]
    fn a_registration_answered_200_is_not_registered_yet() {
        let mut registration = registration_waiting_for_an_answer();

        registration.answered(200, at(0));

        // A 200 looks like success, but on a first registration it is not.
        // See `Registration::answered` for what IS-04 asks for instead.
        assert_ne!(registration.next_request(at(0)), NextRequest::Never);
    }

    #[test]
    fn a_registration_not_answered_asks_again_later() {
        let mut registration = registration_waiting_for_an_answer();

        registration.unanswered(at(0));

        assert!(matches!(
            registration.next_request(at(0)),
            NextRequest::Later(_)
        ));
    }

    #[test]
    fn a_registration_asking_again_says_how_long_to_wait() {
        let mut registration = registration_waiting_for_an_answer();

        registration.answered(503, at(0));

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

    #[test]
    fn a_registration_answered_201_has_nothing_more_to_say() {
        let mut registration = registration_waiting_for_an_answer();

        registration.answered(201, at(0));

        assert_eq!(registration.next_request(at(0)), NextRequest::Never);
    }

    #[test]
    fn a_registration_answered_4xx_has_nothing_more_to_say() {
        let mut registration = registration();

        registration.answered(400, at(0));

        // IS-04: not without corrective action, and there is none yet.
        assert_eq!(registration.next_request(at(0)), NextRequest::Never);
        assert_eq!(registration.next_request(at(60)), NextRequest::Never);
    }
}
