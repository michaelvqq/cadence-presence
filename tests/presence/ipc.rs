use super::*;
use cadence_presence::presence::discord::DiscordTransport;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    sync::mpsc,
    thread,
    time::Instant,
};

#[path = "../fixtures/resources.rs"]
mod resources;

#[test]
#[ignore = "explicit sustained headless IPC lifecycle run"]
fn sustained_ipc_connect_disconnect_and_error_resources() {
    let before = resources::resources();
    let mut success = 0;
    let mut handshake_errors = 0;
    let mut command_errors = 0;
    for index in 0..300 {
        let mode = index % 3;
        let dir = tempfile::Builder::new().prefix("ipc").tempdir().unwrap();
        let path = dir.path().join("peer");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let task = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "fake peer accept timed out");
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("fake peer accept: {error}"),
                }
            };
            // macOS accepted sockets inherit the listener's nonblocking flag.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            if mode == 1 {
                receive(&mut stream);
                send(&mut stream, 1, json!({"evt":"ERROR"}));
                return;
            }
            ready(&mut stream);
            let (_, request) = receive(&mut stream);
            if mode == 2 {
                send(
                    &mut stream,
                    1,
                    json!({"evt":"ERROR","nonce":request["nonce"]}),
                );
            } else {
                ack(&mut stream, &request);
                let (_, clear) = receive(&mut stream);
                ack(&mut stream, &clear);
            }
        });
        let mut transport =
            DiscordTransport::with_socket_path("123456789", &path, Duration::from_secs(1)).unwrap();
        if mode == 1 {
            assert!(transport.connect().is_err());
            handshake_errors += 1;
        } else {
            transport.connect().unwrap();
            let result = transport.set(&project(&playing(), 1000));
            if mode == 2 {
                assert!(result.is_err());
                assert!(transport.clear().is_err(), "error must drop the channel");
                command_errors += 1;
            } else {
                result.unwrap();
                transport.clear().unwrap();
                success += 1;
            }
        }
        transport.disconnect();
        drop(transport);
        task.join().unwrap();
    }
    let after = resources::assert_plateau(before);
    println!("ipc_cycles=300 success={success} handshake_errors={handshake_errors} command_errors={command_errors} resources_before={before:?} resources_after={after:?}");
    assert_eq!((success, handshake_errors, command_errors), (100, 100, 100));
    assert_eq!(before, after);
}

fn receive(stream: &mut UnixStream) -> (u32, Value) {
    let mut header = [0; 8];
    stream.read_exact(&mut header).unwrap();
    let opcode = u32::from_le_bytes(header[..4].try_into().unwrap());
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    assert!(len < 65536);
    let mut data = vec![0; len];
    stream.read_exact(&mut data).unwrap();
    (opcode, serde_json::from_slice(&data).unwrap())
}

fn send(stream: &mut UnixStream, opcode: u32, value: Value) {
    let data = serde_json::to_vec(&value).unwrap();
    stream.write_all(&opcode.to_le_bytes()).unwrap();
    stream
        .write_all(&(data.len() as u32).to_le_bytes())
        .unwrap();
    stream.write_all(&data).unwrap();
}

fn ready(stream: &mut UnixStream) {
    assert_eq!(
        receive(stream),
        (0, json!({"v":1, "client_id":"123456789"}))
    );
    send(
        stream,
        1,
        json!({"cmd":"DISPATCH", "evt":"READY", "data":{}}),
    );
}

fn ack(stream: &mut UnixStream, request: &Value) {
    send(
        stream,
        1,
        json!({"cmd":"SET_ACTIVITY", "nonce":request["nonce"], "data":{}}),
    );
}

fn peer(
    run: impl FnOnce(UnixStream) + Send + 'static,
) -> (tempfile::TempDir, DiscordTransport, thread::JoinHandle<()>) {
    // Short, isolated socket path; never use Discord's discovery directories.
    let dir = tempfile::Builder::new().prefix("ipc").tempdir().unwrap();
    let path = dir.path().join("peer");
    let listener = UnixListener::bind(&path).unwrap();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(at(2))).unwrap();
        stream.set_write_timeout(Some(at(2))).unwrap();
        run(stream);
    });
    let transport =
        DiscordTransport::with_socket_path("123456789", path, Duration::from_millis(100)).unwrap();
    (dir, transport, handle)
}

