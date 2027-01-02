use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{
    Router,
    extract::State,
    http::{
        HeaderMap, HeaderName, Method, StatusCode,
        header::{CONTENT_LENGTH, CONTENT_TYPE},
    },
};
use reqwest::Client;
use tokio::net::TcpListener;
use tokio::sync::watch;
use uuid::Uuid;

use nmoose::is04::registration::{self, NextRequest, Registration};
use nmoose::{Endpoint, Host, Node, Port, TaiTime};

use super::{ReqwestRegistration, Shutdown, now};

#[derive(Clone, Debug)]
struct Arrived {
    method: String,
    content_type: String,
    content_length: String,
    body: String,
}

struct Conversation {
    received: Vec<Arrived>,
    /// Tells how many requests were received, to whoever waits for them.
    count: watch::Sender<usize>,
    answers: VecDeque<StatusCode>,
    /// Whether the registry, once the `answers` are used up, receives requests
    /// without ever answering them.
    then_answers_nothing: bool,
    /// Tells whether the registry holds its answers back, to the requests
    /// that wait for theirs.
    holds_back: watch::Sender<bool>,
}

type Shared = Arc<Mutex<Conversation>>;

/// A clone is the same registry: a test hands one to a signal that outlives
/// its borrow.
#[derive(Clone)]
struct FakeRegistry {
    port: u16,
    conversation: Shared,
}

impl FakeRegistry {
    async fn start() -> Self {
        Self::answering_first([]).await
    }

    async fn answering_first(statuses: impl IntoIterator<Item = u16>) -> Self {
        Self::started(statuses, false).await
    }

    /// A registry that receives requests and never answers them.
    async fn answering_nothing() -> Self {
        Self::answering_only([]).await
    }

    /// A registry that answers its first requests with these `statuses`, and
    /// receives every further one without ever answering it.
    async fn answering_only(statuses: impl IntoIterator<Item = u16>) -> Self {
        Self::started(statuses, true).await
    }

