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

/// How long `nmos-testing` may take for one run. A run includes fetching the
/// specification repositories, which took seven minutes on a slow network, so
/// the limit is generous: it is there to end a test that hangs.
const TIME_LIMIT_IN_MINUTES: u32 = 10;

/// What `timeout` exits with when it had to end its command.
const EXIT_CODE_OF_A_TIMEOUT: i32 = 124;

const ACCEPTANCE_TESTS: &[AcceptanceTest] = &[
    AcceptanceTest::passing("IS-04-01", "test_04"),
    AcceptanceTest::pending(
        "IS-04-01",
        "test_05",
        "Not enough heartbeats were made in the time period",
    ),
    AcceptanceTest::passing("IS-04-01", "test_20"),
    AcceptanceTest::passing("IS-04-01", "test_21"),
    AcceptanceTest::passing("IS-04-01", "auto_node_4"),
    AcceptanceTest::passing("IS-04-01", "auto_node_11"),
];

fn main() -> ExitCode {
    if let Err(failure) = build_node_image() {
        eprintln!("{failure}");
        return ExitCode::FAILURE;
    }

    let mut failed = false;
    for test in ACCEPTANCE_TESTS {
        match test.run() {
            Ok(verdict) => println!("[e2e] {verdict}: {test}"),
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
    expectation: Expectation,
}

/// What an acceptance test expects `nmos-testing` to report.
enum Expectation {
    Pass,
    /// A `Fail` whose detail begins with this text.
    FailWith(&'static str),
}

/// How an acceptance test ended, when it ended as expected.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Passed,
    Pending,
}

impl AcceptanceTest {
    /// A test the node has to pass.
    const fn passing(suite: &'static str, test: &'static str) -> Self {
        Self {
            suite,
            test,
            expectation: Expectation::Pass,
        }
    }

    /// A test that is expected not to pass yet. It has to fail, with a detail
    /// that begins with `detail`. A slice usually starts with a pending
    /// acceptance test, and ends when the test passes and is promoted to
    /// [`passing`](Self::passing).
    #[allow(dead_code, reason = "between two slices no acceptance test is pending")]
    const fn pending(suite: &'static str, test: &'static str, detail: &'static str) -> Self {
        Self {
            suite,
            test,
            expectation: Expectation::FailWith(detail),
        }
    }

    fn run(&self) -> Result<Verdict, String> {
        let node = NodeUnderTest::start(&format!("{}-{}", self.suite, self.test))?;

        self.run_against(&node)
            .map_err(|failure| format!("{failure}\n{}", node.logs()))
    }

    fn run_against(&self, node: &NodeUnderTest) -> Result<Verdict, String> {
        let report = node.run_nmos_testing(self.suite, self.selection())?;

        self.judge(&report)
    }

    /// What `nmos-testing` takes as `--selection` to run this test. A test it
    /// generates from the API's specification, named `auto_...`, cannot be
    /// selected on its own, only together with all of them, as `auto`.
    fn selection(&self) -> &'static str {
        if self.test.starts_with("auto_") {
            "auto"
        } else {
            self.test
        }
    }

    fn judge(&self, report: &Report) -> Result<Verdict, String> {
        let Some(outcome) = report.outcome_of(self.test) else {
            return Err("nmos-testing did not run it".to_string());
        };

        match self.expectation {
            Expectation::Pass if outcome.passed() => Ok(Verdict::Passed),
            Expectation::Pass => Err(outcome.to_string()),
            Expectation::FailWith(detail) if outcome.failed_with(detail) => Ok(Verdict::Pending),
            Expectation::FailWith(_) if outcome.passed() => {
                Err("passes unexpectedly: promote it from `pending` to `passing`".to_string())
            }
            Expectation::FailWith(detail) => Err(format!(
                "{outcome}\nexpected, as long as it is pending: Fail: {detail}"
            )),
        }
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Passed => "passed",
            Self::Pending => "pending",
        })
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

    fn failed_with(&self, detail: &str) -> bool {
        self.state == "Fail" && self.detail.starts_with(detail)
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
            &format!("NMOOSE_HOST={}", node.name),
            "--env",
            &format!("NMOOSE_PORT={NODE_PORT}"),
            "--env",
            &format!("NMOOSE_REGISTRY_HOST={}", node.tester()),
            "--env",
            &format!("NMOOSE_REGISTRY_PORT={REGISTRY_PORT}"),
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

    fn run_nmos_testing(&self, suite: &str, selection: &str) -> Result<Report, String> {
        let tests = format!(
            "timeout {} python3 nmos-test.py suite {suite} --host {} --port {NODE_PORT} \
             --version v1.3 --selection {selection} --output {RESULTS_IN_TESTER}; \
             code=$?; echo '{RESULTS_MARKER}'; cat {RESULTS_IN_TESTER}; exit $code",
            TIME_LIMIT_IN_MINUTES * 60,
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
        let run = TesterRun::new(
            output.status.code(),
            &String::from_utf8_lossy(&output.stdout),
            &String::from_utf8_lossy(&output.stderr),
        );
        print!("{}", run.log());

        run.report()
    }
}

/// What the tester's container left behind: the exit code of `nmos-testing`,
/// and on stdout its log, then [`RESULTS_MARKER`], then the results as JSON.
struct TesterRun {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl TesterRun {
    fn new(exit_code: Option<i32>, stdout: &str, stderr: &str) -> Self {
        Self {
            exit_code,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
        }
    }

    fn log(&self) -> &str {
        self.log_and_results().0
    }

    /// Reaching the time limit fails the run. No other exit code tells
    /// anything: `nmos-testing` exits with 2 whenever a test failed, a
    /// pending one included.
    fn report(&self) -> Result<Report, String> {
        if self.exit_code == Some(EXIT_CODE_OF_A_TIMEOUT) {
            return Err(format!(
                "nmos-testing did not end within {TIME_LIMIT_IN_MINUTES} minutes"
            ));
        }

        let results = self.log_and_results().1;

        if results.trim().is_empty() {
            Err(format!("nmos-testing wrote no results:\n{}", self.stderr))
        } else {
            Report::from_json(results)
        }
    }

    fn log_and_results(&self) -> (&str, &str) {
        self.stdout
            .split_once(RESULTS_MARKER)
            .unwrap_or((&self.stdout, ""))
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

    const PASSING: AcceptanceTest = AcceptanceTest::passing("IS-04-01", "test_04");
    const PENDING: AcceptanceTest =
        AcceptanceTest::pending("IS-04-01", "test_20", "Unable to find expected key: 'href'");
    const AUTOMATIC: AcceptanceTest = AcceptanceTest::passing("IS-04-01", "auto_node_4");

    #[test]
    fn an_acceptance_test_accepts_a_report_in_which_it_passed() {
        let report = report(&[
            ("set_up_tests", "Not Applicable", ""),
            ("test_04", "Pass", ""),
        ]);

        assert_eq!(PASSING.judge(&report), Ok(Verdict::Passed));
    }

    #[test]
    fn an_acceptance_test_rejects_a_report_in_which_it_failed_and_tells_why() {
        let report = report(&[("test_04", "Fail", "Node 1 was not found in the registry.")]);

        assert_eq!(
            PASSING.judge(&report),
            Err("Fail: Node 1 was not found in the registry.".to_string())
        );
    }

    #[test]
    fn an_acceptance_test_rejects_a_report_in_which_it_did_not_run() {
        let report = report(&[("set_up_tests", "Not Applicable", "")]);

        assert_eq!(
            PASSING.judge(&report),
            Err("nmos-testing did not run it".to_string())
        );
    }

    #[test]
    fn an_acceptance_test_accepts_nothing_but_a_pass() {
        for state in ["Warning", "Could Not Test", "Fail"] {
            let report = report(&[("test_04", state, "")]);

            assert!(PASSING.judge(&report).is_err(), "{state} is not a pass");
        }
    }

    #[test]
    fn an_acceptance_test_does_not_take_another_tests_pass_for_its_own() {
        let report = report(&[("test_04_01", "Pass", ""), ("test_04", "Fail", "")]);

        assert!(PASSING.judge(&report).is_err());
    }

    #[test]
    fn a_rejection_without_detail_tells_the_state_alone() {
        let report = report(&[("test_04", "Warning", "")]);

        assert_eq!(PASSING.judge(&report), Err("Warning".to_string()));
    }

    #[test]
    fn a_pending_test_accepts_a_report_in_which_it_failed_as_expected() {
        let report = report(&[("test_20", "Fail", "Unable to find expected key: 'href'")]);

        assert_eq!(PENDING.judge(&report), Ok(Verdict::Pending));
    }

    #[test]
    fn a_pending_test_expects_only_the_beginning_of_the_detail() {
        let report = report(&[(
            "test_20",
            "Fail",
            "Unable to find expected key: 'href' in the Node API's self resource",
        )]);

        assert_eq!(PENDING.judge(&report), Ok(Verdict::Pending));
    }

    #[test]
    fn a_pending_test_rejects_a_report_in_which_it_passed_and_asks_to_be_promoted() {
        let report = report(&[("test_20", "Pass", "")]);

        assert_eq!(
            PENDING.judge(&report),
            Err("passes unexpectedly: promote it from `pending` to `passing`".to_string())
        );
    }

    #[test]
    fn a_pending_test_rejects_a_report_in_which_it_failed_in_another_way_and_tells_both() {
        let report = report(&[("test_20", "Fail", "Node 1 was not found in the registry.")]);

        assert_eq!(
            PENDING.judge(&report),
            Err("Fail: Node 1 was not found in the registry.\n\
                 expected, as long as it is pending: Fail: Unable to find expected key: 'href'"
                .to_string())
        );
    }

    #[test]
    fn a_pending_test_accepts_no_state_but_a_fail() {
        for state in [
            "Warning",
            "Could Not Test",
            "Test Disabled",
            "Not Applicable",
        ] {
            let report = report(&[("test_20", state, "Unable to find expected key: 'href'")]);

            assert!(PENDING.judge(&report).is_err(), "{state} is not a fail");
        }
    }

    #[test]
    fn a_pending_test_rejects_a_report_in_which_it_did_not_run() {
        let report = report(&[("set_up_tests", "Not Applicable", "")]);

        assert_eq!(
            PENDING.judge(&report),
            Err("nmos-testing did not run it".to_string())
        );
    }

    #[test]
    fn a_tester_run_logs_what_it_printed_before_the_results() {
        let run = TesterRun::new(
            Some(0),
            &format!("the log\n{RESULTS_MARKER}\n{{\"results\": []}}"),
            "",
        );

        assert_eq!(run.log(), "the log\n");
    }

    #[test]
    fn a_tester_run_yields_the_report_it_printed_after_its_log() {
        let results = json!({ "results": [{ "name": "test_04", "state": "Pass", "detail": "" }] });
        let run = TesterRun::new(
            Some(0),
            &format!("the log\n{RESULTS_MARKER}\n{results}"),
            "",
        );

        let report = run.report().unwrap();

        assert_eq!(PASSING.judge(&report), Ok(Verdict::Passed));
    }

    #[test]
    fn a_tester_run_without_results_tells_what_the_tester_complained_about() {
        let run = TesterRun::new(
            Some(0),
            &format!("the log\n{RESULTS_MARKER}\n"),
            "cat: /tmp/nmoose-results.json: No such file or directory",
        );

        assert_eq!(
            run.report().err(),
            Some(
                "nmos-testing wrote no results:\n\
                 cat: /tmp/nmoose-results.json: No such file or directory"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_tester_run_that_never_got_to_its_results_is_all_log() {
        let run = TesterRun::new(Some(0), "the log\n", "the tester was not started");

        assert_eq!(run.log(), "the log\n");
        assert!(run.report().is_err());
    }

    #[test]
    fn a_tester_run_that_reached_the_time_limit_yields_no_report_and_tells_the_limit() {
        let run = TesterRun::new(Some(124), "the log\n", "");

        assert_eq!(
            run.report().err(),
            Some(format!(
                "nmos-testing did not end within {TIME_LIMIT_IN_MINUTES} minutes"
            ))
        );
    }

    #[test]
    fn a_tester_run_in_which_a_test_failed_still_yields_its_report() {
        let results = json!({ "results": [{ "name": "test_04", "state": "Fail", "detail": "" }] });
        let run = TesterRun::new(
            Some(2),
            &format!("the log\n{RESULTS_MARKER}\n{results}"),
            "",
        );

        assert!(run.report().is_ok());
    }

    #[test]
    fn an_acceptance_test_is_selected_by_its_name() {
        assert_eq!(PASSING.selection(), "test_04");
    }

    #[test]
    fn an_automatic_test_is_selected_with_all_automatic_tests() {
        assert_eq!(AUTOMATIC.selection(), "auto");
    }
}
