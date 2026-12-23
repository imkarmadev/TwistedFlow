//! Checks the run info (timing, inputs, counts) the engine attaches to status
//! events when `RunFlowOpts::record_runs` is on.

extern crate twistedflow_nodes;

use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use twistedflow_engine::{
    build_registry, load_wasm_plugins_from_bytes, run_flow, ExecContext, FlowFile, FlowGraph,
    GraphIndex, Node, NodeCtx, NodeResult, RunFlowOpts, StatusEvent, SubflowNode,
};

type Events = Arc<Mutex<Vec<(String, StatusEvent)>>>;

/// Data node without a cache that counts how often it really executes.
struct CountingSource(Arc<AtomicUsize>);

impl Node for CountingSource {
    fn execute<'a>(
        &'a self,
        _ctx: NodeCtx<'a>,
    ) -> Pin<Box<dyn Future<Output = NodeResult> + Send + 'a>> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            NodeResult::Data(Some(json!(42)))
        })
    }
}

fn node(id: &str, kind: &str, data: Value) -> Value {
    json!({ "id": id, "type": kind, "data": data })
}

fn exec(from: &str, handle: &str, to: &str) -> Value {
    json!({
        "source": from, "sourceHandle": handle,
        "target": to, "targetHandle": "exec-in",
        "data": { "kind": "exec" },
    })
}

fn data(from: &str, from_pin: &str, to: &str, to_pin: &str) -> Value {
    json!({
        "source": from, "sourceHandle": format!("out:{from_pin}"),
        "target": to, "targetHandle": format!("in:{to_pin}"),
        "data": { "kind": "data" },
    })
}

struct Run {
    record: bool,
    context: ExecContext,
    extra_nodes: Vec<(String, Box<dyn Node>)>,
    cancel: CancellationToken,
    events: Events,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            record: true,
            context: ExecContext::default(),
            extra_nodes: Vec::new(),
            cancel: CancellationToken::new(),
            events: Events::default(),
        }
    }
}

impl Run {
    /// Runs the flow and returns every status event it sent.
    async fn go(self, nodes: Vec<Value>, edges: Vec<Value>) -> Vec<(String, StatusEvent)> {
        let graph: FlowGraph =
            serde_json::from_value(json!({ "nodes": nodes, "edges": edges })).unwrap();
        let mut registry = build_registry();
        registry.extend(self.extra_nodes);
        let sink = self.events.clone();
        let opts = Arc::new(RunFlowOpts {
            index: Arc::new(GraphIndex::build(&graph)),
            context: self.context,
            run_key: "test".into(),
            on_status: Box::new(move |id, event| {
                sink.lock().unwrap().push((id.to_string(), event));
            }),
            on_log: Arc::new(|_| {}),
            cancel: self.cancel,
            http_client: reqwest::Client::new(),
            registry: Arc::new(registry),
            processes: Arc::default(),
            depth: 0,
            record_runs: self.record,
        });
        let _ = run_flow(opts).await;
        let events = self.events.lock().unwrap().clone();
        events
    }
}

/// Final events of one node, one per execution.
fn runs(events: &[(String, StatusEvent)], id: &str) -> Vec<StatusEvent> {
    events
        .iter()
        .filter(|(node_id, event)| node_id == id && event.duration_ms.is_some())
        .map(|(_, event)| event.clone())
        .collect()
}

fn inputs(event: &StatusEvent) -> Value {
    Value::Object(event.inputs.clone().unwrap())
}

fn variables(name: &str, var_type: &str, default: &str) -> ExecContext {
    serde_json::from_value(json!({
        "variables": [{ "name": name, "type": var_type, "default": default }]
    }))
    .unwrap()
}

#[tokio::test]
async fn success_reports_duration_inputs_and_output() {
    let events = Run {
        context: variables("ms", "number", "30"),
        ..Default::default()
    }
    .go(
        vec![
            node("start", "start", json!({})),
            node("var", "getVariable", json!({ "varName": "ms" })),
            node("sleep", "sleep", json!({})),
        ],
        vec![
            exec("start", "exec-out", "sleep"),
            data("var", "value", "sleep", "ms"),
        ],
    )
    .await;

    let sleep = runs(&events, "sleep");
    assert_eq!(sleep.len(), 1);
    assert_eq!(sleep[0].status, "ok");
    assert!(sleep[0].duration_ms.unwrap() >= 30);
    assert_eq!(inputs(&sleep[0]), json!({ "ms": 30.0 }));
    assert!(sleep[0].output.is_some());

    // The "running" event belongs to the same execution and has no duration.
    let running = events
        .iter()
        .find(|(id, e)| id == "sleep" && e.status == "running")
        .unwrap();
    assert_eq!(running.1.run_id, sleep[0].run_id);
    assert_eq!(running.1.started_at, sleep[0].started_at);
    assert!(running.1.duration_ms.is_none());
    assert_eq!(runs(&events, "start").len(), 1);
}

