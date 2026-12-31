use crate::api::{ModeFeedback, SharedState, WorkerCommand};
use crate::history::HistorySample;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_BODY_BYTES: usize = 8 * 1024;
const MAX_HISTORY_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_ACTIVE_CONNS: usize = 4;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const ACCEPT_POLL_SLEEP: Duration = Duration::from_millis(50);

struct ActiveConnGuard(Arc<AtomicUsize>);

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct BridgeServer {
    pub port: u16,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl BridgeServer {
    pub fn start(
        port: u16,
        token: String,
        shared: Arc<Mutex<SharedState>>,
        cmd_tx: Sender<WorkerCommand>,
        ctx: Option<eframe::egui::Context>,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(("0.0.0.0", port))
            .map_err(|e| format!("HTTP bridge bind 0.0.0.0:{port}: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("HTTP bridge nonblocking: {e}"))?;
        let bound_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_worker = Arc::clone(&stop);
        let active_conns = Arc::new(AtomicUsize::new(0));
        let token = Arc::new(token);

        let join = thread::Builder::new()
            .name("marsua-bridge".into())
            .spawn(move || {
                while !stop_worker.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _peer)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                            let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                            let prev = active_conns.fetch_add(1, Ordering::SeqCst);
                            if prev >= MAX_ACTIVE_CONNS {
                                active_conns.fetch_sub(1, Ordering::SeqCst);
                                write_json_response(
                                    &mut stream,
                                    503,
                                    "Service Unavailable",
                                    &json!({ "error": "too many connections" }),
                                );
                                continue;
                            }
                            let guard = ActiveConnGuard(Arc::clone(&active_conns));
                            let token_c = Arc::clone(&token);
                            let shared_c = Arc::clone(&shared);
                            let cmd_tx_c = cmd_tx.clone();
                            let ctx_c = ctx.clone();
                            let spawn_res = thread::Builder::new()
                                .name("marsua-bridge-conn".into())
                                .spawn(move || {
                                    let _guard = guard;
                                    handle_connection(
                                        &mut stream,
                                        &token_c,
                                        &shared_c,
                                        &cmd_tx_c,
                                        ctx_c.as_ref(),
                                    );
                                });
                            if spawn_res.is_err() {
                                // `guard` dropped automatically when spawn_res is Err.
                                let _ = prev;
                            }
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(ACCEPT_POLL_SLEEP);
                        }
                        Err(_) => {
                            thread::sleep(ACCEPT_POLL_SLEEP);
                        }
                    }
                }
            })
            .map_err(|e| format!("HTTP bridge thread: {e}"))?;

        Ok(Self {
            port: bound_port,
            stop,
            join: Some(join),
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for BridgeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, PartialEq, Eq)]
struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

enum ReadReqError {
    Empty,
    Unauthorized,
    BadRequest(&'static str),
    PayloadTooLarge,
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_query(qs: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), v.to_string());
        } else {
            map.insert(pair.to_string(), String::new());
        }
    }
    map
}

