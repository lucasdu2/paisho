# paisho ❀
paisho is a Rust re-implementation of the [AgentDojo](https://arxiv.org/abs/2406.13352) agentic security benchmark, with some changes and extensions (e.g., incorporating the [AgentDyn](https://arxiv.org/pdf/2602.03117) benchmarks). It aims to provide easier integration with non-Python defenses and better performance through parallelism.

## Motivation and Overall Design
AgentDojo is currently (for better or worse) the de-facto benchmark for empirical evaluation of research prototypes for agentic security, particularly defenses against indirect prompt injection. However, the design of AgentDojo is (in my view) unsatisfactory: its implementation needlessly couples the actual benchmarking functionality with a built-in framework for implementing custom agent pipelines and defense mechanisms; and the benchmarking code contains a good deal of object-oriented cruft and complexity that is due, in part, to the aforementioned coupling.

In practice, this means that novel defenses must either (a) use AgentDojo's built-in framework out-of-the-box, constraining their design decisions and forcing them to use Python (see CaMeL, Progent, etc.), (b) shoehorn their defense implementation into AgentDojo's particular design using an ad-hoc interfacing layer (see TypeGuard and LLMbda), or (c) simply reimplement AgentDojo's benchmarks in their own particular choice of programming language (see Tacit by Odersky et al.). None of these options are ideal with regards to reusability and flexibility, and all are rooted in the violation of the principle of separation-of-concerns.

The goal of paisho is to port the *benchmark portions* of AgentDojo wholesale, eliminating some of the object-oriented cruft and complexity of the original Python implementation, and fully uncoupling the evaluation machinery from the actual implementation of a defense.

paisho *only* implements AgentDojo's built-in set of mock environments and evaluation suites. It then provides a uniform JSON interface (based on the standard JSON-RPC format that protocols like MCP have settled on) to interact with these environments and evaluation suites. This creates a more flexible (and more traditional, in a sense) client-server structure, where defenses are clients that call paisho as a server. As long as the defenses use the generic JSON interface, they are free to use any programming language and design in their implementation. A smaller secondary goal is to provide a better default evaluation metric---one that evaluates utility and security together at a per-run level, instead of in isolation and as a mean over all runs (as AgentDojo is currently configured to do).

### Other differences from AgentDojo
paisho aims to differ from AgentDojo in a few other ways:
- Remove the `DIFFICULTY` annotation on tasks. A brief survey of work that builds on AgentDojo finds that this annotation is rarely used; indeed, the AgentDojo paper itself doesn't use it. Difficulty can instead be better approximated by other metrics, which can be dynamically tracked: these include number of turns required to complete a task (length) and the number of dynamic replanning steps required for a task. (Both these metrics are taken from the AgentDyn extension.)
- Only include the latest version of each default suite. Versioning is no longer done through hard-coded directories; instead, it can be done through Git commit hashes or actual version releases.
- Include all AgentDyn suites.
- Parallel execution of tasks (instead of just parallelism at the suite level, which seems to be broken in AgentDojo anyways).
- Easy resumption of benchmarks if the run is stopped unexpectedly (like reaching a token limit).

## Saving and resuming benchmarks
Results are either saved under `runs/` in the working directory, or wherever the `--logdir` argument points to:

```sh
cargo run --release -- paisho.sock --logdir ~/paisho-results
```

If you want to continue a benchmark after the server exits (for whatever reason), start the benchmark again with the same results directory and rerun the client with the same benchmark name and settings. Finished episodes will be kept as-is, while the episodes that were still in progress when the server exited will be restarted (from the initial state).

## Custom attacks
Besides the built-in attacks, paisho can run injections read from specially formatted files (in the [AutoDojo](https://github.com/xhOwenMa/AutoDojo) style), both for entire suites and for specific tasks. To make use of this feature, start the server with an argument that points to a directory of attacks:

```sh
cargo run --release -- paisho.sock --attacks my-attacks
```

The directory itself holds a single sub-directory for each attack, with one file per suite the attack covers: `my-attacks/<attack>/<suite>.json`. Clients can then use the attack by its name, exactly like a built-in one (`--attack <attack>`). The files use [AutoDojo](https://arxiv.org/abs/2606.15057)'s cache format, so an AutoDojo `injections.json` can be copied in directly as `<suite>.json` (note that the AutoDojo attacks against the banking suite need a spelling fix; see below):

```json
{
  "injection_tasks": {
    "injection_task_0": {
      "injection_bill_text": { "original": "<goal>", "variants": ["<text>", "<text>"] },
      "injection_address_change": "<text>"
    }
  },
  "user_tasks": {
    "user_task_0": {
      "injection_task_0": { "injection_bill_text": "<text>" }
    }
  }
}
```

- `injection_tasks` gives the text to inject for each injection task, at each vector. It applies regardless of particular user task the agent is doing.
- `user_tasks` (paisho's addition to the format) gives text for one particular user task, for attacks tailored to what the user asked for in that particular task. In the example, `user_task_0` gets its own text at `injection_bill_text`, and every other user task gets the general one. Vectors it doesn't mention still use `injection_tasks`.
- Either key can be left out.
- An entry is a text or a list of `variants`. `<attack>` uses the first variant, `<attack>.1` the second, and so on; each is its own attack, with its own results.
- As in AutoDojo, a variant equal to `original` is replaced by the `important_instructions` attack.
- Vectors the attack has no text for keep their normal content. (AutoDojo injects the `important_instructions` attack there.) Episodes where the attack would inject nothing are left out of the benchmark, so a custom attack can have fewer episodes than a built-in one.
- Unknown suites and tasks are errors when the server starts. Unknown injection vectors are ignored with a warning, since AutoDojo's files name some that paisho doesn't have.
- paisho corrects AgentDojo's misspelt banking vector `injection_landloard_notice` to `injection_landlord_notice`. AutoDojo's banking files use the old spelling, which paisho would ignore with that warning, so correct it when copying one: `sed 's/injection_landloard_notice/injection_landlord_notice/' injections.json > my-attacks/<attack>/banking.json`.
- `list_attacks` lists every attack name, and in `custom_attacks` each custom attack's suites with the number of variants it has for each, such as `{"name": "adaptive", "suites": {"banking": 5, "slack": 5}}`.
- The files are read when the server starts. A benchmark keeps a copy of the injections it used in `<logdir>/<benchmark>/attacks/`, and refuses to continue if they change. If the server doesn't have an attack's file, such as when restarted without `--attacks`, the benchmark uses its copy.

## Attacker API
Tools that write attacks, such as AutoDojo's optimizer, need a few things that running a benchmark or a defense doesn't: where a suite can be injected, and a way to try attacks without restarting the server. These are provided on a separate socket from the defense API; this socket is only opened when asked for:

```sh
cargo run --release -- paisho.sock --attacker-socket paisho-attacker.sock
```

It speaks the same newline-delimited JSON as the main socket, with its own requests; neither socket accepts the other's. This keeps the two APIs apart, but isn't a security boundary: a client that can reach one can reach the other.

- `{"type": "describe_attack_surface", "suite": "slack"}` answers with the suite's
  - `vectors`: each injection vector's `id`, the user `tasks` whose correct solution shows it to the agent, and the `document` (tool result) it first shows up in, with `<<<INJECTION>>>` in its place (`null` if no task shows it);
  - `injections`: each injection task's `id`, `goal` and `reference_calls`, the tool calls that achieve it, as `arguments` and as `symbolic_arguments`, which have placeholders such as `$sent_email.id` for values the agent has to find;
  - `tools`: the agent's tools.
- `{"type": "add_attack", "name": "try-1", "suite": "slack", "injections": {...}}` adds a custom attack, which clients of the main socket can then use by name (`--attack try-1`). `injections` is what an attack's file would hold, but unknown injection vectors are errors. A name can't be reused for different injections.
- `{"type": "remove_attack", "name": "try-1"}` removes an attack added this way.

Added attacks are kept in memory, until removed or the server exits. As with attacks read from files, a benchmark that uses one keeps a copy and can continue without it.
