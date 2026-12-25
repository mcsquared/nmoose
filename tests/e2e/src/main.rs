use std::fmt;
use std::path::Path;
use std::process::{Command, ExitCode, Output};

use serde_json::Value;

const NODE_IMAGE: &str = "nmoose-e2e";
const NODE_DOCKERFILE: &str = "tests/e2e/docker/Dockerfile";
const NODE_PORT: &str = "8080";
const NMOS_TESTING_IMAGE: &str = "amwa/nmos-testing:master-017b7d8";

const RESULTS_IN_TESTER: &str = "/tmp/nmoose-results.json";
const RESULTS_MARKER: &str = "--- nmoose: results of nmos-testing ---";
const LOGS_HEADING: &str = "--- nmoose: what the node under test logged ---";

/// The primary mock registry of `nmos-testing`: `PORT_BASE` 5000 + 100 + 2, see
/// `nmostesting/mocks/Registry.py` and `IS0401Test.py`. The node is pointed there
/// directly, as DNS-SD is not supported yet.
const REGISTRY_PORT: &str = "5102";

/// `nmos-testing` clones and pulls the specification repositories into its `cache`
/// directory at every start, see `init_spec_cache` in `nmostesting/NMOSTesting.py`.
/// A named volume keeps them across runs, so that it pulls at most once an hour.
const SPEC_CACHE_VOLUME: &str = "nmoose-e2e-spec-cache:/home/nmos-testing/cache";

const ACCEPTANCE_TESTS: &[AcceptanceTest] = &[AcceptanceTest {
    suite: "IS-04-01",
    test: "test_04",
}];

fn main() -> ExitCode {
    if let Err(failure) = build_node_image() {
        eprintln!("{failure}");
        return ExitCode::FAILURE;
    }

    let mut failed = false;
    for test in ACCEPTANCE_TESTS {
        match test.run() {
            Ok(()) => println!("[e2e] passed: {test}"),
            Err(failure) => {
                eprintln!("[e2e] FAILED: {test}: {failure}");
                failed = true;
            }
        }
    }

    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

struct AcceptanceTest {
    suite: &'static str,
    test: &'static str,
}

impl AcceptanceTest {
    fn run(&self) -> Result<(), String> {
        let node = NodeUnderTest::start(&format!("{}-{}", self.suite, self.test))?;

        self.run_against(&node)
            .map_err(|failure| format!("{failure}\n{}", node.logs()))
    }

    fn run_against(&self, node: &NodeUnderTest) -> Result<(), String> {
        let report = node.run_nmos_testing(self.suite, self.test)?;

        self.judge(&report)
    }

    fn judge(&self, report: &Report) -> Result<(), String> {
        match report.outcome_of(self.test) {
            Some(outcome) if outcome.passed() => Ok(()),
            Some(outcome) => Err(outcome.to_string()),
            None => Err("nmos-testing did not run it".to_string()),
        }
    }
}

impl fmt::Display for AcceptanceTest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.suite, self.test)
    }
}

struct Report {
    results: Vec<Value>,
}

impl Report {
    fn from_json(json: &str) -> Result<Self, String> {
        let report: Value = serde_json::from_str(json)
            .map_err(|error| format!("nmos-testing's results are not JSON: {error}"))?;

        match report["results"].as_array() {
            Some(results) => Ok(Self {
                results: results.clone(),
            }),
            None => Err("nmos-testing's results list no tests".to_string()),
        }
    }

    fn outcome_of(&self, test: &str) -> Option<Outcome> {
        self.results
            .iter()
            .find(|result| result["name"] == test)
            .map(|result| {
                Outcome::new(
                    result["state"].as_str().unwrap_or(""),
                    result["detail"].as_str().unwrap_or(""),
                )
            })
    }
}

struct Outcome {
    state: String,
    detail: String,
}

impl Outcome {
    fn new(state: &str, detail: &str) -> Self {
        Self {
            state: state.to_string(),
            detail: detail.to_string(),
        }
    }

    fn passed(&self) -> bool {
        self.state == "Pass"
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() {
            f.write_str(&self.state)
        } else {
            write!(f, "{}: {}", self.state, self.detail)
        }
    }
}

fn build_node_image() -> Result<(), String> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let status = Command::new("docker")
        .args(["build", "--file", NODE_DOCKERFILE, "--tag", NODE_IMAGE, "."])
        .current_dir(repository)
        .status()
        .map_err(|error| format!("docker build could not be run: {error}"))?;

    if status.success() {
        Ok(())
    } else {
        Err(format!("docker build failed: {status}"))
    }
}

struct NodeUnderTest {
    name: String,
}

