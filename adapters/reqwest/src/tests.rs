use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Method, StatusCode, header::CONTENT_TYPE},
};
use reqwest::Client;
use tokio::net::TcpListener;
use uuid::Uuid;

use nmoose::is04::registration::{self, NextRequest, Registration};
use nmoose::{Endpoint, Host, Node, Port, TaiTime};

use super::{ReqwestRegistration, now};

#[derive(Clone, Debug)]
struct Arrived {
    method: String,
    content_type: String,
    body: String,
}

#[derive(Default)]
struct Conversation {
    received: Vec<Arrived>,
    answers: VecDeque<StatusCode>,
}

type Shared = Arc<Mutex<Conversation>>;

struct FakeRegistry {
    port: u16,
    conversation: Shared,
}

impl FakeRegistry {
    async fn start() -> Self {
        Self::answering_first([]).await
    }

    async fn answering_first(statuses: impl IntoIterator<Item = u16>) -> Self {
        let conversation = Shared::new(Mutex::new(Conversation {
            received: Vec::new(),
            answers: statuses
                .into_iter()
                .map(|status| StatusCode::from_u16(status).unwrap())
                .collect(),
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = Router::new()
            .fallback(answers)
            .with_state(conversation.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        Self { port, conversation }
    }

    fn endpoint(&self) -> Endpoint {
        Endpoint::http(Host::new(LOCALHOST).unwrap(), Port::new(self.port).unwrap())
    }

    fn received(&self) -> Vec<Arrived> {
        self.conversation.lock().unwrap().received.clone()
    }
}

async fn answers(
    State(conversation): State<Shared>,
    method: Method,
    headers: HeaderMap,
    body: String,
) -> StatusCode {
    let content_type = headers
        .get(CONTENT_TYPE)
        .map_or("<missing>", |value| value.to_str().unwrap())
        .to_string();
    let mut conversation = conversation.lock().unwrap();
    conversation.received.push(Arrived {
        method: method.to_string(),
        content_type,
        body,
    });

    conversation
        .answers
        .pop_front()
        .unwrap_or(StatusCode::CREATED)
}

const LOCALHOST: &str = "127.0.0.1";

fn any_node() -> Node {
    Node::new(
        Uuid::new_v4().into(),
        Endpoint::http(Host::new("node").unwrap(), Port::new(8080).unwrap()),
        TaiTime::new(0, 0).unwrap(),
    )
}

fn first_request_of(registration: &Registration) -> registration::Request {
    match registration.next_request(now()) {
        NextRequest::Now(request) => request,
        later => panic!("a new registration starts with a request, not {later:?}"),
    }
}

/// No timeout on the client: with paused tokio time, it would expire immediately.
fn adapter(registration: Registration) -> ReqwestRegistration {
    ReqwestRegistration::new(Client::new(), registration)
}

#[tokio::test]
async fn a_registry_request_from_the_registration_reaches_the_registry() {
    let registry = FakeRegistry::start().await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let stated = first_request_of(&registration);

    adapter(registration).run().await;

    let bodies: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.body)
        .collect();
    assert_eq!(bodies, [stated.body().unwrap()]);
}

#[tokio::test]
async fn a_registry_request_arrives_with_the_content_type_the_registration_states() {
    let registry = FakeRegistry::start().await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let stated = first_request_of(&registration);

    adapter(registration).run().await;

    let content_types: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.content_type)
        .collect();
    assert_eq!(content_types, [stated.content_type()]);
}

#[tokio::test]
async fn a_registry_request_without_a_body_arrives_without_a_content_type() {
    // A 200 makes the registration send a DELETE, which has no body.
    let registry = FakeRegistry::answering_first([200, 204]).await;
    let registration = Registration::new(&any_node(), registry.endpoint());

    adapter(registration).run().await;

    let deletes: Vec<(String, String)> = registry
        .received()
        .into_iter()
        .filter(|arrived| arrived.method == "DELETE")
        .map(|arrived| (arrived.content_type, arrived.body))
        .collect();
    assert_eq!(deletes, [("<missing>".to_string(), String::new())]);
}

#[tokio::test(start_paused = true)]
async fn a_request_the_registration_repeats_is_sent_again() {
    let registry = FakeRegistry::answering_first([503]).await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let stated = first_request_of(&registration);

    adapter(registration).run().await;

    let bodies: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.body)
        .collect();
    assert_eq!(bodies, [stated.body().unwrap(), stated.body().unwrap()]);
}
