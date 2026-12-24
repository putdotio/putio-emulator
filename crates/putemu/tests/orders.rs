mod common;

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Instant;

use common::{DEADLINE, Putemu, rest, status};
use serde_json::{Value, json};
use tear_pbt::prelude::*;

const SET: &str = "files.start-from.set";

/// What a client or a test can do next. All writes set the same position.
#[derive(Clone, Copy, Debug, PartialEq, Arbitrary)]
enum Step {
    #[arbitrary(weight = 3)]
    Write,
    /// Sends a write without its body.
    BeginWrite,
    /// Sends the body of the oldest write that began.
    EndWrite,
    /// The client of the oldest write goes away: one that is held, or one that began.
    Leave,
    OpenStalledVideo,
    #[arbitrary(weight = 2)]
    Hold,
    FailOnce,
    Release,
    ClearFaults,
    #[arbitrary(weight = 2)]
    Reset,
}

/// A world with its open connections, and what the replies so far say about it.
struct Trial {
    world: Putemu,
    fault: Option<Step>,
    begun: VecDeque<(TcpStream, String)>,
    held: Vec<(TcpStream, u64)>,
    videos: Vec<TcpStream>,
    writes: u64,
    /// The last write that landed. Released writes land in any order.
    positions: Vec<u64>,
    requests: usize,
}

impl Trial {
    fn new(world: Putemu) -> Self {
        Self {
            world,
            fault: None,
            begun: VecDeque::new(),
            held: Vec::new(),
            videos: Vec::new(),
            writes: 0,
            positions: vec![0],
            requests: 0,
        }
    }

    fn step(&mut self, step: Step) {
        match step {
            Step::Write => {
                self.begin_write();
                let last = self.begun.pop_back().unwrap();
                self.end_write(last);
            }
            Step::BeginWrite => self.begin_write(),
            Step::EndWrite => {
                if let Some(first) = self.begun.pop_front() {
                    self.end_write(first);
                }
            }
            Step::Leave => {
                if self.held.is_empty() && self.begun.pop_front().is_none() {
                    return;
                }
                if !self.held.is_empty() {
                    self.held.remove(0);
                }
                self.requests += 1;
                self.wait_for_log();
            }
            Step::OpenStalledVideo => {
                let stall = json!({ "stall_after": 1000 });
                let operation = "media.content";
                let fault = json!({ "operation": operation, "effect": stall, "times": 1 });
                self.world.fault(&fault);
                let mut video = self.world.open_video();
                video.read_exact(&mut [0; 1000]).unwrap();
                self.videos.push(video);
                self.requests += 1;
            }
            Step::Hold => {
                self.world
                    .fault(&json!({ "operation": SET, "effect": "hold" }));
                self.fault = Some(step);
            }
            Step::FailOnce => {
                let error = json!({ "status": 503 });
                self.world
                    .fault(&json!({ "operation": SET, "effect": error, "times": 1 }));
                self.fault = Some(step);
            }
            Step::Release => {
                let released = self.control("fault/release", &json!({ "operation": SET }));
                assert_eq!(released["released"], self.held.len());
                self.expect_held_writes_to_land();
            }
            Step::ClearFaults => {
                self.control("fault/clear", &Value::Null);
                self.fault = None;
                self.expect_held_writes_to_land();
            }
            Step::Reset => {
                self.check();
                self.reset();
            }
        }
    }

    fn control(&self, name: &str, body: &Value) -> Value {
        let (status, reply) = self.world.control("POST", name, body);
        assert_eq!(status, 200, "{reply}");
        reply
    }

    fn begin_write(&mut self) {
        self.writes += 1;
        let body = json!({ "time": self.writes }).to_string();
        self.begun
            .push_back((self.world.begin_write(body.len()), body));
    }

    fn end_write(&mut self, (mut stream, body): (TcpStream, String)) {
        stream.write_all(body.as_bytes()).unwrap();
        let written = serde_json::from_str::<Value>(&body).unwrap()["time"]
            .as_u64()
            .unwrap();
        if self.fault == Some(Step::Hold) {
            self.held.push((stream, written));
            self.wait_for_held();
            return;
        }
        self.requests += 1;
        if self.fault.take() == Some(Step::FailOnce) {
            assert_eq!(status(stream), 503);
        } else {
            assert_eq!(status(stream), 200);
            self.positions = vec![written];
        }
    }

    /// `putemu` hears a moment later that a client left.
    fn wait_for_log(&self) {
        let start = Instant::now();
        loop {
            let log = self.world.control("GET", "log", &Value::Null).1;
            if log["requests"].as_array().unwrap().len() == self.requests {
                return;
            }
            assert!(start.elapsed() < DEADLINE, "{log}");
        }
    }

    fn wait_for_held(&self) {
        let start = Instant::now();
        loop {
            let faults = self.world.control("GET", "fault", &Value::Null).1;
            let waiting: u64 = faults["faults"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|fault| fault["waiting"].as_u64())
                .sum();
            if waiting == self.held.len() as u64 {
                return;
            }
            assert!(start.elapsed() < DEADLINE, "{faults}");
        }
    }

    fn expect_held_writes_to_land(&mut self) {
        if !self.held.is_empty() {
            self.positions.clear();
        }
        for (stream, written) in self.held.drain(..) {
            assert_eq!(status(stream), 200, "released");
            self.positions.push(written);
            self.requests += 1;
        }
    }

    fn reset(&mut self) {
        self.control("reset", &Value::Null);
        for (stream, _) in self.begun.drain(..) {
            assert_eq!(status(stream), 503, "a write that began before the reset");
        }
        for (stream, _) in self.held.drain(..) {
            assert_eq!(status(stream), 503, "a write held before the reset");
        }
        for video in self.videos.drain(..) {
            assert_eq!(rest(video), b"", "a stalled video ends");
        }
        self.fault = None;
        self.positions = vec![0];
        self.requests = 0;
    }

    fn position(&self) -> u64 {
        let path = "/v2/files/1001/start-from";
        let token = &self.world.token;
        let (_, reply) = self.world.get(&format!("{path}?oauth_token={token}"));
        reply["start_from"].as_u64().unwrap()
    }

    fn check(&mut self) {
        let position = self.position();
        self.requests += 1;
        assert!(self.positions.contains(&position), "position {position}");
        let log = self.world.control("GET", "log", &Value::Null).1;
        assert_eq!(log["requests"].as_array().unwrap().len(), self.requests);
    }
}

#[tear_pbt::test]
fn any_order_of_events_ends_in_a_new_world() {
    let new = Putemu::start(&[]).view();
    property(gens::vec(Step::arbitrary(), 1..=12), move |cx, steps| {
        let mut trial = Trial::new(Putemu::start(&[]));
        for step in steps.into_iter().chain([Step::Reset]) {
            if step == Step::Reset {
                for (name, count) in [
                    ("began", trial.begun.len()),
                    ("held", trial.held.len()),
                    ("video", trial.videos.len()),
                ] {
                    if count > 0 {
                        cx.collect(name);
                    }
                }
            }
            trial.step(step);
        }
        assert_eq!(trial.world.view(), new);
    })
    .cover("began", 10.0)
    .cover("held", 3.0)
    .cover("video", 10.0)
    .check();
}