fn read_http_request<R: Read>(
    reader: &mut R,
    expected_token: &str,
) -> Result<HttpRequest, ReadReqError> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];

    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(ReadReqError::PayloadTooLarge);
        }
        match reader.read(&mut tmp) {
            Ok(0) => {
                return if buf.is_empty() {
                    Err(ReadReqError::Empty)
                } else {
                    Err(ReadReqError::BadRequest("incomplete headers"))
                };
            }
            Ok(n) => {
                let take = n.min(MAX_HEADER_BYTES + 4 - buf.len().min(MAX_HEADER_BYTES + 4));
                buf.extend_from_slice(&tmp[..take]);
            }
            Err(_) => {
                return if buf.is_empty() {
                    Err(ReadReqError::Empty)
                } else {
                    Err(ReadReqError::BadRequest("read error"))
                };
            }
        }
    };

    let header_text =
        std::str::from_utf8(&buf[..header_end]).map_err(|_| ReadReqError::BadRequest("utf8"))?;
    let mut lines = header_text.split("\r\n");
    let req_line = lines.next().ok_or(ReadReqError::BadRequest("empty"))?;
    let mut parts = req_line.split_whitespace();
    let method = parts
        .next()
        .ok_or(ReadReqError::BadRequest("missing method"))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or(ReadReqError::BadRequest("missing path"))?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), parse_query(q)),
        None => (target.to_string(), HashMap::new()),
    };

    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    if !check_auth_headers(&headers, expected_token) {
        return Err(ReadReqError::Unauthorized);
    }

    let max_body = if method == "POST" && path == "/history" {
        MAX_HISTORY_BODY_BYTES
    } else {
        MAX_BODY_BYTES
    };
    let content_len = match headers.get("content-length") {
        Some(v) => {
            let parsed = v
                .parse::<usize>()
                .map_err(|_| ReadReqError::BadRequest("invalid content-length"))?;
            if parsed > max_body {
                return Err(ReadReqError::PayloadTooLarge);
            }
            parsed
        }
        None => 0,
    };

    let body_start = header_end + 4;
    let mut body = Vec::with_capacity(content_len);
    if buf.len() > body_start {
        let have = buf.len() - body_start;
        let copy = have.min(content_len);
        body.extend_from_slice(&buf[body_start..body_start + copy]);
    }
    while body.len() < content_len {
        let need = content_len - body.len();
        let to_read = need.min(tmp.len());
        match reader.read(&mut tmp[..to_read]) {
            Ok(0) => return Err(ReadReqError::BadRequest("truncated body")),
            Ok(n) => body.extend_from_slice(&tmp[..n]),
            Err(_) => return Err(ReadReqError::BadRequest("body read error")),
        }
    }

    Ok(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut diff: u8 = (ab.len() ^ bb.len()) as u8;
    for i in 0..ab.len().max(bb.len()) {
        let x = ab.get(i).copied().unwrap_or(0);
        let y = bb.get(i).copied().unwrap_or(0);
        diff |= x ^ y;
    }
    diff == 0 && ab.len() == bb.len()
}

fn check_auth_headers(headers: &HashMap<String, String>, expected_token: &str) -> bool {
    let expected = expected_token.trim();
    if expected.is_empty() {
        return true;
    }
    let Some(provided) = headers.get("x-marsua-token") else {
        return false;
    };
    constant_time_eq(provided.trim(), expected)
}

fn check_auth(req: &HttpRequest, expected_token: &str) -> bool {
    check_auth_headers(&req.headers, expected_token)
}

fn write_raw_json_response(stream: &mut impl Write, status: u16, reason: &str, payload: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        payload.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(payload);
    let _ = stream.flush();
}

fn write_json_response(stream: &mut impl Write, status: u16, reason: &str, body: &Value) {
    let payload = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    write_raw_json_response(stream, status, reason, &payload);
}

#[derive(Serialize)]
struct WireSample<'a> {
    ts_millis: i64,
    soc: Option<f64>,
    capacity_wh: Option<f64>,
    temp_c: Option<f64>,
    offgrid_w: Option<f64>,
    ongrid_w: Option<f64>,
    pv_w: Option<f64>,
    mode: Option<&'a str>,
    soh: Option<f64>,
    backup_output_energy: Option<f64>,
    bat_total_output_energy: Option<f64>,
    bypass: Option<bool>,
}

#[derive(Serialize)]
struct WireHistoryResponse<'a> {
    server_ts_millis: i64,
    samples: Vec<WireSample<'a>>,
}

#[derive(Deserialize)]
struct WireHistorySampleInput {
    ts_millis: i64,
    #[serde(default)]
    soc: Option<f64>,
    #[serde(default)]
    capacity_wh: Option<f64>,
    #[serde(default)]
    temp_c: Option<f64>,
    #[serde(default)]
    offgrid_w: Option<f64>,
    #[serde(default)]
    ongrid_w: Option<f64>,
    #[serde(default)]
    pv_w: Option<f64>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    soh: Option<f64>,
    #[serde(default)]
    backup_output_energy: Option<f64>,
    #[serde(default)]
    bat_total_output_energy: Option<f64>,
    #[serde(default)]
    bypass: Option<bool>,
}

#[derive(Deserialize)]
struct WireHistoryUpload {
    samples: Vec<WireHistorySampleInput>,
}

fn finite_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

