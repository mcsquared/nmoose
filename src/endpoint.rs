use std::error::Error;
use std::fmt;

/// A network endpoint specified by a protocol, a host as DNS name, IPv4, or IPv6 and a [`Port`].
///
/// IPv6 hosts are passed in brackets, e.g. `[::1]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    host: String,
    port: Port,
}

impl Endpoint {
    const PROTOCOL: &'static str = "http";

    /// Creates an HTTP endpoint specified by `host` and `port`.
    pub fn http(host: &str, port: Port) -> Self {
        Self {
            host: host.to_string(),
            port,
        }
    }

    /// Creates a URL for a given `path` on this endpoint.
    pub(crate) fn url_for(&self, path: &str) -> String {
        format!("{}://{}:{}{path}", Self::PROTOCOL, self.host, self.port.0)
    }
}

/// The port of an [`Endpoint`]: any port number but 0.
///
/// The node schema of IS-04 gives `port` a minimum of 1 in `api.endpoints`.
/// See <https://specs.amwa.tv/is-04/v1.3.3/schemas/node/>
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Port(u16);

impl Port {
    /// Makes a port of its number.
    ///
    /// # Errors
    ///
    /// Refuses 0.
    pub fn new(port: u16) -> Result<Self, InvalidPort> {
        if port == 0 {
            return Err(InvalidPort(()));
        }

        Ok(Self(port))
    }
}

/// Tells that a number is not a [`Port`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidPort(());

impl fmt::Display for InvalidPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0 is not a port")
    }
}

impl Error for InvalidPort {}

#[cfg(test)]
mod tests {
    use super::fixtures::endpoint;
    use super::*;

    #[test]
    fn an_endpoint_turns_a_path_into_a_url_with_its_protocol_host_and_port() {
        let endpoint = endpoint("registry.example", 1234);

        assert_eq!(
            endpoint.url_for("/x-nmos/registration/v1.3/resource"),
            "http://registry.example:1234/x-nmos/registration/v1.3/resource"
        );
    }

    #[test]
    fn a_port_is_any_number_but_0() {
        assert!(Port::new(0).is_err());
        assert!(Port::new(1).is_ok());
        assert!(Port::new(u16::MAX).is_ok());
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    pub(crate) fn endpoint(host: &str, port: u16) -> Endpoint {
        Endpoint::http(host, Port::new(port).unwrap())
    }
}
