use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

use serde_json::Value;
use uuid::Uuid;

use nmoose::is04::registration::{self, NextRequest, Registration};
use nmoose::{Endpoint, Host, Node, Port, TaiTime};

const NODE_ID: &str = "5cc590a5-c2ae-4afa-8e7b-9d5479af7471";

struct FakeRegistry {
    first_answers: VecDeque<Option<u16>>,
    transcript: Vec<String>,
}

impl FakeRegistry {
    fn up() -> Self {
        Self::answering_first([])
    }

    fn down_for_requests(requests: usize) -> Self {
        Self::answering_first(vec![None; requests])
    }

    fn not_ready_for_requests(requests: usize) -> Self {
        Self::answering_first(vec![Some(503); requests])
    }

    fn answering_first(answers: impl IntoIterator<Item = Option<u16>>) -> Self {
        Self {
            first_answers: answers.into_iter().collect(),
            transcript: Vec::new(),
        }
    }

    /// Answers a `request` that the node sent after it had waited for `waited`.
    fn answers(&mut self, waited: Duration, request: &registration::Request) -> Option<u16> {
        let status = self.first_answers.pop_front().unwrap_or(Some(201));
        let answer = status.map_or("no answer".to_string(), |status| status.to_string());
        let after = if waited.is_zero() {
            String::new()
        } else {
            format!("after {waited:?}: ")
        };

        let body: Value = serde_json::from_str(request.body()).unwrap();
        self.transcript.push(format!(
            "{after}{} {}:{} -> {answer}",
            method(request),
            body["type"].as_str().unwrap(),
            body["data"]["id"].as_str().unwrap(),
        ));

        status
    }

    fn transcript(&self) -> Transcript {
        Transcript(self.transcript.clone())
    }
}

/// What a registry saw of a node: one line for each request and its answer.
/// A line begins with how long the node waited before the request, if it did.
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

fn method(request: &registration::Request) -> &'static str {
    match request.method() {
        registration::Method::Post => "POST",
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
                        Some(status) => registration.answered(status, self.now),
                        None => registration.unanswered(self.now),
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
    let mut registry = FakeRegistry::up();

    a_node_registers_at(&mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([format!("POST node:{NODE_ID} -> 201")])
    );
}

#[test]
fn a_node_is_registered_once_the_registry_is_up() {
    let mut registry = FakeRegistry::down_for_requests(2);

    a_node_registers_at(&mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST node:{NODE_ID} -> no answer"),
            format!("after 1s: POST node:{NODE_ID} -> no answer"),
            format!("after 1s: POST node:{NODE_ID} -> 201"),
        ])
    );
}

#[test]
fn a_node_is_registered_once_the_registry_is_ready() {
    let mut registry = FakeRegistry::not_ready_for_requests(2);

    a_node_registers_at(&mut registry);

    assert_eq!(
        registry.transcript(),
        Transcript::of([
            format!("POST node:{NODE_ID} -> 503"),
            format!("after 1s: POST node:{NODE_ID} -> 503"),
            format!("after 1s: POST node:{NODE_ID} -> 201"),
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
        let mut registry = FakeRegistry::answering_first([Some(status)]);

        a_node_registers_at(&mut registry);

        assert_eq!(
            registry.transcript(),
            Transcript::of([format!("POST node:{NODE_ID} -> {status}")]),
            "after a {status}, a node does not register again"
        );
    }
}