fn parse_history_upload(body: &[u8]) -> Result<Vec<HistorySample>, &'static str> {
    let upload: WireHistoryUpload = serde_json::from_slice(body).map_err(|_| "invalid json")?;
    let mut out = Vec::with_capacity(upload.samples.len());
    for item in upload.samples {
        let Some(utc) = DateTime::from_timestamp_millis(item.ts_millis) else {
            continue;
        };
        out.push(HistorySample {
            ts: utc.with_timezone(&Local),
            soc: finite_opt(item.soc),
            capacity_wh: finite_opt(item.capacity_wh),
            temp_c: finite_opt(item.temp_c),
            offgrid_w: finite_opt(item.offgrid_w),
            ongrid_w: finite_opt(item.ongrid_w),
            pv_w: finite_opt(item.pv_w),
            mode: item.mode.filter(|m| !m.is_empty()),
            soh: finite_opt(item.soh),
            backup_output_energy: finite_opt(item.backup_output_energy),
            bat_total_output_energy: finite_opt(item.bat_total_output_energy),
            bypass: item.bypass,
        });
    }
    Ok(out)
}

fn serialize_feedback(fb: &ModeFeedback) -> Value {
    match fb {
        ModeFeedback::Accepted { mode } => json!({ "kind": "accepted", "mode": mode }),
        ModeFeedback::Rejected { mode, err } => {
            json!({ "kind": "rejected", "mode": mode, "err": err })
        }
        ModeFeedback::SendFailed { err } => json!({ "kind": "send_failed", "err": err }),
        ModeFeedback::Confirmed { mode } => json!({ "kind": "confirmed", "mode": mode }),
        ModeFeedback::Unconfirmed { got, online } => {
            json!({ "kind": "unconfirmed", "got": got, "online": online })
        }
    }
}

fn build_state_payload(shared: &Arc<Mutex<SharedState>>) -> Option<Value> {
    // Clone everything under the mutex, release lock, then serialize.
    let (snap, feedback, pending_mode, poll_interval_secs, endpoint_ip, endpoint_port) = {
        let s = shared.lock().ok()?;
        (
            s.snapshot.clone(),
            s.mode_feedback.clone(),
            s.pending_mode.clone(),
            s.active_poll_interval_secs,
            s.active_ip.clone(),
            s.active_port,
        )
    };
    let server_ts_millis = Local::now().timestamp_millis();
    let device = snap.device.as_ref().map(|d| {
        json!({
            "device": d.device,
            "ver": d.ver,
            "ble_mac": d.ble_mac,
            "wifi_mac": d.wifi_mac,
            "wifi_name": d.wifi_name,
            "ip": d.ip,
        })
    });
    let mode = snap.mode.as_ref().map(|m| {
        json!({
            "mode": m.mode,
            "ongrid_power": m.ongrid_power,
            "offgrid_power": m.offgrid_power,
            "bat_soc": m.bat_soc,
            "time_num": m.time_num,
            "enable": m.enable,
            "week_set": m.week_set,
            "start_time": m.start_time,
            "end_time": m.end_time,
            "power": m.power,
        })
    });
    let bat = snap.bat.as_ref().map(|b| {
        json!({
            "soc": b.soc,
            "charg_flag": b.charg_flag,
            "dischrg_flag": b.dischrg_flag,
            "bat_temp": b.bat_temp,
            "bat_capacity": b.bat_capacity,
            "rated_capacity": b.rated_capacity,
            "bat_soh": b.bat_soh,
            "bat_total_input_energy": b.bat_total_input_energy,
            "bat_total_output_energy": b.bat_total_output_energy,
            "backup_input_energy": b.backup_input_energy,
            "backup_output_energy": b.backup_output_energy,
        })
    });
    let es = snap.es.as_ref().map(|e| {
        json!({
            "bat_soc": e.bat_soc,
            "bat_cap": e.bat_cap,
            "pv_power": e.pv_power,
            "ongrid_power": e.ongrid_power,
            "offgrid_power": e.offgrid_power,
            "total_pv_energy": e.total_pv_energy,
            "total_grid_output_energy": e.total_grid_output_energy,
            "total_grid_input_energy": e.total_grid_input_energy,
            "total_load_energy": e.total_load_energy,
        })
    });

    Some(json!({
        "server_ts_millis": server_ts_millis,
        "poll_interval_secs": poll_interval_secs,
        "endpoint_ip": endpoint_ip,
        "endpoint_port": endpoint_port,
        "pending_mode": pending_mode,
        "mode_feedback": feedback.as_ref().map(serialize_feedback),
        "snapshot": {
            "ts_millis": snap.ts.map(|t| t.timestamp_millis()),
            "last_ok_ts_millis": snap.last_ok_ts.map(|t| t.timestamp_millis()),
            "latency_ms": snap.latency_ms.map(|v| v as u64),
            "online": snap.online,
            "is_likely_bypass": snap.is_likely_bypass,
            "last_error": snap.last_error,
            "device": device,
            "mode": mode,
            "bat": bat,
            "es": es,
            "raw_json": snap.raw_json,
        }
    }))
}

