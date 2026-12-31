use std::fmt;

use serde_json::{Value, json};
use uuid::Uuid;

use crate::endpoint::Endpoint;
use crate::tai::TaiTime;

/// The UUID for a Node.
///
/// It currently accepts any UUID, where IS-04 accepts fewer. The `id` of every
/// resource has to match
///
/// > `^[0-9a-f]{8}-[0-9a-f]{4}-[1-5][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`
/// >
/// > [JSON schema resource_core](https://specs.amwa.tv/is-04/v1.3.3/schemas/resource_core/)
///
/// which is lowercase and hyphenated, of UUID versions 1 to 5, in the RFC 4122
/// variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeId(Uuid);

impl From<Uuid> for NodeId {
    fn from(uuid: Uuid) -> Self {
        Self(uuid)
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// An NMOS node.
///
/// A vendor creates one for its media system and hands it to a
/// [`Registration`](crate::is04::registration::Registration) and a
/// [`NodeApi`](crate::is04::node_api::NodeApi). Today, a node has an id, the
/// endpoint of its Node API and the time it was made.
#[derive(Debug)]
pub struct Node {
    id: NodeId,
    endpoint: Endpoint,
    made_at: TaiTime,
}

impl Node {
    /// Creates an NMOS node with the given `id`, whose Node API is reached at
    /// `endpoint`, and which was made at `made_at`.
    ///
    /// The node tells registries and controllers this endpoint. It
    /// does not listen there: serving the Node API is done by an adapter.
    ///
    /// The node tells `made_at` as its `version`. A node that is made again
    /// with the same `id`, but with something else changed, needs a later
    /// time.
    pub fn new(id: NodeId, endpoint: Endpoint, made_at: TaiTime) -> Self {
        Self {
            id,
            endpoint,
            made_at,
        }
    }

    /// Returns the node's id.
    pub(crate) fn id(&self) -> NodeId {
        self.id
    }

    /// Renders the node's JSON resource to be consumed by the
    /// [`Registration`](crate::is04::registration::Registration) and
    /// [`NodeApi`](crate::is04::node_api::NodeApi).
    pub(crate) fn json(&self) -> Value {
        // The node schema requires every field below. A vendor cannot
        // describe the empty ones yet.
        // See https://specs.amwa.tv/is-04/v1.3.3/schemas/node/
        json!({
            "id": self.id.to_string(),
            // "String formatted TAI timestamp (<seconds>:<nanoseconds>) indicating
            // precisely when an attribute of the resource last changed"
            // A node cannot change yet, so that is when it was made.
            // See https://specs.amwa.tv/is-04/v1.3.3/schemas/resource_core/
            "version": self.made_at.to_string(),
            "label": "",
            "description": "",
            "tags": {},
            // "HTTP access href for the Node's API (deprecated)"
            "href": self.endpoint.url_for("/"),
            "api": {
                "versions": ["v1.3"],
                "endpoints": [self.endpoint.json()],
            },
            "caps": {},
            "services": [],
            "clocks": [],
            "interfaces": [],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_id_is_written_lowercase_and_hyphenated() {
        let uuid = Uuid::parse_str("DD2BF566-4D30-4886-854E-EC99A206E1E7").unwrap();

        // The id pattern of IS-04's resource_core schema is lowercase and hyphenated,
        // however the UUID was given.
        // See https://specs.amwa.tv/is-04/v1.3.3/schemas/resource_core/
        assert_eq!(
            NodeId::from(uuid).to_string(),
            "dd2bf566-4d30-4886-854e-ec99a206e1e7"
        );
    }

    #[test]
    fn a_node_renders_its_json_resource() {
        assert_eq!(
            fixtures::node().json(),
            json!({
                "id": fixtures::NODE_ID,
                "version": "1439299836:10",
                "label": "",
                "description": "",
                "tags": {},
                "href": "http://node.example:8010/",
                "api": {
                    "versions": ["v1.3"],
                    "endpoints": [
                        { "host": "node.example", "port": 8010, "protocol": "http" },
                    ],
                },
                "caps": {},
                "services": [],
                "clocks": [],
                "interfaces": [],
            })
        );
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    use crate::endpoint::fixtures::endpoint;
    use crate::tai::TaiTime;

    pub(crate) const NODE_ID: &str = "5cc590a5-c2ae-4afa-8e7b-9d5479af7471";

    pub(crate) fn node() -> Node {
        Node::new(
            Uuid::parse_str(NODE_ID).unwrap().into(),
            endpoint("node.example", 8010),
            TaiTime::new(1_439_299_836, 10).unwrap(),
        )
    }
}
