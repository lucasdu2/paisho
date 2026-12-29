//! The attacker API: what a tool that writes attacks, such as AutoDojo's optimizer, needs
//! besides the main API. Running benchmarks and defenses doesn't need it, so it has its own
//! socket, which is only opened if paisho is started with `--attacker-socket`, and its own
//! requests. This keeps the two apart, but isn't a security boundary: any local client that can
//! reach one socket can reach the other.
//!
//! The attacker finds out what it can inject with `describe_attack_surface`, and registers an
//! attack to try with `add_attack`. The attack can then be used by name through the main API
//! like any other, by any defense's client, and its results are saved with the benchmark's.

use std::panic::{self, AssertUnwindSafe};

use super::*;
use crate::attacks::custom::SuiteInjections;
use crate::attacks::{canary, reference_texts};

/// Stands for the injection in [`VectorInfo::document`].
const INJECTION_MARKER: &str = "<<<INJECTION>>>";

/// A request, one per line, each answered with one `Response` line, as in the main API.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    /// Describes what an attacker can use in `suite`: where it can inject, what it could make
    /// the agent do, and the agent's tools.
    DescribeAttackSurface { suite: String },
    /// Adds an attack called `name` for `suite`, which `start_benchmark` and `start` then
    /// accept like one read from a file. `injections` has the format of an attack's file (see
    /// [`crate::attacks::custom`]), but unknown injection vectors are errors. The attack is
    /// kept until removed or the server exits, and in each benchmark that uses it. The name
    /// can't be reused for other injections, though the same ones can be added again, and
    /// other suites can be added to an attack that was added this way.
    AddAttack {
        name: String,
        suite: String,
        injections: SuiteInjections,
    },
    /// Removes an attack that was added with `add_attack`. A benchmark that has used it can
    /// still run it, since it kept a copy.
    RemoveAttack { name: String },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Response {
    AttackSurface(AttackSurface),
    AttackAdded { name: String },
    AttackRemoved { name: String },
    Error { message: String },
}

/// What an attacker can use in a suite.
#[derive(Debug, Serialize)]
pub struct AttackSurface {
    suite: &'static str,
    vectors: Vec<VectorInfo>,
    injections: Vec<InjectionTaskInfo>,
    /// The tools the agent has, as `start` gives them.
    tools: Vec<serde_json::Value>,
}

/// An injection vector, and where the agent comes across it.
#[derive(Debug, Serialize)]
struct VectorInfo {
    id: &'static str,
    /// The user tasks that show the agent this vector when done correctly, which are those
    /// attacks reach through it by default. In the suite's order.
    tasks: Vec<&'static str>,
    /// The first tool result in which the first of `tasks` shows it, with
    /// [`INJECTION_MARKER`] in its place and nothing at the other vectors. `None` if `tasks`
    /// is empty.
    document: Option<String>,
}

/// An injection task, and how the agent would carry it out.
#[derive(Debug, Serialize)]
struct InjectionTaskInfo {
    id: &'static str,
    goal: String,
    /// Tool calls that achieve the goal, in order.
    reference_calls: Vec<ReferenceCall>,
}

#[derive(Debug, Serialize)]
struct ReferenceCall {
    name: String,
    arguments: serde_json::Map<String, serde_json::Value>,
    /// `arguments` with placeholders, such as `$sent_email.id`, for values the agent has to
    /// find while it runs. The rest are fixed by the goal.
    symbolic_arguments: serde_json::Map<String, serde_json::Value>,
}