fn build_history_bytes(shared: &Arc<Mutex<SharedState>>, since: Option<i64>) -> Option<Vec<u8>> {
    let items: Vec<HistorySample> = {
        let s = shared.lock().ok()?;
        match since {
            Some(ts_ms) => s
                .history
                .samples
                .iter()
                .filter(|p| p.ts.timestamp_millis() > ts_ms)
                .cloned()
                .collect(),
            None => s.history.samples.clone(),
        }
    };
    let server_ts_millis = Local::now().timestamp_millis();
    let samples: Vec<WireSample<'_>> = items
        .iter()
        .map(|s| WireSample {
            ts_millis: s.ts.timestamp_millis(),
            soc: s.soc,
            capacity_wh: s.capacity_wh,
            temp_c: s.temp_c,
            offgrid_w: s.offgrid_w,
            ongrid_w: s.ongrid_w,
            pv_w: s.pv_w,
            mode: s.mode.as_deref(),
            soh: s.soh,
            backup_output_energy: s.backup_output_energy,
            bat_total_output_energy: s.bat_total_output_energy,
            bypass: s.bypass,
        })
        .collect();
    let payload = WireHistoryResponse {
        server_ts_millis,
        samples,
    };
    serde_json::to_vec(&payload).ok()
}

fn parse_mode_command(body: &[u8]) -> Result<WorkerCommand, &'static str> {
    let val: Value = serde_json::from_slice(body).map_err(|_| "invalid json")?;
    let mode = val
        .get("mode")
        .and_then(Value::as_str)
        .ok_or("missing mode")?;
    if !matches!(mode, "UPS" | "Auto" | "AI" | "Passive") {
        return Err("invalid mode");
    }
    if mode == "Passive" {
        let power = match val.get("passive_power") {
            Some(v) if !v.is_null() => {
                let p = v.as_i64().ok_or("invalid passive_power")?;
                if !(-2500..=2500).contains(&p) {
                    return Err("passive_power out of range (-2500..=2500)");
                }
                p
            }
            _ => 0,
        };
        let cd_time = match val.get("passive_cd_time") {
            Some(v) if !v.is_null() => {
                let cd = v.as_u64().ok_or("invalid passive_cd_time")?;
                if !(30..=3600).contains(&cd) {
                    return Err("passive_cd_time out of range (30..=3600)");
                }
                cd
            }
            _ => 300,
        };
        Ok(WorkerCommand::SetMode {
            mode: mode.to_string(),
            passive_power: Some(power),
            passive_cd_time: Some(cd_time),
        })
    } else {
        Ok(WorkerCommand::SetMode {
            mode: mode.to_string(),
            passive_power: None,
            passive_cd_time: None,
        })
    }
}

