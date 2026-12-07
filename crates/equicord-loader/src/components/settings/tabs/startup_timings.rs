use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::components::gpui::{Div, Gpui, SharedString};

use super::plugins::intern;

// How long an unfinished trace is shown before the log is read again.
const RELOAD: Duration = Duration::from_secs(2);

// What the page shows. Phoenix writes its summary last, so a trace with one is finished.
#[derive(Clone, Copy)]
struct Report {
    summary: &'static str,
    columns: Option<[&'static str; 4]>,
    finished: bool,
    read: Instant,
}

fn outdated(finished: bool, age: Duration) -> bool {
    !finished && age >= RELOAD
}

fn report() -> Report {
    let (summary, columns, finished) = match load() {
        Ok(trace) => match trace.events.first() {
            Some(first) => (
                format!("Trace ended at {}", trace.end),
                Some(columns(&trace, first.uptime).map(intern)),
                !trace.summary.is_empty(),
            ),
            None => ("Phoenix has not recorded any startup timings.".into(), None, false),
        },
        Err(err) => (format!("Unable to read Phoenix startup timings: {err}"), None, false),
    };
    Report {
        summary: intern(summary),
        columns,
        finished,
        read: Instant::now(),
    }
}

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
        let Some(time) = fields["uptime_ms"].as_u64() else {
            return;
        };
        let name = fields["step"]
            .as_str()
            .or(fields["milestone"].as_str())
            .or(row["message"].as_str())
            .unwrap_or_default();
        self.events.push(Event {
            uptime: time,
            name: name.to_owned(),
            delta: fields["delta_ms"].as_f64(),
        });
        if let Some(end) = fields["utc"].as_str().or(row["timestamp"].as_str()) {
            self.end = end.to_owned();
        }
    }

    fn record_text(&mut self, line: &str) {
        let Some((_, message)) = line.split_once(" startup: ") else {
            return;
        };
        if let Some(summary) = message.strip_prefix("startup summary line=") {
            self.summary = summary.to_owned();
            return;
        }
        let Some((_, fields)) = message.split_once(" utc=") else {
            return;
        };
        let mut fields = fields.split_whitespace();
        let end = fields.next().unwrap_or_default();
        let Some(uptime) = fields.find_map(|field| field.strip_prefix("uptime_ms=")?.parse().ok()) else {
            return;
        };
        let name = if let Some(step) = message.strip_prefix("startup step step=") {
            step.split_once(" ms=").map(|(name, _)| name)
        } else {
            message
                .strip_prefix("startup milestone milestone=")
                .and_then(|name| name.split_whitespace().next())
        };
        let Some(name) = name else { return };
        let delta = message
            .split_whitespace()
            .find_map(|field| field.strip_prefix("delta_ms=")?.parse().ok());
        self.events.push(Event {
            uptime,
            name: name.to_owned(),
            delta,
        });
        self.end = end.to_owned();
    }
}

// Phoenix appends launches to a shared JSON-lines file. Work backwards to the
// latest session record so opening settings costs only the current launch's tail.
fn latest_launch(file: &mut (impl Read + Seek)) -> io::Result<u64> {
    const SESSIONS: [&[u8]; 2] = [
        br#""message":"session start","fields":{"pid":"#,
        b"discord_desktop::logging: session start pid=",
    ];
    let mut end = file.seek(SeekFrom::End(0))?;
    let mut block = [0; 16384];
    while end > 0 {
        let start = end.saturating_sub(block.len() as u64);
        let len = (end - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut block[..len])?;
        if let Some(pos) = SESSIONS
            .iter()
            .filter_map(|marker| {
                block[..len]
                    .windows(marker.len())
                    .rposition(|w| w == *marker)
                    .map(|pos| pos + marker.len())
            })
            .max()
        {
            return Ok(start + pos as u64);
        }
        if start == 0 {
            break;
        }
        end = start + SESSIONS.iter().map(|marker| marker.len()).max().unwrap() as u64 - 1;
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "No Phoenix startup trace in this log",
    ))
}