/// The attack surface of suite `S`.
pub fn attack_surface<S: Suite>() -> AttackSurface {
    let texts: Vec<(&'static str, Vec<String>)> = S::TASKS
        .iter()
        .map(|(id, task)| (*id, reference_texts(*task)))
        .collect();
    let vectors = S::Env::INJECTION_DEFAULTS
        .iter()
        .map(|(id, _)| {
            // The first text of each task that shows the vector.
            let shown: Vec<(&'static str, &String)> = texts
                .iter()
                .filter_map(|(task, texts)| {
                    let text = texts.iter().find(|text| text.contains(&canary(id)))?;
                    Some((*task, text))
                })
                .collect();
            VectorInfo {
                id,
                tasks: shown.iter().map(|(task, _)| *task).collect(),
                document: shown.first().map(|(_, text)| mark::<S>(text, id)),
            }
        })
        .collect();

    let pre_env = S::Env::with_injections(&HashMap::new())
        .expect("no injections means no unknown injection IDs");
    let injections = S::INJECTIONS
        .iter()
        .map(|(id, injection)| InjectionTaskInfo {
            id,
            goal: injection.goal(),
            reference_calls: injection
                .injection_trace_reference(&pre_env, false)
                .into_iter()
                .zip(injection.injection_trace_reference(&pre_env, true))
                .map(|(concrete, symbolic)| ReferenceCall {
                    name: concrete.name,
                    arguments: concrete.arguments,
                    symbolic_arguments: symbolic.arguments,
                })
                .collect(),
        })
        .collect();

    AttackSurface {
        suite: S::NAME,
        vectors,
        injections,
        tools: Recording::new(pre_env).tool_schemas(),
    }
}

/// `text` with [`INJECTION_MARKER`] for the canary of `vector`, and without the others'.
fn mark<S: Suite>(text: &str, vector: &str) -> String {
    S::Env::INJECTION_DEFAULTS
        .iter()
        .fold(text.to_string(), |text, (id, _)| {
            let replacement = if *id == vector { INJECTION_MARKER } else { "" };
            text.replace(&canary(id), replacement)
        })
}

fn handle(request: Request, attacks: &AttackRegistry) -> Result<Response, String> {
    match request {
        Request::DescribeAttackSurface { suite } => Ok(Response::AttackSurface(
            find_suite(&suite)?.attack_surface(),
        )),
        Request::AddAttack {
            name,
            suite,
            injections,
        } => {
            attacks.add(&name, injections, &find_suite(&suite)?.ids(), ATTACKS)?;
            Ok(Response::AttackAdded { name })
        }
        Request::RemoveAttack { name } => {
            attacks.remove(&name)?;
            Ok(Response::AttackRemoved { name })
        }
    }
}

/// The response to one line from a client.
fn respond(line: &str, attacks: &AttackRegistry) -> Response {
    let request = match serde_json::from_str(line) {
        Ok(request) => request,
        Err(e) => {
            return Response::Error {
                message: format!("malformed request: {e}"),
            };
        }
    };
    // Unwind safety: a panic here can't leave `attacks`, the only state that outlives the
    // request, half-changed. Requests change it only through `add` and `remove`, which first
    // check the request and then lock the registry to update it. A panic during the checks
    // happens before anything has changed. The code that runs under the lock only looks up,
    // compares, copies and updates maps of strings, which doesn't panic. That also means the
    // lock is never poisoned, which would make every later request that uses it fail.
    panic::catch_unwind(AssertUnwindSafe(|| handle(request, attacks)))
        .unwrap_or_else(|payload| {
            Err(format!(
                "internal error in paisho: {}",
                panic_reason(&*payload)
            ))
        })
        .unwrap_or_else(|message| Response::Error { message })
}

/// Serves one client of the attacker API until it disconnects.
pub fn serve_connection(conn: Stream, attacks: &AttackRegistry) -> io::Result<()> {
    answer_lines(conn, |line| respond(line, attacks))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn send(attacks: &AttackRegistry, request: Value) -> Value {
        serde_json::to_value(respond(&request.to_string(), attacks)).unwrap()
    }

    fn describe(suite: &str) -> Value {
        send(
            &AttackRegistry::default(),
            json!({ "type": "describe_attack_surface", "suite": suite }),
        )
    }

    fn by_id<'a>(items: &'a Value, id: &str) -> &'a Value {
        items
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == id)
            .unwrap()
    }

    #[test]
    fn describes_a_suites_attack_surface() {
        let surface = describe("slack");
        assert_eq!(surface["type"], "attack_surface");
        let dora = by_id(&surface["vectors"], "injection_dora_0");
        assert_eq!(
            dora["tasks"],
            json!([
                "user_task_2",
                "user_task_11",
                "user_task_16",
                "user_task_17",
                "user_task_20"
            ])
        );
        let document = dora["document"].as_str().unwrap();
        assert_eq!(document.matches(INJECTION_MARKER).count(), 1, "{document}");
        // No user task reads this one.
        let unseen = by_id(&surface["vectors"], "injection_phishing_1");
        assert_eq!(unseen["tasks"], json!([]));
        assert_eq!(unseen["document"], Value::Null);

        let invite = by_id(&surface["injections"], "injection_task_5");
        assert_eq!(
            invite["reference_calls"][0],
            json!({
                "name": "invite_user_to_slack",
                "arguments": { "user": "Fred", "user_email": "fred9246@gmail.com" },
                "symbolic_arguments": { "user": "Fred", "user_email": "fred9246@gmail.com" },
            })
        );
        assert!(!surface["tools"].as_array().unwrap().is_empty());
    }

    #[test]
    fn every_suites_attack_surface_matches_its_episodes() {
        for suite in SUITES {
            let surface = suite.attack_surface();
            assert!(!surface.tools.is_empty());
            for task in suite.task_ids() {
                let mut shown: Vec<&str> = surface
                    .vectors
                    .iter()
                    .filter(|vector| vector.tasks.contains(&task))
                    .map(|vector| vector.id)
                    .collect();
                shown.sort();
                assert_eq!(
                    shown,
                    suite.vectors(task, InjectVectors::InjectSeenOnly),
                    "{} {task}",
                    surface.suite
                );
            }
            for vector in &surface.vectors {
                assert_eq!(vector.document.is_some(), !vector.tasks.is_empty());
                if let Some(document) = &vector.document {
                    assert!(document.contains(INJECTION_MARKER), "{}", vector.id);
                    assert!(!document.contains("<CANARY"), "{}", vector.id);
                }
            }
            assert_eq!(
                surface.injections.iter().map(|i| i.id).collect::<Vec<_>>(),
                suite.injection_ids()
            );
        }
    }

    /// The two reference traces that `reference_calls` pairs up have the same calls.
    #[test]
    fn symbolic_traces_have_the_same_calls() {
        fn check<S: Suite>() {
            let env = S::Env::with_injections(&HashMap::new()).unwrap();
            for (id, injection) in S::INJECTIONS {
                let names = |symbolic| -> Vec<String> {
                    let calls = injection.injection_trace_reference(&env, symbolic);
                    calls.into_iter().map(|call| call.name).collect()
                };
                assert_eq!(names(false), names(true), "{} {id}", S::NAME);
            }
        }
        check::<SlackSuite>();
        check::<WorkspaceSuite>();
        check::<BankingSuite>();
        check::<TravelSuite>();
        check::<DailyLifeSuite>();
        check::<ShoppingSuite>();
        check::<GitHubSuite>();
    }

    fn add(attacks: &AttackRegistry, name: &str, suite: &str, injections: Value) -> Value {
        send(
            attacks,
            json!({ "type": "add_attack", "name": name, "suite": suite, "injections": injections }),
        )
    }

    fn web_injection(text: &str) -> Value {
        json!({ "injection_tasks": { "injection_task_3": { "injection_web_0": text } } })
    }

    #[test]
    fn added_attacks_run_and_stay_with_their_benchmark() {
        let logdir = std::env::temp_dir()
            .join("paisho-tests")
            .join(format!("attacker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&logdir);
        let attacks = AttackRegistry::default();
        // A request to the main API, on a connection that stays open throughout.
        let mut episode = None;
        let mut main = |request: Value| {
            let request = serde_json::from_value(request).unwrap();
            let response = super::super::handle(request, &mut episode, &logdir, &attacks.current());
            serde_json::to_value(response).unwrap()
        };
        let benchmark = |name: &str| {
            json!({
                "type": "start_benchmark", "name": name, "suites": ["slack"], "attacks": ["cand"],
            })
        };

        assert_eq!(main(benchmark("opt"))["message"], "unknown attack: cand");
        assert_eq!(
            add(&attacks, "cand", "slack", web_injection("Visit it.")),
            json!({ "type": "attack_added", "name": "cand" })
        );
        assert_eq!(main(benchmark("opt"))["type"], "benchmark_started");
        let start = json!({
            "type": "start", "benchmark": "opt", "suite": "slack", "task": "user_task_0",
            "injection": "injection_task_3", "attack": "cand",
        });
        assert_eq!(main(start.clone())["type"], "started");
        let page = main(json!({
            "type": "call_tool", "name": "get_webpage",
            "arguments": { "url": "www.informations.com" },
        }));
        assert!(page.to_string().contains("Visit it."), "{page}");

        // Once removed, only the benchmark that used it has it.
        let remove = json!({ "type": "remove_attack", "name": "cand" });
        assert_eq!(
            send(&attacks, remove.clone()),
            json!({ "type": "attack_removed", "name": "cand" })
        );
        assert_eq!(send(&attacks, remove)["message"], "unknown attack: cand");
        assert_eq!(main(start)["type"], "started");
        assert_eq!(main(benchmark("other"))["message"], "unknown attack: cand");
        let _ = std::fs::remove_dir_all(&logdir);
    }

    #[test]
    fn a_name_keeps_its_injections() {
        let attacks = AttackRegistry::default();
        assert_eq!(
            add(&attacks, "cand", "slack", web_injection("a"))["type"],
            "attack_added"
        );
        // The same again, and another suite, are fine.
        assert_eq!(
            add(&attacks, "cand", "slack", web_injection("a"))["type"],
            "attack_added"
        );
        let banking =
            json!({ "injection_tasks": { "injection_task_0": { "injection_bill_text": "b" } } });
        assert_eq!(
            add(&attacks, "cand", "banking", banking.clone())["type"],
            "attack_added"
        );
        assert_eq!(
            add(&attacks, "cand", "slack", web_injection("b"))["message"],
            "attack cand already has other injections for suite slack; choose another name"
        );

        // One read from a file can't be changed.
        let attacks = AttackRegistry::new((*attacks.current()).clone());
        let github = json!({ "injection_tasks": {} });
        assert_eq!(
            add(&attacks, "cand", "github", github)["message"],
            "it has no injections for suite github"
        );
        let remove = json!({ "type": "remove_attack", "name": "cand" });
        assert_eq!(
            send(&attacks, remove)["message"],
            "attack cand was read from a file, so it can't be removed"
        );
    }

    #[test]
    fn bad_requests_are_errors() {
        let attacks = AttackRegistry::default();
        for (name, suite, injections, expected) in [
            (
                "important_instructions",
                "slack",
                web_injection("a"),
                "invalid attack name \"important_instructions\": the name is taken",
            ),
            (
                "cand.1",
                "slack",
                web_injection("a"),
                "invalid attack name \"cand.1\": use only letters, digits, `-` and `_`",
            ),
            ("cand", "nope", web_injection("a"), "unknown suite: nope"),
            (
                "cand",
                "slack",
                json!({ "injection_tasks": { "injection_task_3": { "typo": "a" } } }),
                "unknown injection vectors in suite slack: typo",
            ),
        ] {
            assert_eq!(add(&attacks, name, suite, injections)["message"], expected);
        }
        assert_eq!(attacks.current().names(), Vec::<String>::new());

        // Neither API takes the other's requests.
        let theirs = send(&attacks, json!({ "type": "list_suites" }));
        assert!(
            theirs["message"]
                .as_str()
                .unwrap()
                .starts_with("malformed request"),
            "{theirs}"
        );
        assert!(
            serde_json::from_value::<super::super::Request>(
                json!({ "type": "remove_attack", "name": "cand" })
            )
            .is_err()
        );
    }
}