#[test]
fn ipc_serializes_listening_payload_and_clear_with_acknowledgments() {
    let (_dir, mut transport, handle) = peer(|mut stream| {
        ready(&mut stream);
        let (op, request) = receive(&mut stream);
        assert_eq!(op, 1);
        assert_eq!(request["cmd"], "SET_ACTIVITY");
        assert_eq!(request["args"]["pid"], std::process::id());
        assert_eq!(
            request["args"]["activity"],
            json!({
                "type":2, "status_display_type":2, "details":"Track — Artist", "state":"Album",
                "timestamps":{"start":970,"end":1150}
            })
        );
        assert!(request["nonce"].is_string());
        // Unrelated events/replies and ping must not satisfy this request.
        send(
            &mut stream,
            1,
            json!({"cmd":"SET_ACTIVITY","nonce":"other","data":{}}),
        );
        send(&mut stream, 3, json!({"ping":1}));
        assert_eq!(receive(&mut stream), (4, json!({"ping":1})));
        ack(&mut stream, &request);
        let (_, clear) = receive(&mut stream);
        assert_ne!(request["nonce"], clear["nonce"]);
        assert_eq!(clear["args"]["activity"], Value::Null);
        ack(&mut stream, &clear);
    });
    transport.connect().unwrap();
    transport.set(&project(&playing(), 1000)).unwrap();
    transport.clear().unwrap();
    transport.disconnect();
    handle.join().unwrap();
}

#[test]
fn ipc_artwork_is_sent_as_external_asset() {
    let (_dir, mut transport, handle) = peer(|mut stream| {
        ready(&mut stream);
        let (_, request) = receive(&mut stream);
        assert_eq!(
            request["args"]["activity"]["assets"],
            json!({
                "large_image":"https://is1-ssl.mzstatic.com/image/thumb/a/600x600bb.jpg"
            })
        );
        ack(&mut stream, &request);
        let (_, clear) = receive(&mut stream);
        ack(&mut stream, &clear);
    });
    transport.connect().unwrap();
    transport
        .set(&project_with_artwork(
            &playing(),
            1000,
            Some("https://is1-ssl.mzstatic.com/image/thumb/a/600x600bb.jpg".into()),
        ))
        .unwrap();
    transport.clear().unwrap();
    transport.disconnect();
    handle.join().unwrap();
}

#[test]
fn ipc_rejects_insecure_or_oversized_artwork_urls() {
    for url in [
        "http://example.invalid/cover.jpg".to_string(),
        format!("https://example.invalid/{}", "a".repeat(300)),
    ] {
        let (_dir, mut transport, handle) = peer(|mut stream| {
            ready(&mut stream);
            let (_, request) = receive(&mut stream);
            assert_eq!(
                request["args"]["activity"],
                json!({"type":2,"status_display_type":2,"details":"Track — Artist","state":"Album",
                    "timestamps":{"start":970,"end":1150}})
            );
            ack(&mut stream, &request);
            let (_, clear) = receive(&mut stream);
            ack(&mut stream, &clear);
        });
        transport.connect().unwrap();
        transport
            .set(&project_with_artwork(&playing(), 1000, Some(url)))
            .unwrap();
        transport.clear().unwrap();
        transport.disconnect();
        handle.join().unwrap();
    }
}

#[test]
fn ipc_omits_empty_optional_fields_and_defensively_clamps_direct_activities() {
    let (_dir, mut transport, handle) = peer(|mut stream| {
        ready(&mut stream);
        let (_, request) = receive(&mut stream);
        assert_eq!(
            request["args"]["activity"],
            json!({"type":2,"status_display_type":2,"details":"é".repeat(64)})
        );
        ack(&mut stream, &request);
    });
    transport.connect().unwrap();
    transport
        .set(&Activity {
            title: "é".repeat(100),
            artist: String::new(),
            album: String::new(),
            artwork_url: None,
            timestamps: None,
        })
        .unwrap();
    handle.join().unwrap();
}

#[test]
fn ipc_rejects_invalid_ids_and_zero_timeout_without_connecting() {
    for id in ["", "0", "abc", " 123", "18446744073709551616"] {
        assert!(DiscordTransport::new(id).is_err());
    }
    assert!(DiscordTransport::with_socket_path("123", "/unused", Duration::ZERO).is_err());
}

#[test]
fn ipc_rejects_handshake_errors_and_invalid_ready() {
    for (opcode, response) in [
        (2, json!({"code":4000,"message":"rejected"})),
        (1, json!({"evt":"ERROR","data":{"code":4000}})),
        (1, json!({"cmd":"DISPATCH","evt":"NOT_READY"})),
    ] {
        let (_dir, mut transport, handle) = peer(move |mut stream| {
            receive(&mut stream);
            send(&mut stream, opcode, response);
        });
        assert!(transport.connect().is_err());
        assert!(transport.clear().is_err());
        handle.join().unwrap();
    }
}

