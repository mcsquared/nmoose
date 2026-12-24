/// A network endpoint specified by a protocol, a host as DNS name, IPv4, or IPv6 and a port.
///
/// IPv6 hosts are passed in brackets, e.g. `[::1]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    host: String,
    port: u16,
}

impl Endpoint {
    const PROTOCOL: &'static str = "http";

    /// Creates an HTTP endpoint specified by `host` and `port`.
    pub fn http(host: &str, port: u16) -> Self {
        Self {
            host: host.to_string(),
            port,
        }
    }

    /// Creates a URL for a given `path` on this endpoint.
    pub(crate) fn url_for(&self, path: &str) -> String {
        format!("{}://{}:{}{path}", Self::PROTOCOL, self.host, self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_endpoint_turns_a_path_into_a_url_with_its_protocol_host_and_port() {
        let endpoint = Endpoint::http("registry.example", 1234);

        assert_eq!(
            endpoint.url_for("/x-nmos/registration/v1.3/resource"),
            "http://registry.example:1234/x-nmos/registration/v1.3/resource"
        );
    }
}