#[tokio::test]
async fn failure_reports_inputs_and_error() {
    let events = Run {
        context: variables("v", "string", "actual value"),
        ..Default::default()
    }
    .go(
        vec![
            node("start", "start", json!({})),
            node("var", "getVariable", json!({ "varName": "v" })),
            node("assert", "assert", json!({ "expected": "other" })),
        ],
        vec![
            exec("start", "exec-out", "assert"),
            data("var", "value", "assert", "actual"),
        ],
    )
    .await;

    let failed = runs(&events, "assert");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].status, "error");
    assert!(!failed[0].error.as_ref().unwrap().is_empty());
    assert_eq!(inputs(&failed[0]), json!({ "actual": "actual value" }));
}

#[tokio::test]
async fn undefined_variable_counts_as_one_failed_run() {
    let events = Run::default()
        .go(
            vec![
                node("start", "start", json!({})),
                node("var", "getVariable", json!({ "varName": "missing" })),
                node("log", "log", json!({})),
            ],
            vec![
                exec("start", "exec-out", "log"),
                data("var", "value", "log", "value"),
            ],
        )
        .await;

    let var = runs(&events, "var");
    assert_eq!(var.len(), 1);
    assert_eq!(var[0].status, "error");
    assert_eq!(events.iter().filter(|(id, _)| id == "var").count(), 1);
    assert_eq!(inputs(&runs(&events, "log")[0]), json!({ "value": null }));
}

#[tokio::test]
async fn nodes_without_exec_pins_report_their_runs() {
    let context: ExecContext =
        serde_json::from_value(json!({ "envVars": { "TOKEN": "7" } })).unwrap();
    let events = Run {
        context,
        ..Default::default()
    }
    .go(
        vec![
            node("start", "start", json!({})),
            node("env", "envVar", json!({ "varKey": "TOKEN" })),
            node("convert", "convert", json!({ "targetType": "number" })),
            node("tap", "tap", json!({})),
            node("log1", "log", json!({})),
            node("log2", "log", json!({})),
        ],
        vec![
            exec("start", "exec-out", "log1"),
            exec("log1", "exec-out", "log2"),
            data("env", "value", "convert", "value"),
            data("convert", "value", "tap", "value"),
            data("tap", "value", "log1", "value"),
            data("tap", "value", "log2", "value"),
        ],
    )
    .await;

    let env = runs(&events, "env");
    assert_eq!(env.len(), 1);
    assert_eq!(env[0].output, Some(json!({ "value": "7" })));

    let convert = runs(&events, "convert");
    assert_eq!(convert.len(), 1);
    assert_eq!(convert[0].status, "ok");
    assert_eq!(inputs(&convert[0]), json!({ "value": "7" }));
    assert_eq!(convert[0].output.as_ref().unwrap().as_f64(), Some(7.0));

    // Tap sends its own event too, and the second Log reads its cached value.
    assert_eq!(runs(&events, "tap").len(), 1);
    assert!(events.iter().filter(|(id, _)| id == "tap").count() > 1);
}