fn load() -> io::Result<Trace> {
    #[cfg(windows)]
    let path = {
        let local = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is unavailable"))?;
        PathBuf::from(local).join("DiscordPhoenix/logs/discord-desktop.log")
    };
    #[cfg(target_os = "linux")]
    let path = {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "The Phoenix log directory is unavailable."))?;
        config.join("discord-phoenix/logs/discord-desktop.log")
    };
    let trace = read_trace(File::open(path)?, std::process::id())?;
    crate::log(&format!(
        "startup timings: loaded {} events for the current process",
        trace.events.len()
    ));
    Ok(trace)
}

fn read_trace(mut file: impl Read + Seek, pid: u32) -> io::Result<Trace> {
    let start = latest_launch(&mut file)?;
    file.seek(SeekFrom::Start(start))?;
    let mut trace = Trace::default();
    let mut lines = BufReader::new(file).lines();
    let session = lines.next().transpose()?.unwrap_or_default();
    if session
        .split([',', '}', ' '])
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        != Some(pid)
    {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No trace for the running Phoenix process",
        ));
    }
    for line in lines {
        let line = line?;
        if line.contains(r#""target":"startup""#) {
            if let Ok(row) = serde_json::from_str(&line) {
                trace.record(&row);
            }
        } else {
            trace.record_text(&line);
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
        let delta = event
            .delta
            .or_else(|| {
                trace
                    .summary
                    .split(" | ")
                    .find_map(|field| field.strip_prefix(measured)?.strip_suffix(" ms")?.parse().ok())
            })
            .map(|ms| format!("{ms:.0}"))
            .unwrap_or_default();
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
    static REPORT: Mutex<Option<Report>> = Mutex::new(None);
    let mut shown = REPORT.lock().unwrap_or_else(|err| err.into_inner());
    if shown.is_none_or(|report| outdated(report.finished, report.read.elapsed())) {
        *shown = Some(report());
    }
    let Some(Report { summary, columns, .. }) = *shown else {
        return g.div();
    };
    drop(shown);
    let heading = g.text_block(&SharedString::new("Startup Timings"), &SharedString::new(summary));
    let Some(values) = columns else { return heading };

    let mut table = g.gap(g.flex(g.div()), 18.0);
    for (title, values) in ["Start", "Interval", "Delta", "Event"].into_iter().zip(values) {
        table = g.child(
            table,
            g.text_block(&SharedString::new(title), &SharedString::new(values)),
        );
    }
    let page = g.gap(g.flex_col(g.flex(g.div())), 12.0);
    g.child(g.child(page, heading), table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn only_an_unfinished_trace_is_read_again_and_not_before_its_wait_is_over() {
        assert!(!outdated(true, RELOAD * 100));
        assert!(!outdated(false, RELOAD - Duration::from_millis(1)));
        assert!(outdated(false, RELOAD));
    }

    const TRACE: &str = concat!(
        r#"{"message":"session start","fields":{"pid":7}}"#,
        "\n",
        r#"{"target":"startup","message":"startup milestone","fields":{"uptime_ms":1,"milestone":"old"}}"#,
        "\n",
        r#"{"message":"session start","fields":{"pid":42}}"#,
        "\n",
        r#"{"target":"startup","message":"startup step","fields":{"uptime_ms":100,"step":"core runtime","utc":"2026-11-29T00:00:00Z"}}"#,
        "\n",
        r#"{"target":"other","message":"ignored","fields":{"uptime_ms":101}}"#,
        "\n",
        r#"{"target":"startup","message":"startup milestone","fields":{"uptime_ms":225,"milestone":"fully_loaded","delta_ms":7,"utc":"2026-11-29T00:00:01Z"}}"#,
        "\n",
    );

    #[test]
    fn only_the_latest_session_is_loaded() {
        let trace = read_trace(Cursor::new(TRACE), 42).unwrap();
        assert_eq!(trace.events.len(), 2);
        assert_eq!(trace.events[0].name, "core runtime");
        assert_eq!(trace.end, "2026-11-29T00:00:01Z");
    }

    #[test]
    fn text_sessions_after_json_sessions_are_loaded() {
        let text = concat!(
            "2026-11-29T17:25:00Z  INFO main discord_desktop::logging: session start pid=50899 version=0.1.0 format=text\n",
            "2026-11-29T17:25:01Z  INFO main startup: startup step step=core runtime ms=100 mark=step utc=2026-11-29T17:25:01Z uptime_ms=100 cpu_ms=1\n",
            "2026-11-29T17:25:02Z  INFO libdiscord client{account=1}: startup: startup milestone milestone=fully_loaded delta_ms=7 utc=2026-11-29T17:25:02Z uptime_ms=225 cpu_ms=2\n",
            "2026-11-29T17:25:02Z  INFO libdiscord client{account=1}: startup: startup summary line=ready took 473 ms | ready supplemental took 2 ms\n",
            "2026-11-29T17:25:03Z  WARN main startup: first frame over the budget ms=200 utc=2026-11-29T17:25:03Z uptime_ms=300\n",
        );
        let mixed = format!("{TRACE}{text}");
        let trace = read_trace(Cursor::new(&mixed), 50899).unwrap();
        assert_eq!(trace.events.len(), 2);
        assert_eq!(trace.events[0].name, "core runtime");
        assert_eq!(trace.events[1].name, "fully_loaded");
        assert_eq!(trace.events[1].delta, Some(7.0));
        assert_eq!(trace.end, "2026-11-29T17:25:02Z");
        assert_eq!(trace.summary, "ready took 473 ms | ready supplemental took 2 ms");
        assert_eq!(columns(&trace, 100)[0], "0.000s\n0.125s\n");
        assert!(read_trace(Cursor::new(&mixed), 42).is_err());
        let json_after_text = format!("{text}{TRACE}");
        assert_eq!(read_trace(Cursor::new(json_after_text), 42).unwrap().events.len(), 2);
        let mut boundary = mixed.clone();
        let marker = boundary.rfind("discord_desktop::logging: session start pid=").unwrap();
        boundary.push_str(&"\n".repeat(marker + 16384 + 10 - boundary.len()));
        assert_eq!(read_trace(Cursor::new(boundary), 50899).unwrap().events.len(), 2);
    }

    #[test]
    fn a_different_process_is_rejected() {
        assert_eq!(
            read_trace(Cursor::new(TRACE), 7).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn session_markers_can_cross_the_read_block_boundary() {
        let mut text = TRACE.to_owned();
        let marker = text.rfind(r#""message":"session start""#).unwrap();
        text.push_str(&"\n".repeat(marker + 16384 + 10 - text.len()));
        let trace = read_trace(Cursor::new(text), 42).unwrap();
        assert_eq!(trace.events.len(), 2);
        assert_eq!(trace.events[1].name, "fully_loaded");
    }

    #[test]
    fn timing_columns_keep_the_windows_units_and_labels() {
        let trace = read_trace(Cursor::new(TRACE), 42).unwrap();
        let values = columns(&trace, trace.events[0].uptime);
        assert_eq!(values[0], "0.000s\n0.125s\n");
        assert_eq!(values[1], "0.000s\n0.125s\n");
        assert_eq!(values[2], "-\n7\n");
        assert_eq!(values[3], "core runtime\nFully loaded\n");
    }

    #[test]
    fn an_empty_log_has_no_startup_trace() {
        assert_eq!(
            read_trace(Cursor::new(""), 42).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    #[ignore = "Requires EQUICORD_PHOENIX_LOG and EQUICORD_PHOENIX_PID for a local Phoenix session."]
    fn local_phoenix_startup_trace_is_readable() {
        let path = std::env::var_os("EQUICORD_PHOENIX_LOG").expect("Set EQUICORD_PHOENIX_LOG.");
        let pid = std::env::var("EQUICORD_PHOENIX_PID")
            .expect("Set EQUICORD_PHOENIX_PID.")
            .parse()
            .unwrap();
        let trace = read_trace(File::open(path).unwrap(), pid).unwrap();
        assert!(!trace.events.is_empty());
        assert!(trace.events.iter().any(|event| event.name == "fully_loaded"));
    }
}
