use std::error::Error;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use serde_json::{Value, json};

/// A network endpoint specified by a protocol, a [`Host`] and a [`Port`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    host: Host,
    port: Port,
}

impl Endpoint {
    const PROTOCOL: &'static str = "http";

    /// Creates an HTTP endpoint specified by `host` and `port`.
    pub fn http(host: Host, port: Port) -> Self {
        Self { host, port }
    }

    /// Creates a URL for a given `path` on this endpoint.
    pub(crate) fn url_for(&self, path: &str) -> String {
        format!(
            "{}://{}:{}{path}",
            Self::PROTOCOL,
            self.host.in_url(),
            self.port.0
        )
    }

    /// Renders the endpoint as an entry of `api.endpoints` in a node's JSON
    /// resource.
    pub(crate) fn json(&self) -> Value {
        json!({
            // "IP address or hostname which the Node API is running on"
            // See https://specs.amwa.tv/is-04/v1.3.3/schemas/node/
            "host": self.host.plain(),
            "port": self.port.0,
            "protocol": Self::PROTOCOL,
        })
    }
}

/// The host of an [`Endpoint`]: a host name, an IPv4 address or an IPv6
/// address, according to the IS-04 node schema.
///
/// See <https://specs.amwa.tv/is-04/v1.3.3/schemas/node/>
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host(Kind);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// An IPv6 address, which is written in brackets in a URL and without
    /// them everywhere else.
    Ipv6(Ipv6Addr),
    Ipv4(Ipv4Addr),
    /// A host name, in lowercase however it was given:
    ///
    /// > "Although host is case-insensitive, producers and normalizers should
    /// > use lowercase for registered names and hexadecimal addresses for the
    /// > sake of uniformity"
    /// >
    /// > [RFC 3986, section 3.2.2](https://www.rfc-editor.org/rfc/rfc3986#section-3.2.2)
    Name(String),
}

impl Host {
    /// The longest host name as text.
    ///
    /// > "the total number of octets that represent a domain name (i.e., the
    /// > sum of all label octets and label lengths) is limited to 255."
    /// >
    /// > [RFC 1034, section 3.1](https://www.rfc-editor.org/rfc/rfc1034#section-3.1)
    ///
    /// The octets are those of a DNS message, where each label has a length
    /// octet before it and the name ends with the length octet of the root.
    /// As text, the labels have only dots between them: `node.example` is 12
    /// characters and 14 octets. A name is always two characters shorter
    /// than it is in octets, so 255 octets are 253 characters.
    const LONGEST_NAME: usize = 253;

    /// Reads a host from text. Addresses are read as [`std::net`] reads them,
    /// so an IPv6 address is given without brackets, e.g. `::1`.
    ///
    /// A host name is read according to RFC 1123: labels of letters, digits
    /// and hyphens, separated by dots. A label neither starts nor ends with
    /// a hyphen, and the last label is not a number, neither in digits nor
    /// in hexadecimal like `0x10`. The lengths are those of RFC 1034: a label
    /// has at most 63 characters, the name at most 253.
    ///
    /// The node schema of IS-04 lets more pass as a host name. This does not:
    /// the host stands in the node's `href` too, and not every text the
    /// schema lets pass makes a URL there. A node tells its host to
    /// registries and controllers, which do not all read a host the same
    /// way. So a host is refused where they could differ.
    ///
    /// A host is told as all of them read it, which is not always as it was
    /// given: a host name is kept in lowercase, and an IPv6 address as
    /// [`std::net`] writes it, e.g. `2001:db8::1` for `2001:DB8:0:0:0:0:0:1`.
    ///
    /// For now, a registry's host follows the same rules, though only the
    /// node reads it. A registry's host name may need to be more permissive,
    /// e.g. to take an underscore, as container names have them, or the dot
    /// at the end of the name in a DNS SRV record, which service discovery
    /// reads.
    ///
    /// # Errors
    ///
    /// Refuses a `host` that is not a host name, an IPv4 address or an IPv6
    /// address.
    pub fn new(host: &str) -> Result<Self, InvalidHost> {
        if let Ok(address) = host.parse() {
            return Ok(Self(Kind::Ipv6(address)));
        }
        if let Ok(address) = host.parse() {
            return Ok(Self(Kind::Ipv4(address)));
        }
        if !Self::is_name(host) {
            return Err(InvalidHost::new(host, Reason::NoHost));
        }
        if let Some(number) = Self::number_at_the_end_of(host) {
            return Err(InvalidHost::new(
                host,
                Reason::EndsInNumber(number.to_string()),
            ));
        }

        Ok(Self(Kind::Name(host.to_ascii_lowercase())))
    }

