use std::net::{SocketAddr, TcpListener};
use std::thread;

use rustyrelay_core::{
    AudioCodec, JitterBuffer, MAX_UDP_DATAGRAM, Pcm16Codec, RelayError, accept_pair_request,
    bind_udp, recv_packet, request_pair, send_packet,
};
use rustyrelay_proto::{CodecKind, LatencyPreset, Packet, StreamConfig};

#[test]
fn tcp_pair_and_udp_audio_loopback_succeeds() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind control listener");
    let ctrl_addr = listener.local_addr().expect("control addr");

    let recv_udp = bind_udp("127.0.0.1:0".parse::<SocketAddr>().expect("parse")).expect("udp");
    let recv_port = recv_udp.local_addr().expect("recv port").port();

    let cfg = StreamConfig::default_pcm16(recv_port);
    let cfg_server = cfg.clone();

    let server_handle = thread::spawn(move || {
        let (target, peer_name, session_id, _ctrl) =
            accept_pair_request(&listener, "TEST-SENDER", Some("482910"), &cfg_server)
                .expect("server pair ok");
        assert_eq!(peer_name, "TEST-RECEIVER");
        assert!(!session_id.is_empty());

        let send_udp = bind_udp("127.0.0.1:0".parse::<SocketAddr>().expect("parse")).expect("udp");
        let mut codec = Pcm16Codec::new(48_000, 2, 160).expect("codec");
        let mut wire = [0u8; MAX_UDP_DATAGRAM];
        let mut encoded = Vec::new();

        for seq in 0u32..5 {
            let phase = seq as f32 * 0.1;
            let samples: Vec<f32> = (0..320).map(|i| ((i as f32 * 0.02) + phase).sin()).collect();
            codec.encode(&samples, &mut encoded).expect("encode");
            let pkt = Packet::new(CodecKind::Pcm16, seq, seq * 160, 0, encoded.clone())
                .expect("packet");
            send_packet(&send_udp, target, &pkt, &mut wire).expect("send");
        }
    });

    let (session_id, remote_cfg, _ctrl_client) = request_pair(
        ctrl_addr,
        "TEST-RECEIVER",
        Some("482910".to_owned()),
        recv_port,
    )
    .expect("client pair ok");
    assert!(!session_id.is_empty());
    assert_eq!(remote_cfg.sample_rate, 48_000);
    assert_eq!(remote_cfg.channels, 2);

    let mut wire = [0u8; MAX_UDP_DATAGRAM];
    let mut jb = JitterBuffer::new(LatencyPreset::UltraLow, 3.33);
    let mut received = 0usize;
    for _ in 0..20 {
        if let Some((pkt, _)) = recv_packet(&recv_udp, &mut wire).expect("recv") {
            jb.push(pkt.header.seq, pkt.payload);
            received += 1;
            if received == 5 {
                break;
            }
        }
    }

    server_handle.join().expect("server thread join");
    assert_eq!(received, 5);

    let mut codec = Pcm16Codec::new(48_000, 2, 160).expect("codec");
    let mut decoded = Vec::new();
    let first = jb.pop().expect("first packet from jitter buffer");
    codec.decode(&first, &mut decoded).expect("decode");
    assert_eq!(decoded.len(), 320);
    assert_eq!(jb.stats().lost, 0);
}

#[test]
fn tcp_pair_rejects_wrong_pin() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind control listener");
    let ctrl_addr = listener.local_addr().expect("control addr");
    let cfg = StreamConfig::default_pcm16(59100);

    let server_handle = thread::spawn(move || {
        accept_pair_request(&listener, "TEST-SENDER", Some("123456"), &cfg)
    });

    let client_res = request_pair(ctrl_addr, "TEST-RECEIVER", Some("000000".to_owned()), 59100);
    assert!(matches!(client_res, Err(RelayError::PairRejected(_))));

    let server_res = server_handle.join().expect("server join");
    assert!(matches!(server_res, Err(RelayError::PairRejected(_))));
}
