use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

use serde_json::Value;
use uuid::Uuid;

use nmoose::is04::registration::{self, NextRequest, Registration};
use nmoose::{Endpoint, Host, Node, Port, TaiTime};

const NODE_ID: &str = "5cc590a5-c2ae-4afa-8e7b-9d5479af7471";

/// Where the Registration API of the registry in a scenario is.
const REGISTRATION_API: &str = "http://registry:8235/x-nmos/registration/v1.3";

/// A registry that answers what a scenario gives it, one answer for each
/// request, and nothing else. It does not know how a registry behaves: a
/// request that the scenario gave no answer to fails the scenario.
struct FakeRegistry {
    answers: VecDeque<Option<u16>>,
    transcript: Vec<String>,
}

impl FakeRegistry {
    /// A registry that gives these `answers`, in this order. An answer is an
    /// HTTP status code, or `None` for a request that is not answered.
    fn answering(answers: impl IntoIterator<Item = Option<u16>>) -> Self {
        Self {
            answers: answers.into_iter().collect(),
            transcript: Vec::new(),
        }
    }

    /// Answers a `request` that the node sent after it had waited for `waited`.
    fn answers(&mut self, waited: Duration, request: &registration::Request) -> Option<u16> {
        let after = if waited.is_zero() {
            String::new()
        } else {
            format!("after {waited:?}: ")
        };
        let resource = resource(request).map_or(String::new(), |resource| format!(" {resource}"));
        let asked = format!("{after}{} {}{resource}", method(request), path(request));

        let Some(status) = self.answers.pop_front() else {
            panic!(
                "unexpected request: {asked}\n\
                 the scenario gave the registry no answer to it, after:{:?}",
                self.transcript()
            );
        };
        let answer = status.map_or("no answer".to_string(), |status| status.to_string());
        self.transcript.push(format!("{asked} -> {answer}"));

        status
    }

    fn transcript(&self) -> Transcript {
        Transcript(self.transcript.clone())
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
fn resource(request: &registration::Request) -> Option<String> {
    let body: Value = serde_json::from_str(request.body()?).unwrap();

    Some(format!(
        "{}:{}",
        body["type"].as_str().unwrap(),
        body["data"]["id"].as_str().unwrap()
    ))
}

fn method(request: &registration::Request) -> &'static str {
    match request.method() {
        registration::Method::Post => "POST",
        registration::Method::Delete => "DELETE",
    }
}

/// Carries a node's `Registration` to the fake registry, the way any adapter
/// does, but on a virtual clock: when the registration asks to wait, the adapter
/// advances `now` by that much instead of sleeping, so the test takes no time.
///
/// Its loop is the blueprint for real adapters, which sleep instead.
struct FakeAdapter<'r> {
    registry: &'r mut FakeRegistry,
    now: Instant,
    /// When the node sent its last request, or began, if it has sent none.
    last_request: Instant,
}

impl<'r> FakeAdapter<'r> {
    fn new(registry: &'r mut FakeRegistry) -> Self {
        let now = Instant::now();

        Self {
            registry,
            now,
            last_request: now,
        }
    }

    fn run(mut self, mut registration: Registration) {
        loop {
            match registration.next_request(self.now) {
                NextRequest::Now(request) => {
                    let waited = self.now - self.last_request;
                    self.last_request = self.now;

                    match self.registry.answers(waited, &request) {
                        Some(status) => request.answered(status, self.now, &mut registration),
                        None => request.unanswered(self.now, &mut registration),
                    }
                }
                NextRequest::Later(wait) => self.now += wait,
                NextRequest::Never => return,
            }
        }
    }
}

fn endpoint(host: &str, port: u16) -> Endpoint {
    Endpoint::http(Host::new(host).unwrap(), Port::new(port).unwrap())
}

fn a_node_registers_at(registry: &mut FakeRegistry) {
    let node = Node::new(
        Uuid::parse_str(NODE_ID).unwrap().into(),
        endpoint("node", 8080),
        TaiTime::new(0, 0).unwrap(),
    );
    let registration = Registration::new(&node, endpoint("registry", 8235));

    FakeAdapter::new(registry).run(registration);
}