fn handle_request(
    req: &HttpRequest,
    token: &str,
    shared: &Arc<Mutex<SharedState>>,
    cmd_tx: &Sender<WorkerCommand>,
    ctx: Option<&eframe::egui::Context>,
) -> (u16, &'static str, Vec<u8>) {
    let to_bytes = |v: Value| serde_json::to_vec(&v).unwrap_or_else(|_| b"{}".to_vec());
    if !check_auth(req, token) {
        return (401, "Unauthorized", to_bytes(json!({ "error": "unauthorized" })));
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/state") => match build_state_payload(shared) {
            Some(body) => (200, "OK", to_bytes(body)),
            None => (
                500,
                "Internal Server Error",
                to_bytes(json!({ "error": "lock error" })),
            ),
        },
        ("GET", "/history") => {
            let since = match req.query.get("since") {
                Some(raw) if !raw.is_empty() => match raw.parse::<i64>() {
                    Ok(v) => Some(v),
                    Err(_) => {
                        return (
                            400,
                            "Bad Request",
                            to_bytes(json!({ "error": "invalid since" })),
                        );
                    }
                },
                _ => None,
            };
            match build_history_bytes(shared, since) {
                Some(bytes) => (200, "OK", bytes),
                None => (
                    500,
                    "Internal Server Error",
                    to_bytes(json!({ "error": "lock error" })),
                ),
            }
        }
        ("POST", "/history") => match parse_history_upload(&req.body) {
            Ok(incoming) => {
                let now = Local::now();
                let added = match shared.lock() {
                    Ok(mut s) => {
                        let count = s.history.merge_samples(incoming, now);
                        if count > 0 {
                            s.snapshot_seq = s.snapshot_seq.wrapping_add(1);
                            s.push_log(format!(
                                "[{}] Bridge /history merged +{count} sample(s) from Android",
                                now.format("%H:%M:%S")
                            ));
                        }
                        count
                    }
                    Err(_) => {
                        return (
                            500,
                            "Internal Server Error",
                            to_bytes(json!({ "error": "lock error" })),
                        );
                    }
                };
                if added > 0 {
                    let _ = cmd_tx.send(WorkerCommand::RebuildBypass);
                    if let Some(c) = ctx {
                        c.request_repaint();
                    }
                }
                (
                    200,
                    "OK",
                    to_bytes(json!({
                        "ok": true,
                        "added": added,
                        "server_ts_millis": now.timestamp_millis(),
                    })),
                )
            }
            Err(msg) => (400, "Bad Request", to_bytes(json!({ "error": msg }))),
        },
        ("POST", "/refresh") => {
            let _ = cmd_tx.send(WorkerCommand::RefreshNow);
            (202, "Accepted", to_bytes(json!({ "ok": true })))
        }
        ("POST", "/mode") => match parse_mode_command(&req.body) {
            Ok(cmd) => {
                if let Ok(mut s) = shared.lock() {
                    s.begin_mode_change();
                }
                let _ = cmd_tx.send(cmd);
                if let Some(c) = ctx {
                    c.request_repaint();
                }
                (202, "Accepted", to_bytes(json!({ "ok": true })))
            }
            Err(msg) => (400, "Bad Request", to_bytes(json!({ "error": msg }))),
        },
        (_, "/state") | (_, "/history") | (_, "/refresh") | (_, "/mode") => (
            405,
            "Method Not Allowed",
            to_bytes(json!({ "error": "method not allowed" })),
        ),
        _ => (404, "Not Found", to_bytes(json!({ "error": "not found" }))),
    }
}