    fn is_name(host: &str) -> bool {
        host.len() <= Self::LONGEST_NAME && host.split('.').all(Self::is_label)
    }

    /// The last label of a name, if it is a number. Such a name is refused,
    /// as a URL would take it for an IPv4 address:
    ///
    /// > "a valid host name can never have the dotted-decimal form #.#.#.#,
    /// > since at least the highest-level component label will be alphabetic."
    /// >
    /// > [RFC 1123, section 2.1](https://www.rfc-editor.org/rfc/rfc1123#section-2.1)
    ///
    /// The last label does not have to be alphabetic here. It is refused only
    /// when it is a number.
    fn number_at_the_end_of(name: &str) -> Option<&str> {
        name.rsplit('.').next().filter(|last| Self::is_number(last))
    }

    /// A number is what the routines that turn a text into an address read as
    /// one, and that is more than digits:
    ///
    /// > "some implementations allow each dotted part to be interpreted as
    /// > decimal, octal, or hexadecimal, as specified in the C language (i.e.,
    /// > a leading 0x or 0X implies hexadecimal; a leading 0 implies octal;
    /// > otherwise, the number is interpreted as decimal)."
    /// >
    /// > [RFC 3986, section 7.4](https://www.rfc-editor.org/rfc/rfc3986#section-7.4)
    ///
    /// Which labels are numbers is taken from the URL Standard, by which
    /// browsers read a host. A label of digits is one, and so is
    ///
    /// > "\"0X\" or \"0x\", followed by zero or more ASCII hex digits."
    /// >
    /// > [URL Standard, ends in a number checker](https://url.spec.whatwg.org/commit-snapshots/a08ef586d5425254f5555838ab91ef80445b5843/#ends-in-a-number-checker)
    ///
    /// So `0x` without a digit is a number too.
    fn is_number(label: &str) -> bool {
        let hexadecimal = label.strip_prefix("0x").or(label.strip_prefix("0X"));

        match hexadecimal {
            Some(digits) => digits.chars().all(|digit| digit.is_ascii_hexdigit()),
            None => label.chars().all(|digit| digit.is_ascii_digit()),
        }
    }

    /// The node schema gives `host` the format `hostname`, which JSON Schema
    /// draft 4 defines by RFC 1034, section 3.1. That section limits the
    /// lengths only. A label is held to the syntax of a host name here, which
    /// is stricter:
    ///
    /// > "They must start with a letter, end with a letter or digit, and have
    /// > as interior characters only letters, digits, and hyphen. [...] Labels
    /// > must be 63 characters or less."
    /// >
    /// > [RFC 1034, section 3.5](https://www.rfc-editor.org/rfc/rfc1034#section-3.5)
    ///
    /// A label may start with a digit as well:
    ///
    /// > "the restriction on the first character is relaxed to allow either a
    /// > letter or a digit."
    /// >
    /// > [RFC 1123, section 2.1](https://www.rfc-editor.org/rfc/rfc1123#section-2.1)
    fn is_label(label: &str) -> bool {
        (1..=63).contains(&label.len())
            && label.starts_with(|first: char| first.is_ascii_alphanumeric())
            && label.ends_with(|last: char| last.is_ascii_alphanumeric())
            && label
                .chars()
                .all(|interior| interior.is_ascii_alphanumeric() || interior == '-')
    }

    /// Writes the host as it stands in a URL, where an IPv6 address is
    /// enclosed in brackets (RFC 3986, section 3.2.2).
    fn in_url(&self) -> String {
        match &self.0 {
            Kind::Ipv6(address) => format!("[{address}]"),
            Kind::Ipv4(address) => address.to_string(),
            Kind::Name(name) => name.clone(),
        }
    }

    /// Writes the host plainly, as it stands outside of a URL.
    fn plain(&self) -> String {
        match &self.0 {
            Kind::Ipv6(address) => address.to_string(),
            Kind::Ipv4(address) => address.to_string(),
            Kind::Name(name) => name.clone(),
        }
    }
}

/// Tells that a text is not a [`Host`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidHost {
    given: String,
    reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Reason {
    /// Neither a host name nor an address.
    NoHost,
    /// A host name by RFC 1123, whose last label is this number.
    EndsInNumber(String),
}