#[test]
fn a_node_is_registered_at_the_registry() {
    // A registry that is up and ready answers 201 to the first request,
    // so the node is registered at once.
    let mut registry = FakeRegistry::answering([Some(201)]);

    a_node_registers_at(&mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([format!("POST /resource node:{NODE_ID} -> 201")])
    );
}

#[test]
fn a_node_is_registered_once_the_registry_is_up() {
    // A registry that is down for two requests, then up and ready.
    let mut registry = FakeRegistry::answering([None, None, Some(201)]);

    a_node_registers_at(&mut registry);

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
    // A registry that is up but not ready for two requests, then up and ready.
    let mut registry = FakeRegistry::answering([Some(503), Some(503), Some(201)]);

    a_node_registers_at(&mut registry);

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
fn a_node_does_not_register_again_after_a_4xx() {
    // IS-04 on a 4xx: "The same request MUST NOT be re-attempted without
    // corrective action being taken first." There is no corrective action yet,
    // so the registration ends. Every 4xx is treated alike, including the
    // documented 409: once its behaviour diverges, this test asks again.
    // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-400-or-other-undocumented-4xx-on-registration
    for status in 400..=499 {
        let mut registry = FakeRegistry::answering([Some(status)]);

        a_node_registers_at(&mut registry);

        assert_eq!(
            registry.transcript(),
            Transcript::of([format!("POST /resource node:{NODE_ID} -> {status}")]),
            "after a {status}, a node does not register again"
        );
    }
}

#[test]
fn a_node_deletes_its_previous_record_before_it_registers() {
    // A registry that still holds a record of the node, as it may after the
    // node was restarted, answers 200 instead of 201. IS-04: "an HTTP `DELETE`
    // SHOULD be performed in this situation to explicitly clear the registry
    // of the Node and any sub-resources. A new Node registration after this
    // point SHOULD result in the correct `201` (Created) response code."
    // See https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#node-encounters-http-200-on-first-registration
    let mut registry = FakeRegistry::answering([Some(200), Some(204), Some(201)]);

    a_node_registers_at(&mut registry);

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
fn a_node_registers_when_its_previous_record_is_gone_already() {
    // A registry that held a record of the node at the POST, and no longer at
    // the DELETE: it answers 404, "Returned when the requested resource does
    // not exist".
    // See https://specs.amwa.tv/is-04/v1.3.3/APIs/RegistrationAPI/
    let mut registry = FakeRegistry::answering([Some(200), Some(404), Some(201)]);

    a_node_registers_at(&mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 200"),
            format!("DELETE /resource/nodes/{NODE_ID} -> 404"),
            format!("POST /resource node:{NODE_ID} -> 201"),
        ])
    );
}

#[test]
fn a_node_deletes_its_previous_record_once_the_registry_is_ready() {
    // A registry that holds a record of the node, and is not ready and then
    // down when the node deletes it.
    let mut registry = FakeRegistry::answering([Some(200), Some(503), None, Some(204), Some(201)]);

    a_node_registers_at(&mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST /resource node:{NODE_ID} -> 200"),
            format!("DELETE /resource/nodes/{NODE_ID} -> 503"),
            format!("after 1s: DELETE /resource/nodes/{NODE_ID} -> no answer"),
            format!("after 1s: DELETE /resource/nodes/{NODE_ID} -> 204"),
            format!("POST /resource node:{NODE_ID} -> 201"),
        ])
    );
}

#[test]
fn a_node_does_not_register_after_a_refused_delete() {
    // Every 4xx but the 404 is treated like a refused registration: there is
    // no corrective action yet, so the registration ends.
    for status in (400..=499).filter(|status| *status != 404) {
        let mut registry = FakeRegistry::answering([Some(200), Some(status)]);

        a_node_registers_at(&mut registry);

        assert_eq!(
            registry.transcript(),
            Transcript::of([
                format!("POST /resource node:{NODE_ID} -> 200"),
                format!("DELETE /resource/nodes/{NODE_ID} -> {status}"),
            ]),
            "after a {status} to its DELETE, a node does not register"
        );
    }
}

#[test]
#[should_panic(expected = "unexpected request: after 1s: POST /resource node:")]
fn a_scenario_fails_at_an_unexpected_request() {
    // A 503 makes the node register again after a pause, and the scenario does
    // not say what the registry answers then.
    let mut registry = FakeRegistry::answering([Some(503)]);

    a_node_registers_at(&mut registry);
}