fn handle_connection(
    stream: &mut TcpStream,
    token: &str,
    shared: &Arc<Mutex<SharedState>>,
    cmd_tx: &Sender<WorkerCommand>,
    ctx: Option<&eframe::egui::Context>,
) {
    let req = match read_http_request(stream, token) {
        Ok(r) => r,
        Err(ReadReqError::Empty) => return,
        Err(ReadReqError::Unauthorized) => {
            write_json_response(
                stream,
                401,
                "Unauthorized",
                &json!({ "error": "unauthorized" }),
            );
            return;
        }
        Err(ReadReqError::PayloadTooLarge) => {
            write_json_response(
                stream,
                413,
                "Payload Too Large",
                &json!({ "error": "payload too large" }),
            );
            return;
        }
        Err(ReadReqError::BadRequest(msg)) => {
            write_json_response(stream, 400, "Bad Request", &json!({ "error": msg }));
            return;
        }
    };
    let (status, reason, bytes) = handle_request(&req, token, shared, cmd_tx, ctx);
    write_raw_json_response(stream, status, reason, &bytes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Snapshot;
    use crate::history::HistoryStore;
    use chrono::Duration as ChronoDuration;
    use std::io::Cursor;
    use std::sync::mpsc;

    struct ChunkedReader<'a> {
        data: &'a [u8],
        pos: usize,
        chunk: usize,
    }

    impl Read for ChunkedReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let end = (self.pos + self.chunk.min(buf.len())).min(self.data.len());
            let n = end - self.pos;
            buf[..n].copy_from_slice(&self.data[self.pos..end]);
            self.pos = end;
            Ok(n)
        }
    }

    fn make_shared() -> Arc<Mutex<SharedState>> {
        let mut st = SharedState::new(HistoryStore::new(false));
        st.active_ip = "192.168.1.100".into();
        st.active_port = 30000;
        st.active_poll_interval_secs = 60;
        st.snapshot = Snapshot {
            ts: Some(Local::now()),
            online: true,
            is_likely_bypass: true,
            latency_ms: Some(120),
            ..Default::default()
        };
        let t0 = Local::now() - ChronoDuration::minutes(5);
        st.history.push(HistorySample {
            ts: t0,
            soc: Some(99.0),
            capacity_wh: Some(5000.0),
            temp_c: Some(24.0),
            offgrid_w: Some(200.0),
            ongrid_w: Some(0.0),
            pv_w: Some(0.0),
            mode: Some("UPS".into()),
            soh: Some(99.0),
            backup_output_energy: Some(6700.0),
            bat_total_output_energy: Some(100.0),
            bypass: Some(true),
        });
        st.history.push(HistorySample {
            ts: t0 + ChronoDuration::minutes(2),
            soc: Some(100.0),
            capacity_wh: Some(5120.0),
            temp_c: Some(24.0),
            offgrid_w: Some(180.0),
            ongrid_w: Some(0.0),
            pv_w: Some(0.0),
            mode: Some("UPS".into()),
            soh: Some(99.0),
            backup_output_energy: Some(6710.0),
            bat_total_output_energy: Some(100.0),
            bypass: Some(true),
        });
        Arc::new(Mutex::new(st))
    }

    #[test]
    fn parses_fragmented_http_request_and_rejects_oversized_body() {
        let raw = b"POST /mode HTTP/1.1\r\nHost: pc\r\nX-Marsua-Token: secret\r\nContent-Length: 14\r\n\r\n{\"mode\":\"UPS\"}";
        let mut reader = ChunkedReader {
            data: raw,
            pos: 0,
            chunk: 5,
        };
        let req = read_http_request(&mut reader, "secret").ok().unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/mode");
        assert_eq!(req.headers.get("x-marsua-token").map(String::as_str), Some("secret"));
        assert_eq!(req.body, b"{\"mode\":\"UPS\"}");

        let too_big = b"POST /mode HTTP/1.1\r\nContent-Length: 99999\r\n\r\n";
        let err = read_http_request(&mut Cursor::new(too_big), "");
        assert!(matches!(err, Err(ReadReqError::PayloadTooLarge)));

        // Unauthorized large POST /history is rejected before reading/allocating the body.
        let unauth_big = b"POST /history HTTP/1.1\r\nContent-Length: 2000000\r\n\r\n";
        let err = read_http_request(&mut Cursor::new(unauth_big), "secret");
        assert!(matches!(err, Err(ReadReqError::Unauthorized)));
    }

    #[test]
    fn auth_token_enforced_when_configured() {
        let shared = make_shared();
        let (tx, _rx) = mpsc::channel();
        let raw_no_tok = b"GET /state HTTP/1.1\r\nHost: pc\r\n\r\n";
        let req_no_tok = read_http_request(&mut Cursor::new(raw_no_tok), "").ok().unwrap();
        assert_eq!(handle_request(&req_no_tok, "abc", &shared, &tx, None).0, 401);

        let raw_bad_tok = b"GET /state HTTP/1.1\r\nX-Marsua-Token: wrong\r\n\r\n";
        let req_bad_tok = read_http_request(&mut Cursor::new(raw_bad_tok), "").ok().unwrap();
        assert_eq!(handle_request(&req_bad_tok, "abc", &shared, &tx, None).0, 401);

        let raw_ok_tok = b"GET /state HTTP/1.1\r\nX-Marsua-Token: abc\r\n\r\n";
        let req_ok_tok = read_http_request(&mut Cursor::new(raw_ok_tok), "abc").ok().unwrap();
        let (code, _, bytes) = handle_request(&req_ok_tok, "abc", &shared, &tx, None);
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(code, 200);
        assert_eq!(body["endpoint_ip"], "192.168.1.100");
        assert_eq!(body["snapshot"]["is_likely_bypass"], true);
    }

    #[test]
    fn history_since_returns_only_newer_samples() {
        let shared = make_shared();
        let (tx, _rx) = mpsc::channel();
        let (ts0, ts1) = {
            let s = shared.lock().unwrap();
            (
                s.history.samples[0].ts.timestamp_millis(),
                s.history.samples[1].ts.timestamp_millis(),
            )
        };

        let raw_all = b"GET /history HTTP/1.1\r\n\r\n";
        let req_all = read_http_request(&mut Cursor::new(raw_all), "").ok().unwrap();
        let (_, _, all_bytes) = handle_request(&req_all, "", &shared, &tx, None);
        let all_body: Value = serde_json::from_slice(&all_bytes).unwrap();
        assert_eq!(all_body["samples"].as_array().unwrap().len(), 2);

        let raw_delta = format!("GET /history?since={ts0} HTTP/1.1\r\n\r\n");
        let req_delta = read_http_request(&mut Cursor::new(raw_delta.as_bytes()), "").ok().unwrap();
        let (_, _, delta_bytes) = handle_request(&req_delta, "", &shared, &tx, None);
        let delta_body: Value = serde_json::from_slice(&delta_bytes).unwrap();
        let arr = delta_body["samples"].as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["ts_millis"].as_i64(), Some(ts1));

        let raw_empty = format!("GET /history?since={ts1} HTTP/1.1\r\n\r\n");
        let req_empty = read_http_request(&mut Cursor::new(raw_empty.as_bytes()), "").ok().unwrap();
        let (_, _, empty_bytes) = handle_request(&req_empty, "", &shared, &tx, None);
        let empty_body: Value = serde_json::from_slice(&empty_bytes).unwrap();
        assert!(empty_body["samples"].as_array().unwrap().is_empty());
    }

    #[test]
    fn validates_post_mode_and_refresh_commands() {
        let shared = make_shared();
        let (tx, rx) = mpsc::channel();

        let bad_mode = b"{\"mode\":\"Manual\"}";
        assert!(parse_mode_command(bad_mode).is_err());

        let bad_power = b"{\"mode\":\"Passive\",\"passive_power\":9999}";
        assert!(parse_mode_command(bad_power).is_err());

        let bad_cd = b"{\"mode\":\"Passive\",\"passive_power\":-500,\"passive_cd_time\":10}";
        assert!(parse_mode_command(bad_cd).is_err());

        let body = b"{\"mode\":\"Passive\",\"passive_power\":-500,\"passive_cd_time\":120}";
        let raw = format!(
            "POST /mode HTTP/1.1\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            std::str::from_utf8(body).unwrap()
        );
        let req = read_http_request(&mut Cursor::new(raw.as_bytes()), "").ok().unwrap();
        let (code, _, _) = handle_request(&req, "", &shared, &tx, None);
        assert_eq!(code, 202);
        assert!(matches!(
            rx.try_recv(),
            Ok(WorkerCommand::SetMode {
                mode,
                passive_power: Some(-500),
                passive_cd_time: Some(120)
            }) if mode == "Passive"
        ));

        let raw_ref = b"POST /refresh HTTP/1.1\r\n\r\n";
        let req_ref = read_http_request(&mut Cursor::new(raw_ref), "").ok().unwrap();
        assert_eq!(handle_request(&req_ref, "", &shared, &tx, None).0, 202);
        assert!(matches!(rx.try_recv(), Ok(WorkerCommand::RefreshNow)));
    }

    #[test]
    fn post_history_merges_missing_samples_and_rebuilds_bypass() {
        let shared = make_shared();
        let (tx, rx) = mpsc::channel();
        let (ts0, seq_before) = {
            let s = shared.lock().unwrap();
            (s.history.samples[0].ts.timestamp_millis(), s.snapshot_seq)
        };
        let gap_ts = ts0 + 60_000;
        let payload = json!({
            "samples": [
                { "ts_millis": ts0, "soc": 99.0 },
                {
                    "ts_millis": gap_ts,
                    "soc": 98.0,
                    "capacity_wh": 4950.0,
                    "ongrid_w": -300.0,
                    "offgrid_w": 120.0,
                    "bypass": false
                }
            ]
        })
        .to_string();
        let raw = format!(
            "POST /history HTTP/1.1\r\nContent-Length: {}\r\n\r\n{}",
            payload.len(),
            payload
        );
        let req = read_http_request(&mut Cursor::new(raw.as_bytes()), "").ok().unwrap();
        let (code, _, bytes) = handle_request(&req, "", &shared, &tx, None);
        assert_eq!(code, 200);
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["added"].as_u64(), Some(1));
        assert!(matches!(rx.try_recv(), Ok(WorkerCommand::RebuildBypass)));

        let s = shared.lock().unwrap();
        assert_eq!(s.snapshot_seq, seq_before.wrapping_add(1));
        assert_eq!(s.history.samples.len(), 3);
        assert_eq!(s.history.samples[1].ts.timestamp_millis(), gap_ts);
        assert_eq!(s.history.samples[1].ongrid_w, Some(-300.0));
    }
}