#[test]
fn ipc_reports_rejected_set_and_drops_failed_connection() {
    let (_dir, mut transport, handle) = peer(|mut stream| {
        ready(&mut stream);
        let (_, request) = receive(&mut stream);
        send(
            &mut stream,
            1,
            json!({
                "cmd":"SET_ACTIVITY","nonce":request["nonce"],"evt":"ERROR",
                "data":{"code":4000,"message":"invalid activity"}
            }),
        );
    });
    transport.connect().unwrap();
    assert!(transport.set(&project(&playing(), 1000)).is_err());
    assert!(transport.clear().is_err());
    handle.join().unwrap();
}

#[test]
fn ipc_bounds_silent_handshake_and_command_waits() {
    for handshake in [true, false] {
        let (release, wait) = mpsc::channel::<()>();
        let (_dir, mut transport, handle) = peer(move |mut stream| {
            if handshake {
                receive(&mut stream);
            } else {
                ready(&mut stream);
                receive(&mut stream);
            }
            let _ = wait.recv_timeout(at(2));
        });
        if !handshake {
            transport.connect().unwrap();
        }
        let start = Instant::now();
        let result = if handshake {
            transport.connect()
        } else {
            transport.clear()
        };
        assert!(result.is_err());
        assert!(
            start.elapsed() < at(1),
            "operation exceeded bounded deadline"
        );
        release.send(()).unwrap();
        handle.join().unwrap();
    }
}

#[test]
fn ipc_rejects_oversized_malformed_and_truncated_frames() {
    for mode in ["oversized", "malformed", "truncated", "opcode"] {
        let (_dir, mut transport, handle) = peer(move |mut stream| {
            receive(&mut stream);
            if mode == "opcode" {
                send(&mut stream, 99, json!({}));
            } else {
                stream.write_all(&1_u32.to_le_bytes()).unwrap();
                let size = if mode == "oversized" { 65537_u32 } else { 10 };
                stream.write_all(&size.to_le_bytes()).unwrap();
                if mode == "malformed" {
                    stream.write_all(b"not json!!").unwrap();
                }
            }
        });
        assert!(transport.connect().is_err(), "{mode}");
        handle.join().unwrap();
    }
}

#[test]
fn ipc_missing_explicit_socket_fails_without_falling_back_to_discovery() {
    let dir = tempfile::tempdir().unwrap();
    let mut transport = DiscordTransport::with_socket_path(
        "123",
        dir.path().join("absent"),
        Duration::from_millis(100),
    )
    .unwrap();
    let start = Instant::now();
    assert!(transport.connect().is_err());
    assert!(start.elapsed() < at(1));
}

#[test]
fn ipc_controller_recovers_from_peer_restart_with_latest_track_then_clears() {
    let dir = tempfile::Builder::new().prefix("ipc").tempdir().unwrap();
    let path = dir.path().join("peer");
    let listener = UnixListener::bind(&path).unwrap();
    let handle = thread::spawn(move || {
        let (mut first, _) = listener.accept().unwrap();
        first.set_read_timeout(Some(at(2))).unwrap();
        ready(&mut first);
        let (_, request) = receive(&mut first);
        assert_eq!(request["args"]["activity"]["details"], "Track — Artist");
        ack(&mut first, &request);
        drop(first);
        let (mut next, _) = listener.accept().unwrap();
        next.set_read_timeout(Some(at(2))).unwrap();
        ready(&mut next);
        let (_, request) = receive(&mut next);
        assert_eq!(request["args"]["activity"]["details"], "Latest — Artist");
        ack(&mut next, &request);
        let (_, clear) = receive(&mut next);
        assert!(clear["args"]["activity"].is_null());
        ack(&mut next, &clear);
    });
    let transport = DiscordTransport::with_socket_path("123456789", path, at(1)).unwrap();
    let mut controller = PresenceController::new(transport);
    let mut desired = project(&playing(), 1000);
    controller.tick(Some(desired.clone()), at(0)).unwrap();
    // The peer closes before the refresh can complete, even if its close races
    // the first write. No missing command acknowledgment may count as success.
    assert!(controller.tick(Some(desired.clone()), at(15)).is_err());
    desired.title = "Latest".into();
    controller.tick(Some(desired), at(16)).unwrap();
    controller.shutdown();
    handle.join().unwrap();
}
