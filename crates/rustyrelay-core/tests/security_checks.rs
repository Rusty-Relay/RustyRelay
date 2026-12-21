use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use rustyrelay_core::{
    AudioBroadcaster, MAX_CONTROL_LINE_BYTES, PinRateLimiter, RelayError, StopToken,
    accept_pair_request_with_limiter, constant_time_eq, request_pair, start_browser_bridge,
    validate_device_name,
};
use rustyrelay_proto::StreamConfig;

#[test]
fn constant_time_pin_comparison() {
    assert!(constant_time_eq("482910", "482910"));
    assert!(!constant_time_eq("482910", "482911"));
    assert!(!constant_time_eq("482910", "4829"));
    assert!(!constant_time_eq("", "1"));
}

#[test]
fn rejects_invalid_device_names() {
    assert!(validate_device_name("Studio-PC").is_ok());
    assert!(validate_device_name("   ").is_err());
    assert!(validate_device_name("Bad\nName").is_err());
    assert!(validate_device_name("Bad\0Name").is_err());
    assert!(validate_device_name(&"A".repeat(65)).is_err());
}

#[test]
fn rate_limiter_locks_out_after_repeated_wrong_pins() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let cfg = StreamConfig::default_pcm16(59100);

    let server = thread::spawn(move || {
        let mut limiter = PinRateLimiter::new(2, Duration::from_secs(30));
        let r1 = accept_pair_request_with_limiter(&listener, "PC", Some("999999"), &cfg, &mut limiter);
        let r2 = accept_pair_request_with_limiter(&listener, "PC", Some("999999"), &cfg, &mut limiter);
        let r3 = accept_pair_request_with_limiter(&listener, "PC", Some("999999"), &cfg, &mut limiter);
        (r1.is_err(), r2.is_err(), r3)
    });

    assert!(matches!(
        request_pair(addr, "PEER", Some("111111".into()), 59100),
        Err(RelayError::PairRejected(_))
    ));
    assert!(matches!(
        request_pair(addr, "PEER", Some("222222".into()), 59100),
        Err(RelayError::PairRejected(_))
    ));
    // Third attempt is blocked by lockout even before sending Hello/PIN.
    assert!(TcpStream::connect(addr).is_ok());

    let (e1, e2, r3) = server.join().expect("join");
    assert!(e1 && e2);
    match r3 {
        Err(RelayError::PairRejected(msg)) => assert!(msg.contains("too many failed")),
        other => panic!("expected lockout error, got {other:?}"),
    }
}

#[test]
fn rejects_oversized_control_line() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let cfg = StreamConfig::default_pcm16(59100);

    let server = thread::spawn(move || {
        let mut limiter = PinRateLimiter::default();
        accept_pair_request_with_limiter(&listener, "PC", None, &cfg, &mut limiter)
    });

    let mut client = TcpStream::connect(addr).expect("connect");
    let mut junk = "A".repeat(MAX_CONTROL_LINE_BYTES + 256);
    junk.push('\n');
    let _ = client.write_all(junk.as_bytes());
    let _ = client.flush();

    let res = server.join().expect("join");
    assert!(matches!(res, Err(RelayError::Control(msg)) if msg.contains("max size")));
}

#[test]
fn browser_bridge_enforces_security_headers_method_and_origin() {
    let stop = StopToken::new();
    let broadcaster = AudioBroadcaster::new(48_000, 2);
    let handle = start_browser_bridge(
        "127.0.0.1:0".parse().expect("addr"),
        broadcaster,
        stop.clone(),
    )
    .expect("bridge");

    // 1. Security headers present on GET /
    let mut c1 = TcpStream::connect(handle.bind_addr).expect("connect");
    c1.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .expect("write");
    let mut r1 = String::new();
    c1.read_to_string(&mut r1).expect("read");
    assert!(r1.starts_with("HTTP/1.1 200 OK"));
    assert!(r1.contains("Content-Security-Policy:"));
    assert!(r1.contains("X-Frame-Options: DENY"));
    assert!(r1.contains("X-Content-Type-Options: nosniff"));
    assert!(r1.contains("Referrer-Policy: no-referrer"));
    assert!(r1.contains("Permissions-Policy:"));
    assert!(r1.contains("Cross-Origin-Resource-Policy: same-origin"));

    // 2. Cross-origin WebSocket upgrade blocked (CSWSH protection)
    let mut c2 = TcpStream::connect(handle.bind_addr).expect("connect");
    let host_hdr = handle.bind_addr.to_string();
    let req = format!(
        "GET /ws HTTP/1.1\r\nHost: {host_hdr}\r\nOrigin: https://evil.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    c2.write_all(req.as_bytes()).expect("write");
    let mut r2 = String::new();
    c2.read_to_string(&mut r2).expect("read");
    assert!(r2.starts_with("HTTP/1.1 403 Forbidden"));

    // 3. Non-GET method rejected
    let mut c3 = TcpStream::connect(handle.bind_addr).expect("connect");
    c3.write_all(b"POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .expect("write");
    let mut r3 = String::new();
    c3.read_to_string(&mut r3).expect("read");
    assert!(r3.starts_with("HTTP/1.1 405 Method Not Allowed"));

    stop.stop();
}
