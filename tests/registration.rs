use std::fmt;
use std::time::{Duration, Instant};

use serde_json::Value;
use uuid::Uuid;

use nmoose::is04::registration::{self, NextRequest, Registration};
use nmoose::{Endpoint, Host, Node, Port, TaiTime};

use Condition::{Down, NotReady, Ready};

const NODE_ID: &str = "5cc590a5-c2ae-4afa-8e7b-9d5479af7471";

/// Where the Registration API of the registry in a scenario is.
const REGISTRATION_API: &str = "http://registry:8235/x-nmos/registration/v1.3";

/// A registry as a node sees it, as far as the scenarios need one. It holds
/// a record of one node at most, and answers from it, as the Registration API
/// defines it. A second node that registers fails the scenario.
/// A scenario says what the registry holds and how it is doing, and changes
/// that between two runs of a node.
struct FakeRegistry {
    /// The id of the node it holds a record of, if it holds one.
    record: Option<String>,
    /// Whether it refuses a node that registers.
    refuses_registrations: bool,
    condition: Condition,
    transcript: Vec<String>,
}

impl FakeRegistry {
    /// A registry that holds a record of the node with the id `record`, if
    /// there is one, that refuses a node that registers, if
    /// `refuses_registrations` says so, and that is in this `condition`.
    ///
    /// A scenario that finds none of the shorter constructors fitting says
    /// all of it here.
    fn new(record: Option<&str>, refuses_registrations: bool, condition: Condition) -> Self {
        Self {
            record: record.map(str::to_string),
            refuses_registrations,
            condition,
            transcript: Vec::new(),
        }
    }

    /// A registry in this `condition`, which holds no record and refuses no
    /// node.
    fn that_is(condition: Condition) -> Self {
        Self::new(None, false, condition)
    }

    /// A registry that is up and ready, and holds a record of the node `id`.
    fn holding(id: &str) -> Self {
        Self::new(Some(id), false, Ready)
    }

    /// A registry that is up and ready, and refuses a node that registers. It
    /// answers the POST with a 400, "Returned when the POST request is
    /// incorrectly formatted, missing mandatory attributes or breaches another
    /// condition which a Node is unlikely to be able to automatically correct."
    /// The Registration API defines no 400 for another request.
    fn refusing_registrations() -> Self {
        Self::new(None, true, Ready)
    }

    /// From now on, the registry is in this `condition`. It keeps its record.
    fn becomes(&mut self, condition: Condition) {
        self.condition = condition;
    }

    /// From now on, the registry holds no record of the node, e.g. garbage
    /// collection removed it, or the registry restarted.
    fn loses_its_record(&mut self) {
        self.record = None;
    }

    /// Answers a `request` that the node sent after it had waited for `waited`.
    fn answers(&mut self, waited: Duration, request: &registration::Request) -> Option<u16> {
        let after = if waited.is_zero() {
            String::new()
        } else {
            format!("after {waited:?}: ")
        };
        let resource =
            resource(request).map_or(String::new(), |(kind, id)| format!(" {kind}:{id}"));
        let asked = format!("{after}{} {}{resource}", method(request), path(request));

        let condition = self.condition;
        let status = condition.answer(|| self.performs(request));
        let answer = status.map_or("no answer".to_string(), |status| status.to_string());
        self.transcript.push(format!("{asked} -> {answer}"));

        status
    }

    /// Performs what a `request` asks, and tells the status the Registration API
    /// defines for it. A request that the registry does not know fails the
    /// scenario.
    ///
    /// See <https://specs.amwa.tv/is-04/v1.3.3/APIs/RegistrationAPI/>
    fn performs(&mut self, request: &registration::Request) -> u16 {
        match (method(request), path(request)) {
            ("POST", "/resource") => {
                let (kind, id) = resource(request).expect("a POST to /resource has a body");
                assert_eq!(kind, "node", "the node is the only resource so far");

                if self.refuses_registrations {
                    return 400;
                }

                // 201 for "a previously unregistered resource", 200 for "an
                // existing registered resource".
                match self.record.as_deref() {
                    None => {
                        self.record = Some(id);
                        201
                    }
                    Some(held) if held == id => 200,
                    Some(held) => panic!(
                        "the registry holds a record of {held}, and cannot hold one of {id} too"
                    ),
                }
            }
            ("DELETE", path) if path.starts_with("/resource/nodes/") => {
                let id = &path["/resource/nodes/".len()..];

                // 204 "following the DELETE", 404 "when the requested
                // resource does not exist".
                if self.record.as_deref() == Some(id) {
                    self.record = None;
                    204
                } else {
                    404
                }
            }
            ("POST", path) if path.starts_with("/health/nodes/") => {
                let id = &path["/health/nodes/".len()..];

                // 404 "when the requested Node does not exist or has been
                // garbage collected".
                if self.record.as_deref() == Some(id) {
                    200
                } else {
                    404
                }
            }
            (method, path) => panic!(
                "a request the registry does not know: {method} {path}, after:{:?}",
                self.transcript()
            ),
        }
    }

    fn transcript(&self) -> Transcript {
        Transcript(self.transcript.clone())
    }
}

