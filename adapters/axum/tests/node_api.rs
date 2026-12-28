use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
    response::Response,
};
use nmoose::is04::node_api::{self, NodeApi};
use nmoose::{Endpoint, Host, Node, Port, TaiTime};
use nmoose_axum::router;
use tower::ServiceExt;
use uuid::Uuid;

fn api() -> NodeApi {
    let endpoint = Endpoint::http(Host::new("node").unwrap(), Port::new(8080).unwrap());

    NodeApi::new(Node::new(
        Uuid::new_v4().into(),
        endpoint,
        TaiTime::new(0, 0).unwrap(),
    ))
}

/// A vendor's router. It answers every path that no other route claims.
fn vendor() -> Router {
    Router::new().fallback(|| async { "vendor" })
}

fn request(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

async fn body_of(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();

    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn a_controller_receives_what_the_node_api_answers() {
    let api = api();
    let answered = api.answer(&node_api::Request::new("/x-nmos/node/v1.3/self"));
    let router = router(api);

    let response = router
        .oneshot(request("GET", "/x-nmos/node/v1.3/self"))
        .await
        .unwrap();

    assert_eq!(body_of(response).await, answered.body());
}

#[tokio::test]
async fn a_controller_receives_the_headers_the_node_api_answers_with() {
    let api = api();
    let answered = api.answer(&node_api::Request::new("/x-nmos/node/v1.3/self"));
    assert!(
        !answered.headers().is_empty(),
        "the test needs headers to forward"
    );

    let router = router(api);

    let response = router
        .oneshot(request("GET", "/x-nmos/node/v1.3/self"))
        .await
        .unwrap();

    for (name, value) in answered.headers() {
        assert_eq!(response.headers()[name.as_str()], value.as_str(), "{name}");
    }
}

#[tokio::test]
async fn a_controller_receives_the_status_the_node_api_answers_with() {
    let api = api();
    let answered = api.answer(&node_api::Request::new("/x-nmos/nowhere"));
    assert_ne!(
        answered.status().code(),
        StatusCode::OK.as_u16(),
        "the test needs a status other than axum's default"
    );

    let router = router(api);

    let response = router
        .oneshot(request("GET", "/x-nmos/nowhere"))
        .await
        .unwrap();

    assert_eq!(response.status().as_u16(), answered.status().code());
}

#[tokio::test]
async fn a_path_outside_the_node_apis_subtree_is_left_to_the_vendor() {
    let router = vendor().merge(router(api()));

    let response = router
        .oneshot(request("GET", "/something-else"))
        .await
        .unwrap();

    assert_eq!(body_of(response).await, "vendor");
}

#[tokio::test]
async fn the_root_of_the_node_apis_subtree_is_left_to_the_vendor() {
    let router = vendor().merge(router(api()));

    for root in ["/x-nmos", "/x-nmos/"] {
        let response = router.clone().oneshot(request("GET", root)).await.unwrap();

        assert_eq!(body_of(response).await, "vendor", "{root}");
    }
}