async fn for_each_counts(kind: &str) {
    let items: Vec<u32> = (0..25).collect();
    // The body fails on item 3 and item 13.
    let events = Run {
        context: variables("items", "array", &serde_json::to_string(&items).unwrap()),
        ..Default::default()
    }
    .go(
        vec![
            node("start", "start", json!({})),
            node("var", "getVariable", json!({ "varName": "items" })),
            node("loop", kind, json!({})),
            node("convert", "convert", json!({ "targetType": "string" })),
            node(
                "body",
                "match",
                json!({ "cases": [{ "value": "3" }, { "value": "13" }] }),
            ),
            node("fail", "assert", json!({ "expected": "never" })),
        ],
        vec![
            exec("start", "exec-out", "loop"),
            exec("loop", "exec-body", "body"),
            exec("body", "exec-case:0", "fail"),
            exec("body", "exec-case:1", "fail"),
            data("var", "value", "loop", "array"),
            data("loop", "item", "convert", "value"),
            data("convert", "value", "body", "value"),
            data("convert", "value", "fail", "actual"),
        ],
    )
    .await;

    let body = runs(&events, "body");
    assert_eq!(body.len(), 25);
    let mut seen: Vec<u32> = body
        .iter()
        .map(|e| inputs(e)["value"].as_str().unwrap().parse().unwrap())
        .collect();
    seen.sort();
    assert_eq!(seen, items);
    let mut ids: Vec<u64> = body.iter().map(|e| e.run_id.unwrap()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 25);

    let failed = runs(&events, "fail");
    assert_eq!(failed.len(), 2);
    assert!(failed.iter().all(|e| e.status == "error"));
    // Not cached: computed for each body run and each failing assert.
    assert_eq!(runs(&events, "convert").len(), 27);

    let looped = runs(&events, "loop");
    assert_eq!(looped.len(), 1);
    assert_eq!(looped[0].output, Some(json!({ "item": 24, "index": 24 })));
}

#[tokio::test]
async fn sequential_for_each_counts_every_iteration() {
    for_each_counts("forEachSequential").await;
}

#[tokio::test]
async fn parallel_for_each_counts_every_iteration() {
    for_each_counts("forEachParallel").await;
}

#[tokio::test]
async fn recording_does_not_run_upstream_nodes_again() {
    for record in [false, true] {
        let executions = Arc::new(AtomicUsize::new(0));
        let events = Run {
            record,
            extra_nodes: vec![(
                "countingSource".into(),
                Box::new(CountingSource(executions.clone())),
            )],
            ..Default::default()
        }
        .go(
            vec![
                node("start", "start", json!({})),
                node("source", "countingSource", json!({})),
                node("convert", "convert", json!({ "targetType": "string" })),
                node("log", "log", json!({})),
            ],
            vec![
                exec("start", "exec-out", "log"),
                data("source", "value", "convert", "value"),
                data("convert", "value", "log", "value"),
            ],
        )
        .await;

        assert_eq!(executions.load(Ordering::SeqCst), 1);
        assert_eq!(runs(&events, "source").len(), usize::from(record));
    }
}

#[tokio::test]
async fn without_recording_events_are_unchanged() {
    let events = Run {
        record: false,
        ..Default::default()
    }
    .go(
        vec![
            node("start", "start", json!({})),
            node("env", "envVar", json!({ "varKey": "X" })),
            node("convert", "convert", json!({ "targetType": "string" })),
            node("log", "log", json!({})),
        ],
        vec![
            exec("start", "exec-out", "log"),
            data("env", "value", "convert", "value"),
            data("convert", "value", "log", "value"),
        ],
    )
    .await;

    let sent: Vec<_> = events
        .iter()
        .map(|(id, e)| (id.as_str(), e.status.as_str()))
        .collect();
    assert_eq!(
        sent,
        [
            ("log", "pending"),
            ("start", "ok"),
            ("log", "running"),
            ("log", "ok")
        ]
    );
    assert!(events
        .iter()
        .all(|(_, e)| e.run_id.is_none() && e.started_at.is_none() && e.inputs.is_none()));
}

/// A custom node module built by hand against the plugin ABI, so it knows
/// nothing about run info.
fn custom_node_module() -> String {
    let prefixed = |json: &str| {
        let length: String = (json.len() as u32)
            .to_le_bytes()
            .iter()
            .map(|b| format!("\\{b:02x}"))
            .collect();
        format!("{length}{}", json.replace('"', "\\22"))
    };
    let metadata = prefixed(
        r#"[{"name":"Hi","typeId":"hi","category":"Test","inputs":[{"key":"name"}],"outputs":[{"key":"text"}]}]"#,
    );
    let output = prefixed(r#"{"text":"hi"}"#);
    format!(
        r#"(module
            (memory (export "memory") 1)
            (data (i32.const 16) "{metadata}")
            (data (i32.const 1024) "{output}")
            (func (export "tf_metadata") (result i32) (i32.const 16))
            (func (export "tf_execute") (param i32 i32 i32 i32) (result i32) (i32.const 1024)))"#
    )
}