/// How a registry is doing.
#[derive(Clone, Copy)]
enum Condition {
    /// It is up, and does what a request asks.
    Ready,
    /// It is not reachable: a request gets no answer.
    Down,
    /// It is up, and answers every request with a 503.
    NotReady,
}

impl Condition {
    /// The answer to a request in this condition. Only a registry that is
    /// ready performs the request, by calling `perform`, and answers with the
    /// status it returns.
    fn answer(self, perform: impl FnOnce() -> u16) -> Option<u16> {
        match self {
            Self::Ready => Some(perform()),
            Self::Down => None,
            Self::NotReady => Some(503),
        }
    }
}

/// What a registry saw of a node: one line for each request and its answer.
/// A line begins with how long the node waited before the request, if it did.
/// It tells the method, the path below the Registration API, and the resource
/// in the body, if the request has one.
#[derive(PartialEq, Eq)]
struct Transcript(Vec<String>);

impl Transcript {
    fn of<const N: usize>(lines: [String; N]) -> Self {
        Self(lines.into())
    }
}

/// Writes each line on its own, so that a failed comparison shows two
/// transcripts to read one below the other.
impl fmt::Debug for Transcript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return write!(f, "\n    (no requests)");
        }

        for line in &self.0 {
            write!(f, "\n    {line}")?;
        }

        Ok(())
    }
}

/// The path of a `request` below the Registration API. A request to anywhere
/// else fails the scenario.
fn path(request: &registration::Request) -> &str {
    request
        .url()
        .strip_prefix(REGISTRATION_API)
        .unwrap_or_else(|| panic!("a request outside {REGISTRATION_API}: {}", request.url()))
}

/// The kind and the id of the resource in the body of a `request`, if it has
/// a body.
fn resource(request: &registration::Request) -> Option<(String, String)> {
    let body: Value = serde_json::from_str(request.body()?).unwrap();

    Some((
        body["type"].as_str().unwrap().to_string(),
        body["data"]["id"].as_str().unwrap().to_string(),
    ))
}

fn method(request: &registration::Request) -> &'static str {
    match request.method() {
        registration::Method::Post => "POST",
        registration::Method::Delete => "DELETE",
    }
}

/// The adapter of the scenarios. It carries a node's `Registration` to a fake
/// registry and tells it the time of a virtual clock. When the registration
/// asks to wait, it advances that clock instead of sleeping, so a test takes
/// no time. Unlike a real adapter, it runs only for as long as a scenario says.
struct FakeAdapter {
    registration: Registration,
    now: Instant,
    /// When the node sent its last request, or began, if it has sent none.
    last_request: Instant,
    /// How many requests the node has sent in a row without waiting.
    sent_without_waiting: usize,
}

impl FakeAdapter {
    /// The most requests that a node may send in a row without waiting. So
    /// far, no scenario has more than three: a POST answered 200, the DELETE,
    /// and the POST again.
    ///
    /// The virtual clock advances only while the node waits. A node that sends
    /// without ever waiting would keep a scenario from ending, so one more
    /// request than this fails the scenario.
    const MOST_REQUESTS_WITHOUT_WAITING: usize = 10;

    fn new(registration: Registration) -> Self {
        let now = Instant::now();

        Self {
            registration,
            now,
            last_request: now,
            sent_without_waiting: 0,
        }
    }

    /// Carries the registration to the `registry` for the next `duration` on
    /// the virtual clock. A request that is due just when that time is over is
    /// not sent: it is the first of the next run.
    fn runs_for(&mut self, duration: Duration, registry: &mut FakeRegistry) {
        let end = self.now + duration;

        while self.now < end {
            match self.registration.next_request(self.now) {
                NextRequest::Now(request) => {
                    let waited = self.now - self.last_request;
                    self.last_request = self.now;

                    if !waited.is_zero() {
                        self.sent_without_waiting = 0;
                    }
                    self.sent_without_waiting += 1;
                    assert!(
                        self.sent_without_waiting <= Self::MOST_REQUESTS_WITHOUT_WAITING,
                        "the node sends one request after the other without waiting:{:?}",
                        registry.transcript()
                    );

                    match registry.answers(waited, &request) {
                        Some(status) => request.answered(status, self.now, &mut self.registration),
                        None => request.unanswered(self.now, &mut self.registration),
                    }
                }
                NextRequest::Later(wait) => self.now = end.min(self.now + wait),
                NextRequest::Never => self.now = end,
            }
        }
    }

    /// From now on, the node is shutting down: its vendor has ended the
    /// registration.
    fn shuts_down(&mut self) {
        self.registration.shut_down();
    }
}

fn endpoint(host: &str, port: u16) -> Endpoint {
    Endpoint::http(Host::new(host).unwrap(), Port::new(port).unwrap())
}

