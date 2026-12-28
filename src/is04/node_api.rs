//! The IS-04 Node API of an NMOS node without HTTP.
//!
//! [`NodeApi`] is the one place that knows about Node API paths. The subtree
//! below [`NodeApi::ROOT`] belongs to it: adapters route every request below it
//! to [`NodeApi::answer`], and pass the path as it is on the wire. The root
//! itself and everything outside the subtree belong to the vendor, until a
//! test asks for the base paths IS-04 lists there. Within the subtree,
//! [`NodeApi`] decides what exists.
//!
//! What is served today:
//! - `/x-nmos/node/v1.3/`
//! - `/x-nmos/node/v1.3/self`
//! - `/x-nmos/node/v1.3/devices` and `/x-nmos/node/v1.3/senders`, both always empty
//!
//! Everything else yields [`Status::NotFound`].
//!
//! `/self` is answered with the same node resource that a registration sends, when both the
//! Node API and the [`Registration`](super::registration::Registration) are made from the same
//! [`Node`]:
//!
//! > "The Node registers itself with the Registration API by taking the object it holds
//! > under the Node API's /self resource and POSTing this to the Registration API."
//! >
//! > [Behaviour: Registration, Generic Node Behaviour](https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#generic-node-behaviour)
//!
//! `nmos-testing`'s `test_04` verifies that both are the same.
//!
//! This module introduces its own notions of a [`Request`], [`Status`], and [`Answer`]. See
//! `docs/adr/0001-sans-io-core.md` for details.
//!
//! # Examples
//!
//! This example demonstrates the steps an adapter of [`NodeApi`] would need to do.
//!
//! ```
//! # use uuid::Uuid;
//! # use nmoose::{Endpoint, Host, Node, NodeId, Port, TaiTime};
//! use nmoose::is04::node_api::{NodeApi, Request};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let endpoint = Endpoint::http(Host::new("node")?, Port::new(8080)?);
//! # let node = Node::new(NodeId::from(Uuid::new_v4()), endpoint, TaiTime::new(0, 0)?);
//! # let node_api = NodeApi::new(node);
//! let request = http::Request::get("/x-nmos/node/v1.3/self").body(())?;
//!
//! let answer = node_api.answer(&Request::new(request.uri().path()));
//!
//! let mut response = http::Response::builder().status(answer.status().code());
//! for (name, value) in answer.headers() {
//!     response = response.header(name, value);
//! }
//! let response = response.body(answer.body().to_string())?;
//!
//! assert_eq!(response.status(), http::StatusCode::OK);
//! assert_eq!(response.headers()["content-type"], "application/json");
//! # Ok(())
//! # }
//! ```

use serde_json::{Value, json};

use crate::node::Node;

/// Answers Node API requests for one [`Node`].
#[derive(Debug)]
pub struct NodeApi {
    node: Node,
}

impl NodeApi {
    /// The root of the subtree the Node API lives in. Adapters route everything
    /// below it to [`answer`](Self::answer).
    ///
    /// > "Other HTTP resources MAY be presented on the same port by the Node,
    /// > provided all NMOS resources are available from the /x-nmos/ path as
    /// > follows: `http(s)://<ip address or hostname>:<port>/x-nmos/<api type>/<api version>/`"
    /// >
    /// > [APIs, API Paths](https://specs.amwa.tv/is-04/v1.3.3/APIs/#api-paths)
    pub const ROOT: &'static str = "/x-nmos";

    /// Creates a [`NodeApi`] for a [`Node`].
    pub fn new(node: Node) -> Self {
        Self { node }
    }

    /// Answers a [`Request`].
    ///
    /// It does not block, does no I/O, and can be called from multiple threads without a lock.
    pub fn answer(&self, request: &Request) -> Answer {
        match request.path() {
            // The nodeapi-base schema lists six children here. Only these three are served yet.
            // See https://specs.amwa.tv/is-04/v1.3.3/schemas/nodeapi-base/
            "/x-nmos/node/v1.3/" => {
                Answer::json(Status::Ok, &json!(["self/", "devices/", "senders/"]))
            }
            "/x-nmos/node/v1.3/self" => Answer::json(Status::Ok, &self.node.json()),
            // A vendor cannot describe devices or senders yet, so a node has none.
            "/x-nmos/node/v1.3/devices" | "/x-nmos/node/v1.3/senders" => {
                Answer::json(Status::Ok, &json!([]))
            }
            _ => Answer::empty(Status::NotFound),
        }
    }
}

/// A request to the [`NodeApi`].
///
/// Today, a request wraps a path only without a query string, e.g. `/x-nmos/node/v1.3/self`.
/// The path is compared exactly as-is, so trailing slashes are not normalized. HTTP method
/// and headers are not supported yet either, so every method yields the same answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    path: String,
}