    async fn started(statuses: impl IntoIterator<Item = u16>, then_answers_nothing: bool) -> Self {
        let conversation = Shared::new(Mutex::new(Conversation {
            received: Vec::new(),
            count: watch::Sender::new(0),
            answers: statuses
                .into_iter()
                .map(|status| StatusCode::from_u16(status).unwrap())
                .collect(),
            then_answers_nothing,
            holds_back: watch::Sender::new(false),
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

    /// From now on, the registry receives requests, and holds its answers
    /// back until it [lets them go](Self::lets_its_answers_go).
    fn holds_back_its_answers(&self) {
        let conversation = self.conversation.lock().unwrap();
        conversation.holds_back.send_replace(true);
    }

    /// The registry answers the requests it has received, and every further
    /// one as it arrives.
    fn lets_its_answers_go(&self) {
        let conversation = self.conversation.lock().unwrap();
        conversation.holds_back.send_replace(false);
    }

    /// Waits until the registry has received this many `requests`. The wait
    /// does not borrow the registry.
    fn receives(&self, requests: usize) -> impl Future<Output = ()> + use<> {
        let mut count = self.conversation.lock().unwrap().count.subscribe();

        async move {
            count.wait_for(|count| *count >= requests).await.unwrap();
        }
    }
}

async fn answers(
    State(conversation): State<Shared>,
    method: Method,
    headers: HeaderMap,
    body: String,
) -> StatusCode {
    let (answer, mut holds_back) = {
        let mut conversation = conversation.lock().unwrap();
        conversation.received.push(Arrived {
            method: method.to_string(),
            content_type: value_of(CONTENT_TYPE, &headers),
            content_length: value_of(CONTENT_LENGTH, &headers),
            body,
        });
        conversation.count.send_replace(conversation.received.len());

        let answer = match conversation.answers.pop_front() {
            Some(status) => Some(status),
            None if conversation.then_answers_nothing => None,
            None => Some(StatusCode::CREATED),
        };

        (answer, conversation.holds_back.subscribe())
    };

    holds_back.wait_for(|holds_back| !holds_back).await.unwrap();

    match answer {
        Some(status) => status,
        None => std::future::pending().await,
    }
}

fn value_of(header: HeaderName, headers: &HeaderMap) -> String {
    headers
        .get(header)
        .map_or(MISSING, |value| value.to_str().unwrap())
        .to_string()
}

const MISSING: &str = "<missing>";

const LOCALHOST: &str = "127.0.0.1";

/// A grace period that no test waits for. A run that ends only once its grace
/// period is over fails the test, which waits 2 seconds for it.
const AMPLE_GRACE_PERIOD: Duration = Duration::from_secs(60);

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

/// Carries the `registration` to the `registry` until that has received this
/// many `requests`. A test says how many it waits for, and does not rely on
/// the adapter to return.
async fn run_until_received(registration: Registration, registry: &FakeRegistry, requests: usize) {
    tokio::select! {
        () = adapter(registration).run_until(Shutdown::never()) => {}
        () = registry.receives(requests) => {}
    }
}

#[tokio::test]
async fn a_registry_request_from_the_registration_reaches_the_registry() {
    let registry = FakeRegistry::start().await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let stated = first_request_of(&registration);

    run_until_received(registration, &registry, 1).await;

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

    run_until_received(registration, &registry, 1).await;

    let content_types: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.content_type)
        .collect();
    assert_eq!(content_types, [stated.content_type()]);
}

#[tokio::test]
async fn a_delete_arrives_with_neither_a_content_type_nor_a_content_length() {
    // A 200 makes the registration send a DELETE, which has no body.
    let registry = FakeRegistry::answering_first([200, 204]).await;
    let registration = Registration::new(&any_node(), registry.endpoint());

    run_until_received(registration, &registry, 2).await;

    let delete = registry.received()[1].clone();
    assert_eq!(delete.method, "DELETE");
    assert_eq!(delete.content_type, MISSING);
    assert_eq!(delete.content_length, MISSING);
    assert_eq!(delete.body, "");
}

#[tokio::test(start_paused = true)]
async fn a_post_without_a_body_arrives_with_a_content_length_of_zero() {
    // A 201 makes the registration send a heartbeat, a POST that has no body.
    let registry = FakeRegistry::answering_first([201]).await;
    let registration = Registration::new(&any_node(), registry.endpoint());

    run_until_received(registration, &registry, 2).await;

    let heartbeat = registry.received()[1].clone();
    assert_eq!(heartbeat.method, "POST");
    assert_eq!(heartbeat.content_type, MISSING);
    assert_eq!(heartbeat.content_length, "0");
    assert_eq!(heartbeat.body, "");
}

#[tokio::test(start_paused = true)]
async fn a_request_the_registration_repeats_is_sent_again() {
    let registry = FakeRegistry::answering_first([503]).await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let stated = first_request_of(&registration);

    run_until_received(registration, &registry, 2).await;

    let bodies: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.body)
        .collect();
    assert_eq!(bodies, [stated.body().unwrap(), stated.body().unwrap()]);
}

#[tokio::test]
async fn a_shutdown_ends_the_wait_for_the_next_request() {
    // The shutdown comes while the adapter waits for the first heartbeat: a
    // moment after the registry has received the registration and answered it.
    // A node that is registered sends a DELETE when it shuts down. It shows
    // that the adapter told the registration, and carried what followed.
    let registry = FakeRegistry::answering_first([201, 204]).await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let registered = registry.receives(1);
    let signal = async {
        registered.await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    };

    let run = adapter(registration).run_until(Shutdown::on(signal, AMPLE_GRACE_PERIOD));
    tokio::time::timeout(Duration::from_secs(2), run)
        .await
        .expect(
            "the run ends long before the heartbeat is due and before the grace period is over",
        );

    let methods: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.method)
        .collect();
    assert_eq!(methods, ["POST", "DELETE"]);
}

#[tokio::test]
async fn a_shutdown_waits_for_the_answer_to_a_request_on_the_wire() {
    // The shutdown comes while the registration is on the wire. The registry
    // answers it only after that, with a 201. The DELETE shows that the
    // adapter told the registration the answer.
    let registry = FakeRegistry::answering_first([201, 204]).await;
    registry.holds_back_its_answers();
    let registration = Registration::new(&any_node(), registry.endpoint());
    let signal = {
        let registry = registry.clone();
        async move {
            registry.receives(1).await;
            registry.lets_its_answers_go();
        }
    };

    let run = adapter(registration).run_until(Shutdown::on(signal, AMPLE_GRACE_PERIOD));
    tokio::time::timeout(Duration::from_secs(2), run)
        .await
        .expect("the run ends long before the grace period is over");

    let methods: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.method)
        .collect();
    assert_eq!(methods, ["POST", "DELETE"]);
}

#[tokio::test]
async fn a_shutdown_waits_for_an_answer_no_longer_than_its_grace_period() {
    // The shutdown comes while the registration is on the wire, and the
    // registry never answers it. The client has no timeout, so only the grace
    // period ends the run.
    let registry = FakeRegistry::answering_nothing().await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let signal = registry.receives(1);
    let grace_period = Duration::from_millis(200);

    let started = tokio::time::Instant::now();
    let run = adapter(registration).run_until(Shutdown::on(signal, grace_period));
    tokio::time::timeout(Duration::from_secs(2), run)
        .await
        .expect("the run ends when the grace period is over");

    assert!(
        started.elapsed() >= grace_period,
        "the run waits for the answer as long as the grace period allows"
    );

    let methods: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.method)
        .collect();
    assert_eq!(methods, ["POST"]);
}

#[tokio::test]
async fn a_run_ends_when_the_grace_period_is_over() {
    // The shutdown comes while the adapter waits for the first heartbeat. The
    // registry never answers the DELETE that follows, and the client has no
    // timeout, so only the grace period ends the run.
    let registry = FakeRegistry::answering_only([201]).await;
    let registration = Registration::new(&any_node(), registry.endpoint());
    let registered = registry.receives(1);
    let signal = async {
        registered.await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    };

    let run = adapter(registration).run_until(Shutdown::on(signal, Duration::from_millis(200)));
    tokio::time::timeout(Duration::from_secs(2), run)
        .await
        .expect("the run ends when the grace period is over");

    let methods: Vec<String> = registry
        .received()
        .into_iter()
        .map(|arrived| arrived.method)
        .collect();
    assert_eq!(methods, ["POST", "DELETE"]);
}