/// A node that is about to register at the registry of a scenario.
fn a_node() -> FakeAdapter {
    let node = Node::new(
        Uuid::parse_str(NODE_ID).unwrap().into(),
        endpoint("node", 8080),
        TaiTime::new(0, 0).unwrap(),
    );

    FakeAdapter::new(Registration::new(&node, endpoint("registry", 8235)))
}

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn a_node_is_registered_at_the_registry() {
    // A registry that is up and ready answers 201 to the first request,
    // so the node is registered at once.
    let mut registry = FakeRegistry::that_is(Ready);
    let mut node = a_node();

    node.runs_for(secs(3), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([format!("POST /resource node:{NODE_ID} -> 201")])
    );
}

#[test]
fn a_node_is_registered_once_the_registry_is_up() {
    // A registry that is down for two seconds, then up and ready.
    let mut registry = FakeRegistry::that_is(Down);
    let mut node = a_node();

    node.runs_for(secs(2), &mut registry);
    registry.becomes(Ready);
    node.runs_for(secs(3), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> no answer"),
            format!("after 1s: POST /resource node:{NODE_ID} -> no answer"),
            format!("after 1s: POST /resource node:{NODE_ID} -> 201"),
        ])
    );
}

#[test]
fn a_node_is_registered_once_the_registry_is_ready() {
    // A registry that is up but not ready for two seconds, then up and ready.
    let mut registry = FakeRegistry::that_is(NotReady);
    let mut node = a_node();

    node.runs_for(secs(2), &mut registry);
    registry.becomes(Ready);
    node.runs_for(secs(3), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 503"),
            format!("after 1s: POST /resource node:{NODE_ID} -> 503"),
            format!("after 1s: POST /resource node:{NODE_ID} -> 201"),
        ])
    );
}

#[test]
fn a_node_does_not_register_again_after_a_400() {
    // IS-04 on a 400: "The same request MUST NOT be re-attempted without
    // corrective action being taken first." There is no corrective action yet,
    // so the registration ends: within a minute, nothing follows.
    // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-400-or-other-undocumented-4xx-on-registration
    let mut registry = FakeRegistry::refusing_registrations();
    let mut node = a_node();

    node.runs_for(secs(60), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([format!("POST /resource node:{NODE_ID} -> 400")])
    );
}

#[test]
fn a_node_deletes_its_previous_record_before_it_registers() {
    // A registry that still holds a record of the node, as it may after the
    // node was restarted, answers 200 instead of 201. IS-04: "an HTTP `DELETE`
    // SHOULD be performed in this situation to explicitly clear the registry
    // of the Node and any sub-resources. A new Node registration after this
    // point SHOULD result in the correct `201` (Created) response code."
    // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-200-on-first-registration
    let mut registry = FakeRegistry::holding(NODE_ID);
    let mut node = a_node();

    node.runs_for(secs(3), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 200"),
            format!("DELETE /resource/nodes/{NODE_ID} -> 204"),
            format!("POST /resource node:{NODE_ID} -> 201"),
        ])
    );
}

#[test]
fn a_node_keeps_itself_in_the_registry_with_heartbeats() {
    // IS-04: "Nodes SHOULD perform a heartbeat every 5 seconds by default, by
    // making HTTP POST requests to the `/health/nodes/{nodeId}` endpoint."
    // The first one follows 5 seconds after the registration.
    // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#heartbeating
    let mut registry = FakeRegistry::that_is(Ready);
    let mut node = a_node();

    node.runs_for(secs(11), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 201"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 200"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 200"),
        ])
    );
}

#[test]
fn a_node_sends_its_next_heartbeat_on_time_after_one_that_failed() {
    // A heartbeat that fails changes nothing yet: the node neither backs off
    // nor tries again sooner.
    let mut registry = FakeRegistry::that_is(Ready);
    let mut node = a_node();

    node.runs_for(secs(6), &mut registry);
    registry.becomes(Down);
    node.runs_for(secs(5), &mut registry);
    registry.becomes(Ready);
    node.runs_for(secs(5), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 201"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 200"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> no answer"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 200"),
        ])
    );
}

#[test]
fn a_node_registers_again_when_encountering_a_404_on_a_heartbeat() {
    // IS-04: "On encountering this code, a Node MUST re-register each of its
    // resources with the Registration API in order."
    // The node is the only resource so far.
    // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-404-on-heartbeat
    let mut registry = FakeRegistry::that_is(Ready);
    let mut node = a_node();

    node.runs_for(secs(6), &mut registry);
    registry.loses_its_record();
    node.runs_for(secs(10), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 201"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 200"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 404"),
            format!("POST /resource node:{NODE_ID} -> 201"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 200"),
        ])
    );
}

#[test]
fn a_node_removes_itself_from_the_registry_when_it_shuts_down() {
    // IS-04: "Nodes SHOULD attempt to remove themselves from the registry
    // cleanly on shutdown."
    // The node is the only resource so far. No heartbeat follows the DELETE.
    // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#controlled-unregistration
    let mut registry = FakeRegistry::that_is(Ready);
    let mut node = a_node();

    node.runs_for(secs(6), &mut registry);
    node.shuts_down();
    node.runs_for(secs(10), &mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 201"),
            format!("after 5s: POST /health/nodes/{NODE_ID} -> 200"),
            format!("after 1s: DELETE /resource/nodes/{NODE_ID} -> 204"),
        ])
    );
}