impl InvalidHost {
    fn new(given: &str, reason: Reason) -> Self {
        Self {
            given: given.to_string(),
            reason,
        }
    }
}

impl fmt::Display for InvalidHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` is not a host: ", self.given)?;

        match &self.reason {
            Reason::NoHost => write!(
                f,
                "expected a host name (RFC 1123), an IPv4 address, \
                 or an IPv6 address without brackets"
            ),
            Reason::EndsInNumber(number) => write!(
                f,
                "its last label `{number}` is a number, \
                 and a URL would take such a name for an IPv4 address"
            ),
        }
    }
}

impl Error for InvalidHost {}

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
    use serde_json::json;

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
    fn an_endpoint_renders_its_host_port_and_protocol() {
        let endpoint = endpoint("node.example", 8010);

        assert_eq!(
            endpoint.json(),
            json!({ "host": "node.example", "port": 8010, "protocol": "http" })
        );
    }

    #[test]
    fn an_ipv6_endpoint_renders_its_host_without_brackets() {
        let endpoint = endpoint("2001:db8::1", 8010);

        assert_eq!(endpoint.json()["host"], "2001:db8::1");
    }

    #[test]
    fn an_ipv6_endpoint_puts_its_host_in_brackets_in_a_url() {
        let endpoint = endpoint("2001:db8::1", 8010);

        assert_eq!(endpoint.url_for("/"), "http://[2001:db8::1]:8010/");
    }

    #[test]
    fn a_host_is_a_host_name_an_ipv4_or_an_ipv6_address() {
        for host in [
            "node",
            "node.example",
            "Node-1.example",
            "1node",
            "123.example",
            "0x10.example",
            "0xg",
            "192.0.2.1",
            "2001:db8::1",
        ] {
            assert!(Host::new(host).is_ok(), "{host}");
        }
    }

    #[test]
    fn a_host_name_is_kept_in_lowercase() {
        let endpoint = endpoint("Node-1.Example", 8010);

        assert_eq!(endpoint.url_for("/"), "http://node-1.example:8010/");
    }

    #[test]
    fn a_host_name_is_the_same_host_in_any_case() {
        assert_eq!(Host::new("Node.Example"), Host::new("node.example"));
    }

    #[test]
    fn an_ipv6_address_is_kept_as_std_net_writes_it() {
        let endpoint = endpoint("2001:DB8:0:0:0:0:0:1", 8010);

        assert_eq!(endpoint.url_for("/"), "http://[2001:db8::1]:8010/");
    }

    #[test]
    fn an_ipv6_address_in_brackets_is_no_host() {
        assert!(Host::new("[2001:db8::1]").is_err());
    }

    #[test]
    fn a_text_that_is_no_host_name_is_no_host() {
        for host in [
            "",
            "node_1",
            "-node",
            "node-",
            "node..example",
            "node.example.",
            "node:8010",
            "http://node",
        ] {
            assert!(Host::new(host).is_err(), "{host}");
        }
    }

    #[test]
    fn a_label_of_a_host_name_has_at_most_63_characters() {
        assert!(Host::new(&"a".repeat(63)).is_ok());
        assert!(Host::new(&"a".repeat(64)).is_err());
    }

    #[test]
    fn a_host_name_has_at_most_253_characters() {
        let name_of_253 = ["a"; 127].join(".");
        let name_of_254 = format!("a{name_of_253}");

        assert!(Host::new(&name_of_253).is_ok());
        assert!(Host::new(&name_of_254).is_err());
    }

    #[test]
    fn a_name_whose_last_label_is_a_number_is_no_host() {
        for host in [
            "123",
            "node.123",
            "192.0.2",
            "192.0.2.256",
            "0x10",
            "0X1F",
            "0x",
            "node.0x10",
        ] {
            assert!(Host::new(host).is_err(), "{host}");
        }
    }

    #[test]
    fn a_refused_host_tells_what_it_was_given() {
        let refusal = Host::new("node_1").unwrap_err();

        assert!(refusal.to_string().contains("node_1"), "{refusal}");
    }

    #[test]
    fn a_name_refused_for_its_last_label_tells_that_it_is_a_number() {
        let refusal = Host::new("node.0x10").unwrap_err();

        assert!(
            refusal
                .to_string()
                .contains("its last label `0x10` is a number"),
            "{refusal}"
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
        Endpoint::http(Host::new(host).unwrap(), Port::new(port).unwrap())
    }
}
