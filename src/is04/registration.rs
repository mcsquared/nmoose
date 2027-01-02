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
//! # use std::time::{Duration, Instant};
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
//! let mut answers = [None, Some(503), Some(201), Some(200)]
//!     .into_iter()
//!     .peekable();
//!
//! // A real adapter loops for as long as the node runs
//! while answers.peek().is_some() {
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
//! // The node is registered, and has sent its first heartbeat
//! assert_eq!(
//!     registration.next_request(now),
//!     NextRequest::Later(Duration::from_secs(5))
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::endpoint::Endpoint;
use crate::node::{Node, NodeId};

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
    node_id: NodeId,
    registry: Endpoint,
    next: Operation,
    /// When the node's next request is due. `None` once no request follows:
    /// the registry refused the node, or the node has shut down.
    due: Option<Due>,
    /// Whether the node shuts down, and so wants no record of it in the
    /// registry anymore.
    shutting_down: bool,
}

impl Registration {
    /// How long to wait after a registration or a DELETE that failed.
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

    /// How long a registered node waits from one heartbeat to the next.
    ///
    /// > "Nodes SHOULD perform a heartbeat every 5 seconds by default, by making
    /// > HTTP POST requests to the `/health/nodes/{nodeId}` endpoint."
    /// >
    /// > [Behaviour: Registration, Heartbeating](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#heartbeating)
    ///
    /// The interval is fixed, where IS-04 recommends one that a user can set.
    const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

