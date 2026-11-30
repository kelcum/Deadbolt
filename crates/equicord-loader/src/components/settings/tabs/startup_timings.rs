use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::Value;

use crate::components::gpui::{Div, Gpui, SharedString};

#[derive(Default)]
struct Trace {
    events: Vec<Event>,
    summary: String,
    end: String,
}

struct Event {
    uptime: u64,
    name: String,
    delta: Option<f64>,
}

impl Trace {
    fn record(&mut self, row: &Value) {
        if row["target"] != "startup" {
            return;
        }
        let fields = &row["fields"];
        if row["message"] == "startup summary" {
            self.summary = fields["line"].as_str().unwrap_or_default().to_owned();
        }
        let Some(time) = fields["uptime_ms"].as_u64() else { return };
        let name = fields["step"].as_str().or(fields["milestone"].as_str())
            .or(row["message"].as_str()).unwrap_or_default();
        self.events.push(Event { uptime: time, name: name.to_owned(), delta: fields["delta_ms"].as_f64() });
        if let Some(end) = fields["utc"].as_str().or(row["timestamp"].as_str()) {
            self.end = end.to_owned();
        }
    }
}

// Phoenix appends launches to a shared JSON-lines file. Work backwards to the
// latest session record so opening settings costs only the current launch's tail.
fn latest_launch(file: &mut File) -> io::Result<u64> {
    const SESSION: &[u8] = br#""message":"session start","fields":{"pid":"#;
    let mut end = file.seek(SeekFrom::End(0))?;
    let mut block = [0; 16384];
    while end > 0 {
        let start = end.saturating_sub(block.len() as u64);
        let len = (end - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut block[..len])?;
        if let Some(pos) = block[..len].windows(SESSION.len()).rposition(|w| w == SESSION) {
            return Ok(start + pos as u64 + SESSION.len() as u64);
        }
        if start == 0 { break }
        end = start + SESSION.len() as u64 - 1;
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "No Phoenix startup trace in this log"))
}

fn load() -> io::Result<Trace> {
    let local = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is unavailable"))?;
    let mut file = File::open(PathBuf::from(local).join("DiscordPhoenix/logs/discord-desktop.log"))?;
    let start = latest_launch(&mut file)?;
    file.seek(SeekFrom::Start(start))?;
    let mut trace = Trace::default();
    let mut lines = BufReader::new(file).lines();
    let session = lines.next().transpose()?.unwrap_or_default();
    if session.split([',', '}']).next().and_then(|pid| pid.parse::<u32>().ok()) != Some(std::process::id()) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "No trace for the running Phoenix process"));
    }
    for line in lines {
        let line = line?;
        if line.contains(r#""target":"startup""#) {
            if let Ok(row) = serde_json::from_str(&line) {
                trace.record(&row);
            }
        }
    }
    Ok(trace)
}

fn columns(trace: &Trace, first: u64) -> [String; 4] {
    let mut columns = std::array::from_fn(|_| String::new());
    let mut last = first;
    for event in &trace.events {
        let measured = match event.name.as_str() {
            "store_hydrated" => "store hydrate took ",
            "ready" => "ready took ",
            "ready_supplemental" => "ready supplemental took ",
            _ => "",
        };
        let delta = event.delta.or_else(|| {
            trace.summary.split(" | ").find_map(|field| {
                field.strip_prefix(measured)?.strip_suffix(" ms")?.parse().ok()
            })
        }).map(|ms| format!("{ms:.0}")).unwrap_or_default();
        let name = match event.name.as_str() {
            "gateway_connect" => "Gateway connect",
            "identify" => "Gateway IDENTIFY",
            "gateway_hello" => "Gateway HELLO",
            "ready" => "Gateway READY",
            "ready_supplemental" => "Gateway READY Supplemental",
            "fully_loaded" => "Fully loaded",
            _ => &event.name,
        };
        let start = event.uptime.saturating_sub(first) as f64 / 1000.0;
        let interval = event.uptime.saturating_sub(last) as f64 / 1000.0;
        let _ = writeln!(columns[0], "{start:.3}s");
        let _ = writeln!(columns[1], "{interval:.3}s");
        let _ = writeln!(columns[2], "{}", if delta.is_empty() { "-" } else { &delta });
        let _ = writeln!(columns[3], "{name}");
        last = event.uptime;
    }
    columns
}

pub fn render(g: &Gpui) -> Div {
    // The native elements borrow their text.
    static REPORT: OnceLock<(String, Option<[String; 4]>)> = OnceLock::new();
    let (summary, values) = REPORT.get_or_init(|| match load() {
        Ok(trace) => match trace.events.first() {
            Some(first) => (
                format!("Trace ended at {}", trace.end),
                Some(columns(&trace, first.uptime)),
            ),
            None => ("Phoenix has not recorded any startup timings.".into(), None),
        },
        Err(err) => (format!("Unable to read Phoenix startup timings: {err}"), None),
    });
    let heading = g.text_block(&SharedString::new("Startup Timings"), &SharedString::new(summary));
    let Some(values) = values else { return heading };

    let mut table = g.gap(g.flex(g.div()), 18.0);
    for (title, values) in ["Start", "Interval", "Delta", "Event"].into_iter().zip(values) {
        table = g.child(table, g.text_block(&SharedString::new(title), &SharedString::new(values)));
    }
    let page = g.gap(g.flex_col(g.flex(g.div())), 12.0);
    g.child(g.child(page, heading), table)
}