impl Request {
    /// Creates a [`Request`] from a path as `&str`.
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
        }
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }
}

/// The status variants the [`NodeApi`] supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// A resource was found.
    Ok,
    /// A resource was not found.
    NotFound,
}

impl Status {
    /// Returns the HTTP status code.
    pub fn code(self) -> u16 {
        match self {
            Self::Ok => 200,
            Self::NotFound => 404,
        }
    }
}

/// The answer of a [`NodeApi`] to a [`Request`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    status: Status,
    headers: Vec<(String, String)>,
    body: String,
}

impl Answer {
    /// Returns the [`Status`].
    pub fn status(&self) -> Status {
        self.status
    }

    /// Returns the headers as name and value pairs. Today, that is the `Content-Type` of
    /// the body, which an answer without a body does not have, and
    /// `Access-Control-Allow-Origin`.
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// Returns the body as JSON text, or an empty string if the answer has no body.
    pub fn body(&self) -> &str {
        &self.body
    }

    fn json(status: Status, body: &Value) -> Self {
        // "All APIs MUST provide a JSON representation signalled via Content-Type: application/json headers."
        // See https://specs.amwa.tv/is-04/v1.3.3/APIs/#content-types
        Self::new(
            status,
            vec![("Content-Type".to_string(), "application/json".to_string())],
            body.to_string(),
        )
    }

    fn empty(status: Status) -> Self {
        Self::new(status, Vec::new(), String::new())
    }

    fn new(status: Status, mut headers: Vec<(String, String)>, body: String) -> Self {
        // "all NMOS APIs MUST implement valid CORS HTTP headers in responses to all requests."
        // Any origin may read an answer. Pre-flight `OPTIONS` requests are not answered yet.
        // See https://specs.amwa.tv/is-04/v1.3.3/APIs%20-%20Server%20Side%20Implementation%20Notes/#cross-origin-resource-sharing-cors
        headers.push(("Access-Control-Allow-Origin".to_string(), "*".to_string()));

        Self {
            status,
            headers,
            body,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::node::fixtures::{NODE_ID, node};

    fn body(answer: &Answer) -> Value {
        serde_json::from_str(answer.body()).unwrap()
    }

    fn header<'a>(answer: &'a Answer, name: &str) -> Option<&'a str> {
        answer
            .headers()
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn a_path_with_nothing_there_is_not_found() {
        let answer = NodeApi::new(node()).answer(&Request::new("/nowhere"));

        assert_eq!(answer.status(), Status::NotFound);
        assert_eq!(header(&answer, "Content-Type"), None);
        assert_eq!(answer.body(), "");
    }

    #[test]
    fn an_answer_with_a_body_declares_it_as_json() {
        let answer = NodeApi::new(node()).answer(&Request::new("/x-nmos/node/v1.3/self"));

        assert_eq!(header(&answer, "Content-Type"), Some("application/json"));
    }

    #[test]
    fn every_answer_allows_any_origin_to_read_it() {
        let node_api = NodeApi::new(node());

        for path in [
            "/x-nmos/node/v1.3/",
            "/x-nmos/node/v1.3/self",
            "/x-nmos/node/v1.3/devices",
            "/nowhere",
        ] {
            let answer = node_api.answer(&Request::new(path));

            assert_eq!(
                header(&answer, "Access-Control-Allow-Origin"),
                Some("*"),
                "{path}"
            );
        }
    }

    #[test]
    fn the_node_apis_root_lists_what_is_served() {
        let answer = NodeApi::new(node()).answer(&Request::new("/x-nmos/node/v1.3/"));

        assert_eq!(answer.status(), Status::Ok);
        assert_eq!(body(&answer), json!(["self/", "devices/", "senders/"]));
    }

    #[test]
    fn the_node_api_serves_the_nodes_self() {
        let answer = NodeApi::new(node()).answer(&Request::new("/x-nmos/node/v1.3/self"));

        assert_eq!(answer.status(), Status::Ok);
        assert_eq!(body(&answer)["id"], NODE_ID);
    }

    #[test]
    fn the_node_api_lists_no_devices() {
        let answer = NodeApi::new(node()).answer(&Request::new("/x-nmos/node/v1.3/devices"));

        assert_eq!(answer.status(), Status::Ok);
        assert_eq!(body(&answer), json!([]));
    }

    #[test]
    fn the_node_api_lists_no_senders() {
        let answer = NodeApi::new(node()).answer(&Request::new("/x-nmos/node/v1.3/senders"));

        assert_eq!(answer.status(), Status::Ok);
        assert_eq!(body(&answer), json!([]));
    }
}