    /// Creates a Registration of a [`Node`] at the registry at [`Endpoint`]. A new
    /// registration begins by registering the node, as soon as it is asked.
    pub fn new(node: &Node, registry: Endpoint) -> Self {
        Self {
            node: node.json(),
            node_id: node.id(),
            registry,
            next: Operation::Register,
            due: Some(Due::AtOnce),
            shutting_down: false,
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

        let request = Request::new(self.next, &self.registry, &self.node, self.node_id, now);

        match due.wait(now) {
            Some(wait) => NextRequest::Later(wait),
            None => NextRequest::Now(request),
        }
    }

    /// Tells the registration that the node shuts down. From now on, the
    /// registration removes the node from the registry, and sends nothing
    /// after that:
    ///
    /// > "Nodes SHOULD attempt to remove themselves from the registry cleanly
    /// > on shutdown."
    /// >
    /// > [Behaviour: Registration, Controlled Unregistration](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#controlled-unregistration)
    ///
    /// The node may shut down while a request is on the wire. Adapters tell
    /// that request what became of it before they ask again, as always: a
    /// record that the registry creates meanwhile is deleted.
    ///
    /// The DELETE is attempted once: a record that it does not remove is left
    /// to the garbage collection of the registry. A node that is not
    /// registered sends nothing.
    pub fn shut_down(&mut self) {
        self.shutting_down = true;

        if self.due.is_some() && self.next != Operation::Register {
            self.unregister();
        } else {
            self.end();
        }
    }

    /// The registry created a record of the node, on the request that was sent
    /// at `sent`. The node is registered. A node that shuts down deletes the
    /// record, at once.
    fn record_created(&mut self, sent: Instant) {
        if self.shutting_down {
            self.unregister();
        } else {
            self.heartbeat_after(sent);
        }
    }

    /// The registry updated a record of the node that it held already. Of a
    /// first registration, IS-04 says:
    ///
    /// > "If a Node receives a 200 (OK) code in this case, a previous record of
    /// > the Node can be assumed to still exist within the network registry. In
    /// > order to avoid the registry-held representation of the Node's resources
    /// > from being out of sync with the Node's view, an HTTP DELETE SHOULD be
    /// > performed in this situation to explicitly clear the registry of the Node
    /// > and any sub-resources. A new Node registration after this point SHOULD
    /// > result in the correct 201 (Created) response code."
    /// >
    /// > [Behaviour: Registration, Node Encounters HTTP 200 On First Registration](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-200-on-first-registration)
    ///
    /// Every registration is a first one yet, so the next request deletes the
    /// record, at once.
    ///
    /// IS-04 does not say what follows if the new registration updates a record
    /// again. The registration deletes again, at once: nothing ends this, and
    /// nothing pauses it, as long as the registry updates and deletes in turn.
    fn record_updated(&mut self) {
        self.unregister();
    }

    /// The registry holds no record of the node. The next request registers
    /// it, at once. For a heartbeat encountering a missing record, IS-04 says:
    ///
    /// > "On encountering this code, a Node MUST re-register each of its
    /// > resources with the Registration API in order."
    /// >
    /// > [Behaviour: Registration, Node Encounters HTTP 404 On Heartbeat](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-404-on-heartbeat)
    ///
    /// The node is the only resource so far. A node that shuts down has
    /// nothing left to remove, so no request follows.
    fn no_record(&mut self) {
        if self.shutting_down {
            self.end();
        } else {
            self.next = Operation::Register;
            self.due = Some(Due::AtOnce);
        }
    }

    /// The node sent a heartbeat at `sent`, and the registry did not answer
    /// that it holds no record of the node. Whatever else came back, the next
    /// heartbeat follows.
    ///
    /// IS-04 asks for more: the node does not back off after a 5xx yet, nor
    /// does it unregister after a 409.
    ///
    /// A node that shuts down deletes its record instead, at once.
    fn heartbeat_sent(&mut self, sent: Instant) {
        if self.shutting_down {
            self.unregister();
        } else {
            self.heartbeat_after(sent);
        }
    }

    /// The next heartbeat is due an interval after the request that was sent
    /// at `sent`.
    fn heartbeat_after(&mut self, sent: Instant) {
        self.next = Operation::Heartbeat;
        self.due = Some(Due::At(sent + Self::HEARTBEAT_INTERVAL));
    }

    /// The next request deletes the record of the node, at once.
    fn unregister(&mut self) {
        self.next = Operation::Unregister;
        self.due = Some(Due::AtOnce);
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
    /// API version, which it asks for, is not possible yet. A DELETE that is
    /// refused is treated like a registration that is refused.
    fn refused(&mut self) {
        self.end();
    }

    /// The registry did not do what a registration or a DELETE asked, or did
    /// not answer it, as of `now`. The same request is due again after a pause.
    /// A heartbeat that fails does not come here: the next one follows on time.
    ///
    /// A node that shuts down does not try again, so no request follows.
    fn failed(&mut self, now: Instant) {
        if self.shutting_down {
            self.end();
        } else {
            self.due = Some(Due::At(now + Self::PAUSE));
        }
    }

    /// No request follows.
    fn end(&mut self) {
        self.due = None;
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
    /// Nothing: the registry refused the node, or the node has shut down.
    Never,
}

/// A Request to a registry. Adapters send it as it is, by `method`, `url`, `body`,
/// and `content_type`, and tell it what came back through
/// [`answered`](Request::answered) or [`unanswered`](Request::unanswered).
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub struct Request {
    operation: Operation,
    url: String,
    body: Option<String>,
    /// When the registration handed the request out, for an adapter to send.
    sent: Instant,
}

impl Request {
    /// Creates the request that performs `operation` on the `node` with the id
    /// `id`, at the registry identified by `registry`, and is sent at `sent`.
    fn new(
        operation: Operation,
        registry: &Endpoint,
        node: &Value,
        id: NodeId,
        sent: Instant,
    ) -> Self {
        Self {
            operation,
            url: registry.url_for(&operation.path(id)),
            body: operation.body(node),
            sent,
        }
    }

    /// Returns the request's HTTP method.
    pub fn method(&self) -> Method {
        self.operation.method()
    }

    /// Returns the request's URL. It is absolute, with the scheme, host and port of
    /// the registry, so adapters need no base URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns the request's body, a JSON document that adapters send unchanged,
    /// or `None` for a request that has no body. Adapters set
    /// `Content-Length: 0` on a POST that has no body:
    ///
    /// > "A user agent SHOULD send Content-Length in a request when the method
    /// > defines a meaning for enclosed content and it is not sending
    /// > Transfer-Encoding. For example, a user agent normally sends
    /// > Content-Length in a POST request even when the value is 0 (indicating
    /// > empty content)."
    /// >
    /// > [RFC 9110, 8.6. Content-Length](https://www.rfc-editor.org/rfc/rfc9110#section-8.6)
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
    /// Registration API defines it, and the registration decides what follows.
    pub fn answered(self, status: u16, now: Instant, registration: &mut Registration) {
        self.operation
            .answered(status, self.sent, now, registration);
    }

    /// Tells the request that it was not answered, e.g. due to a timeout or an
    /// infrastructure error, as of `now`. The request tells `registration`, which
    /// handed it out, that it failed.
    pub fn unanswered(self, now: Instant, registration: &mut Registration) {
        self.operation.unanswered(self.sent, now, registration);
    }
}

/// An operation of the Registration API, as its RAML defines it: its HTTP
/// method, its path, its body, and what its answers mean. The node is the only
/// resource so far, so every operation is one on the node.
///
/// See <https://specs.amwa.tv/is-04/v1.3.3/APIs/RegistrationAPI/>
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    /// `POST /resource`: "Create or update a registered resource"
    Register,
    /// `DELETE /resource/{resourceType}/{resourceId}`: "Delete a registered
    /// resource", with the resources below it.
    Unregister,
    /// `POST /health/nodes/{nodeId}`: "Update Node health"
    Heartbeat,
}

impl Operation {
    /// Where the Registration API is at a registry, in the version that the
    /// node speaks.
    const API: &'static str = "/x-nmos/registration/v1.3";

    fn method(self) -> Method {
        match self {
            Self::Register => Method::Post,
            Self::Unregister => Method::Delete,
            Self::Heartbeat => Method::Post,
        }
    }

    /// The path of this operation on the node with the id `id`.
    fn path(self, id: NodeId) -> String {
        match self {
            Self::Register => format!("{}/resource", Self::API),
            Self::Unregister => format!("{}/resource/nodes/{id}", Self::API),
            Self::Heartbeat => format!("{}/health/nodes/{id}", Self::API),
        }
    }

    /// The body of this operation on the `node`, a JSON document, or `None` if
    /// it has no body.
    fn body(self, node: &Value) -> Option<String> {
        match self {
            // A body of "type", the "Singular form of the resource type to be
            // registered", and "data", the resource.
            // See https://specs.amwa.tv/is-04/v1.3.3/schemas/registrationapi-resource-post-request/
            Self::Register => Some(json!({ "type": "node", "data": node }).to_string()),
            Self::Unregister => None,
            Self::Heartbeat => None,
        }
    }

    /// Tells `registration` what the registry did about this operation, which
    /// was sent at `sent`, and which it answered with the HTTP status code
    /// `status`, at `now`.
    fn answered(self, status: u16, sent: Instant, now: Instant, registration: &mut Registration) {
        // The quotes are from the Registration API's RAML.
        match (self, status) {
            // "The expected response for a create operation performed for a
            // previously unregistered resource"
            (Self::Register, 201) => registration.record_created(sent),
            // "The expected response for an update operation on an existing
            // registered resource"
            (Self::Register, 200) => registration.record_updated(),
            // "The expected response, indicating 'No Content' following the DELETE"
            (Self::Unregister, 204) => registration.no_record(),
            // "Returned when the requested resource does not exist"
            (Self::Unregister, 404) => registration.no_record(),
            // The registry refused the request.
            (Self::Register | Self::Unregister, 400..=499) => registration.refused(),
            // The registry did not do what the request asked.
            (Self::Register | Self::Unregister, _) => registration.failed(now),
            // "Returned when the requested Node does not exist or has been
            // garbage collected"
            (Self::Heartbeat, 404) => registration.no_record(),
            // Any other answer to a heartbeat only tells that it was sent.
            (Self::Heartbeat, _) => registration.heartbeat_sent(sent),
        }
    }

    /// Tells `registration` that this operation, which was sent at `sent`, was
    /// not answered, as of `now`.
    fn unanswered(self, sent: Instant, now: Instant, registration: &mut Registration) {
        match self {
            Self::Register | Self::Unregister => registration.failed(now),
            Self::Heartbeat => registration.heartbeat_sent(sent),
        }
    }
}

/// The HTTP method of a [`Request`] to the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// HTTP POST
    Post,
    /// HTTP DELETE
    Delete,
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

    /// A registration that the registry accepted at `when`: it answered the
    /// first request, sent at `at(0)`, with a 201.
    fn registration_accepted_at(when: Instant) -> Registration {
        let (mut registration, post) = registration_waiting_for_an_answer();
        post.answered(201, when, &mut registration);

        registration
    }

    /// A registration that the registry accepted at `at(0)`, along with its
    /// first heartbeat, which was due at `at(5)` and is on the wire.
    fn registration_sending_its_first_heartbeat() -> (Registration, Request) {
        let registration = registration_accepted_at(at(0));
        let on_the_wire = due(registration.next_request(at(5)));

        (registration, on_the_wire)
    }

    /// A registration whose first request was answered 200, along with the
    /// DELETE of the previous record, which is on the wire.
    fn registration_deleting_its_previous_record() -> (Registration, Request) {
        let (mut registration, post) = registration_waiting_for_an_answer();
        post.answered(200, at(0), &mut registration);
        let on_the_wire = due(registration.next_request(at(0)));

        (registration, on_the_wire)
    }

    /// The request that is due once the `registration` has waited as long as
    /// it asks to at `at(0)`.
    fn due_after_the_wait(registration: &Registration) -> Request {
        let NextRequest::Later(wait) = registration.next_request(at(0)) else {
            panic!("the registration waits before its next request");
        };

        due(registration.next_request(at(0) + wait))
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
    fn a_registration_asking_again_says_how_long_to_wait() {
        let (mut registration, post) = registration_waiting_for_an_answer();

        post.answered(503, at(0), &mut registration);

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
    fn a_registration_ends_when_the_registry_refuses_the_node() {
        // Every 4xx is treated alike, the documented 409 included.
        for status in 400..=499 {
            let (mut registration, post) = registration_waiting_for_an_answer();

            post.answered(status, at(0), &mut registration);

            assert_eq!(
                registration.next_request(at(0)),
                NextRequest::Never,
                "after a {status}, a registration sends nothing"
            );
        }
    }

    #[test]
    fn a_registration_deletes_a_previous_record_of_the_node() {
        let (mut registration, post) = registration_waiting_for_an_answer();

        post.answered(200, at(0), &mut registration);

        let next = due(registration.next_request(at(0)));
        assert_eq!(next.method(), Method::Delete);
        assert_eq!(
            next.url(),
            format!("http://registry:8235/x-nmos/registration/v1.3/resource/nodes/{NODE_ID}")
        );
        assert_eq!(next.body(), None);
    }

    #[test]
    fn a_registration_registers_the_node_once_its_previous_record_is_deleted() {
        let (mut registration, delete) = registration_deleting_its_previous_record();

        delete.answered(204, at(0), &mut registration);

        let next = due(registration.next_request(at(0)));
        assert_eq!(next.method(), Method::Post);
    }

    #[test]
    fn a_registration_registers_the_node_when_its_previous_record_is_gone_already() {
        // The registry held a record of the node at the POST, and no longer
        // at the DELETE.
        let (mut registration, delete) = registration_deleting_its_previous_record();

        delete.answered(404, at(0), &mut registration);

        let next = due(registration.next_request(at(0)));
        assert_eq!(next.method(), Method::Post);
    }

    #[test]
    fn a_registration_deletes_again_after_a_delete_that_failed() {
        let (mut registration, delete) = registration_deleting_its_previous_record();

        delete.answered(503, at(0), &mut registration);

        let next = due_after_the_wait(&registration);
        assert_eq!(next.method(), Method::Delete);
    }

    #[test]
    fn a_registration_deletes_again_after_a_delete_that_was_not_answered() {
        let (mut registration, delete) = registration_deleting_its_previous_record();

        delete.unanswered(at(0), &mut registration);

        let next = due_after_the_wait(&registration);
        assert_eq!(next.method(), Method::Delete);
    }

    #[test]
    fn a_registration_ends_when_the_registry_refuses_the_delete() {
        // Every 4xx but the 404, which says that the record is gone already.
        for status in (400..=499).filter(|status| *status != 404) {
            let (mut registration, delete) = registration_deleting_its_previous_record();

            delete.answered(status, at(0), &mut registration);

            assert_eq!(
                registration.next_request(at(0)),
                NextRequest::Never,
                "after a {status} to its DELETE, a registration sends nothing"
            );
        }
    }

    #[test]
    fn a_registration_sends_the_first_heartbeat_on_time_after_a_slow_answer() {
        // The 5 seconds count from when the registration was sent, at `at(0)`,
        // not from when it was answered.
        let registration = registration_accepted_at(at(1));

        assert_eq!(
            registration.next_request(at(1)),
            NextRequest::Later(Duration::from_secs(4))
        );
    }

    #[test]
    fn a_registration_sends_the_next_heartbeat_on_time_after_a_slow_answer() {
        // The 5 seconds count from when a heartbeat was sent, not from when
        // it was answered.
        let (mut registration, heartbeat) = registration_sending_its_first_heartbeat();

        heartbeat.answered(200, at(6), &mut registration);

        assert_eq!(
            registration.next_request(at(6)),
            NextRequest::Later(Duration::from_secs(4))
        );
    }

    #[test]
    fn a_registration_sends_the_next_heartbeat_an_interval_after_one_it_sent_late() {
        // An adapter that asks 3 seconds late for the first heartbeat, which
        // was due at `at(5)`.
        let mut registration = registration_accepted_at(at(0));
        let heartbeat = due(registration.next_request(at(8)));

        heartbeat.answered(200, at(8), &mut registration);

        assert_eq!(
            registration.next_request(at(8)),
            NextRequest::Later(Duration::from_secs(5))
        );
    }

    #[test]
    fn a_registration_sends_the_next_heartbeat_on_time_whatever_the_registry_answers() {
        // A heartbeat that fails changes nothing yet, the documented 409
        // included. 404 not included. See `Registration::heartbeat_sent`.
        for status in (400..=599).filter(|status| *status != 404) {
            let (mut registration, heartbeat) = registration_sending_its_first_heartbeat();

            heartbeat.answered(status, at(5), &mut registration);

            assert_eq!(
                registration.next_request(at(5)),
                NextRequest::Later(Duration::from_secs(5)),
                "after a {status}, the next heartbeat follows on time"
            );
        }
    }

    #[test]
    fn a_registration_shutting_down_deletes_the_node_after_the_heartbeat_on_the_wire() {
        let (mut registration, heartbeat) = registration_sending_its_first_heartbeat();

        registration.shut_down();
        heartbeat.answered(200, at(5), &mut registration);

        let next = due(registration.next_request(at(5)));
        assert_eq!(next.method(), Method::Delete);
    }

    #[test]
    fn a_registration_shutting_down_deletes_the_node_that_the_registry_creates_meanwhile() {
        let (mut registration, post) = registration_waiting_for_an_answer();

        registration.shut_down();
        post.answered(201, at(0), &mut registration);

        let next = due(registration.next_request(at(0)));
        assert_eq!(next.method(), Method::Delete);
    }

    #[test]
    fn a_registration_shutting_down_sends_nothing_for_a_node_that_is_not_registered() {
        let mut registration = registration();

        registration.shut_down();

        assert_eq!(registration.next_request(at(0)), NextRequest::Never);
    }

    #[test]
    fn a_registration_shutting_down_sends_nothing_for_a_node_that_the_registry_did_not_confirm() {
        // Whether the registry created a record is not known. The registration assumes none.
        let (mut registration, post) = registration_waiting_for_an_answer();

        registration.shut_down();
        post.unanswered(at(0), &mut registration);

        assert_eq!(registration.next_request(at(0)), NextRequest::Never);
    }

    #[test]
    fn a_registration_shutting_down_does_not_repeat_a_delete_that_the_registry_refused() {
        let (mut registration, delete) = registration_deleting_its_previous_record();
        delete.answered(409, at(0), &mut registration);

        registration.shut_down();

        assert_eq!(registration.next_request(at(0)), NextRequest::Never);
    }

    #[test]
    fn a_registration_shutting_down_tries_to_delete_the_node_once() {
        let mut registration = registration_accepted_at(at(0));
        registration.shut_down();
        let delete = due(registration.next_request(at(0)));

        delete.answered(503, at(0), &mut registration);

        assert_eq!(registration.next_request(at(0)), NextRequest::Never);
    }
}
