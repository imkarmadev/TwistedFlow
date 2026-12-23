//! Records one node execution: when it started, how long it took and which
//! input values it read. Feeds the optional run fields of `StatusEvent`.

use crate::node::StatusEvent;
use serde_json::{Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(1);

/// Handle to one execution. Does nothing when recording is off, so callers
/// never need to check. Clones share the same execution.
#[derive(Clone)]
pub struct RunRecorder(Option<Arc<Execution>>);

struct Execution {
    run_id: u64,
    started_at: u64,
    started: Instant,
    inputs: Mutex<Map<String, Value>>,
}

impl RunRecorder {
    /// Start timing a new execution.
    pub fn start(enabled: bool) -> Self {
        Self(enabled.then(|| {
            Arc::new(Execution {
                run_id: NEXT_RUN_ID.fetch_add(1, Ordering::Relaxed),
                started_at: unix_millis(),
                started: Instant::now(),
                inputs: Mutex::new(Map::new()),
            })
        }))
    }

    pub fn is_enabled(&self) -> bool {
        self.0.is_some()
    }

    /// Note a value the node just read. Takes the already resolved value, so
    /// recording never makes an upstream node run again.
    pub(crate) fn record_input(&self, handle: &str, value: Option<&Value>) {
        if let Some(execution) = &self.0 {
            let pin = handle.strip_prefix("in:").unwrap_or(handle);
            execution
                .inputs
                .lock()
                .unwrap()
                .insert(pin.to_string(), value.cloned().unwrap_or(Value::Null));
        }
    }

    /// Mark an event as belonging to this execution, which is still going.
    pub fn started(&self, mut event: StatusEvent) -> StatusEvent {
        if let Some(execution) = &self.0 {
            event.run_id = Some(execution.run_id);
            event.started_at = Some(execution.started_at);
        }
        event
    }

    /// Mark an event as the final one of this execution. Use it once.
    pub fn finished(&self, event: StatusEvent) -> StatusEvent {
        let mut event = self.started(event);
        if let Some(execution) = &self.0 {
            event.duration_ms = Some(execution.started.elapsed().as_millis() as u64);
            event.inputs = Some(std::mem::take(&mut *execution.inputs.lock().unwrap()));
        }
        event
    }
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