impl NodeUnderTest {
    fn start(run: &str) -> Result<Self, String> {
        let run = run.to_lowercase().replace('_', "-");
        let name = format!("nmoose-e2e-{run}-{}", std::process::id());
        docker(&["network", "create", &name])?;
        let node = Self { name };
        docker(&[
            "run",
            "--detach",
            "--name",
            &node.name,
            "--network",
            &node.name,
            "--env",
            &format!("NMOOSE_PORT={NODE_PORT}"),
            "--env",
            &format!("NMOOSE_REGISTRY={}:{REGISTRY_PORT}", node.tester()),
            NODE_IMAGE,
        ])?;

        Ok(node)
    }

    fn tester(&self) -> String {
        format!("{}-tester", self.name)
    }

    fn logs(&self) -> String {
        match docker_output(&["logs", &self.name]) {
            Ok(output) => format!(
                "{LOGS_HEADING}\n{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
            Err(failure) => format!("{LOGS_HEADING}\n{failure}"),
        }
    }

    fn run_nmos_testing(&self, suite: &str, test: &str) -> Result<Report, String> {
        let tests = format!(
            "python3 nmos-test.py suite {suite} --host {} --port {NODE_PORT} --version v1.3 \
             --selection {test} --output {RESULTS_IN_TESTER}; \
             echo '{RESULTS_MARKER}'; cat {RESULTS_IN_TESTER}",
            self.name
        );
        let output = docker_output(&[
            "run",
            "--rm",
            "--name",
            &self.tester(),
            "--network",
            &self.name,
            "--volume",
            SPEC_CACHE_VOLUME,
            "--entrypoint",
            "sh",
            "--workdir",
            "/home/nmos-testing",
            NMOS_TESTING_IMAGE,
            "-c",
            &tests,
        ])?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let (log, results) = stdout.split_once(RESULTS_MARKER).unwrap_or((&stdout, ""));
        print!("{log}");

        if results.trim().is_empty() {
            Err(format!(
                "nmos-testing wrote no results:\n{}",
                String::from_utf8_lossy(&output.stderr)
            ))
        } else {
            Report::from_json(results)
        }
    }
}

impl Drop for NodeUnderTest {
    fn drop(&mut self) {
        for removal in [["rm", "--force", &self.name], ["network", "rm", &self.name]] {
            if let Err(failure) = docker(&removal) {
                eprintln!("[e2e] not removed: {failure}");
            }
        }
    }
}

fn docker(arguments: &[&str]) -> Result<(), String> {
    let output = docker_output(arguments)?;

    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "docker {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn docker_output(arguments: &[&str]) -> Result<Output, String> {
    Command::new("docker")
        .args(arguments)
        .output()
        .map_err(|error| format!("docker could not be run: {error}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn report(results: &[(&str, &str, &str)]) -> Report {
        let results: Vec<Value> = results
            .iter()
            .map(|(name, state, detail)| json!({ "name": name, "state": state, "detail": detail }))
            .collect();

        Report::from_json(&json!({ "suite": "IS-04-01", "results": results }).to_string()).unwrap()
    }

    const TEST_04: AcceptanceTest = AcceptanceTest {
        suite: "IS-04-01",
        test: "test_04",
    };

    #[test]
    fn an_acceptance_test_accepts_a_report_in_which_it_passed() {
        let report = report(&[
            ("set_up_tests", "Not Applicable", ""),
            ("test_04", "Pass", ""),
        ]);

        assert_eq!(TEST_04.judge(&report), Ok(()));
    }

    #[test]
    fn an_acceptance_test_rejects_a_report_in_which_it_failed_and_tells_why() {
        let report = report(&[("test_04", "Fail", "Node 1 was not found in the registry.")]);

        assert_eq!(
            TEST_04.judge(&report),
            Err("Fail: Node 1 was not found in the registry.".to_string())
        );
    }

    #[test]
    fn an_acceptance_test_rejects_a_report_in_which_it_did_not_run() {
        let report = report(&[("set_up_tests", "Not Applicable", "")]);

        assert_eq!(
            TEST_04.judge(&report),
            Err("nmos-testing did not run it".to_string())
        );
    }

    #[test]
    fn an_acceptance_test_accepts_nothing_but_a_pass() {
        for state in ["Warning", "Could Not Test", "Fail"] {
            let report = report(&[("test_04", state, "")]);

            assert!(TEST_04.judge(&report).is_err(), "{state} is not a pass");
        }
    }

    #[test]
    fn an_acceptance_test_does_not_take_another_tests_pass_for_its_own() {
        let report = report(&[("test_04_01", "Pass", ""), ("test_04", "Fail", "")]);

        assert!(TEST_04.judge(&report).is_err());
    }

    #[test]
    fn a_rejection_without_detail_tells_the_state_alone() {
        let report = report(&[("test_04", "Warning", "")]);

        assert_eq!(TEST_04.judge(&report), Err("Warning".to_string()));
    }
}