#[tokio::test]
async fn custom_node_reports_without_being_rebuilt() {
    let module = custom_node_module();
    let plugins = load_wasm_plugins_from_bytes(&[("hi.wasm", module.as_bytes())]);
    assert_eq!(plugins.len(), 1);
    let events = Run {
        context: variables("who", "string", "Ann"),
        extra_nodes: plugins
            .into_iter()
            .map(|(type_id, node, _)| (type_id.to_string(), node))
            .collect(),
        ..Default::default()
    }
    .go(
        vec![
            node("start", "start", json!({})),
            node("var", "getVariable", json!({ "varName": "who" })),
            node(
                "custom",
                "pluginNode",
                json!({ "_pluginDef": { "typeId": "hi" } }),
            ),
        ],
        vec![
            exec("start", "exec-out", "custom"),
            data("var", "value", "custom", "name"),
        ],
    )
    .await;

    let custom = runs(&events, "custom");
    assert_eq!(custom.len(), 1);
    assert_eq!(inputs(&custom[0]), json!({ "name": "Ann" }));
    assert_eq!(custom[0].output, Some(json!({ "text": "hi" })));
}

#[tokio::test]
async fn subflow_call_reports_once_and_hides_inner_runs() {
    // The inner Log shares its id with the Log in the parent flow.
    let subflow = FlowFile::parse(
        &json!({
            "name": "inner", "kind": "subflow",
            "interface": { "inputs": [], "outputs": [] },
            "nodes": [
                { "id": "in", "kind": "subflowInputs", "position": { "x": 0, "y": 0 }, "config": {} },
                { "id": "log", "kind": "log", "position": { "x": 0, "y": 0 }, "config": {} },
            ],
            "edges": [{
                "id": "e", "kind": "exec",
                "fromNode": "in", "fromPin": "exec-out", "toNode": "log", "toPin": "exec-in",
            }],
        })
        .to_string(),
    )
    .unwrap();
    let events = Run {
        extra_nodes: vec![(
            "fn:inner".into(),
            Box::new(SubflowNode {
                interface: subflow.interface.clone().unwrap(),
                flow: Arc::new(subflow),
            }),
        )],
        ..Default::default()
    }
    .go(
        vec![
            node("start", "start", json!({})),
            node(
                "call",
                "subflowCall",
                json!({ "_subflowDef": { "typeId": "fn:inner" } }),
            ),
            node("log", "log", json!({})),
        ],
        vec![
            exec("start", "exec-out", "call"),
            exec("call", "exec-out", "log"),
        ],
    )
    .await;

    assert_eq!(runs(&events, "call").len(), 1);
    let log_ok = events
        .iter()
        .filter(|(id, e)| id == "log" && e.status == "ok");
    assert_eq!(log_ok.count(), 2);
    assert_eq!(runs(&events, "log").len(), 1);
}

#[tokio::test]
async fn process_node_has_no_duration_until_it_stops() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let cancel = CancellationToken::new();
    let live = Events::default();
    let flow = tokio::spawn(
        Run {
            cancel: cancel.clone(),
            events: live.clone(),
            ..Default::default()
        }
        .go(
            vec![
                node("start", "start", json!({})),
                node("listen", "httpListen", json!({ "port": port })),
                node("reply", "sendResponse", json!({})),
            ],
            vec![
                exec("start", "exec-out", "listen"),
                exec("listen", "exec-request", "reply"),
            ],
        ),
    );

    let url = format!("http://127.0.0.1:{port}/");
    for expected in 1..=3 {
        let mut attempts = 0;
        while reqwest::get(&url).await.is_err() {
            attempts += 1;
            assert!(attempts < 100, "server did not start");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The reply can reach the client just before the node reports.
        for _ in 0..100 {
            if runs(&live.lock().unwrap(), "reply").len() == expected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(runs(&live.lock().unwrap(), "reply").len(), expected);
    }
    {
        let events = live.lock().unwrap();
        let listen = events.iter().rfind(|(id, _)| id == "listen").unwrap();
        assert_eq!(listen.1.status, "running");
        assert!(listen.1.started_at.is_some() && listen.1.duration_ms.is_none());
    }

    cancel.cancel();
    let events = flow.await.unwrap();
    let listen: HashMap<_, _> = runs(&events, "listen")
        .into_iter()
        .map(|e| (e.status.clone(), e))
        .collect();
    assert_eq!(listen["ok"].output.as_ref().unwrap()["requestsHandled"], 3);
}
