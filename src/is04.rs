//! The Registration and Node API.
//!
//! In NMOS, a node takes part in IS-04 in two ways. It serves its resources through
//! the [`node_api::NodeApi`], and it registers them at a registry through a
//! [`registration::Registration`].
//!
//! Today, only the node resource itself is supported, in
//! [IS-04 v1.3](https://specs.amwa.tv/is-04/v1.3.3/) over HTTP. DNS-SD
//! discovery is not supported yet so registries are explicitly given through
//! [`Endpoint`](crate::Endpoint).

pub mod node_api;
pub mod registration;
