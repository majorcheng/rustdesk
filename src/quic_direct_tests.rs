use std::{sync::Arc, time::Duration};

use hbb_common::{
    bytes::BytesMut,
    tokio::{self, io::AsyncWriteExt, net::TcpListener, net::UdpSocket},
};

use super::{
    accept_from_punched_udp, accept_incoming, connect_addr_unregistered, connect_from_punched_udp,
    connect_target_or_tcp, listen_addr,
};

#[tokio::test]
async fn direct_quic_handshake_fingerprint_bulk_and_datagram_roundtrip() {
    let ep = listen_addr("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = ep.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let incoming = ep.accept().await.expect("incoming connection");
        let (mut stream, _remote, media) =
            accept_incoming(incoming, Some(ep), Duration::from_secs(5))
                .await
                .unwrap();
        let server_fp = media
            .transport()
            .cert_fingerprint(true)
            .expect("server cert fp")
            .to_owned();
        let msg = stream.next().await.unwrap().unwrap();
        assert_eq!(&msg[..], b"hello-primary");
        stream.send_raw(b"ack-primary".to_vec()).await.unwrap();

        let mut bulk = media.transport().open_connection().await.unwrap();
        let bulk_msg = bulk.next().await.unwrap().unwrap();
        assert_eq!(&bulk_msg[..], b"hello-bulk");
        bulk.send_raw(b"ack-bulk".to_vec()).await.unwrap();
        drop(bulk);

        let after_bulk = stream.next().await.unwrap().unwrap();
        assert_eq!(&after_bulk[..], b"still-alive");

        for _ in 0..40 {
            if media.mtu().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(media.mtu().is_some(), "datagram probe should negotiate mtu");
        media.send_frame(b"video-frame-payload").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        (server_fp, media)
    });

    let (mut client_stream, transport) = connect_addr_unregistered(addr, Duration::from_secs(5))
        .await
        .unwrap();
    let client_fp = transport
        .cert_fingerprint(false)
        .expect("client captured peer fp")
        .to_owned();
    let client_media = crate::relay_media::spawn(transport.clone(), client_stream.local_addr());

    client_stream
        .send_raw(b"hello-primary".to_vec())
        .await
        .unwrap();
    let reply = client_stream.next().await.unwrap().unwrap();
    assert_eq!(&reply[..], b"ack-primary");

    let mut client_bulk = transport.open_connection().await.unwrap();
    client_bulk.send_raw(b"hello-bulk".to_vec()).await.unwrap();
    let bulk_reply = client_bulk.next().await.unwrap().unwrap();
    assert_eq!(&bulk_reply[..], b"ack-bulk");
    drop(client_bulk);

    client_stream
        .send_raw(b"still-alive".to_vec())
        .await
        .unwrap();

    let (mut rx_frames, _rx_msg, _keep) =
        crate::relay_media::take_incoming(client_stream.local_addr()).unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(3), rx_frames.recv())
        .await
        .expect("datagram frame timeout")
        .expect("datagram frame");
    assert_eq!(&frame.payload[..], b"video-frame-payload");

    let (server_fp, server_media) = server.await.unwrap();
    assert_eq!(server_fp, client_fp);
    assert!(server_fp.starts_with("quic-sha256:"));

    client_media.close().await;
    server_media.close().await;
}

#[tokio::test]
async fn punched_udp_quic_absorbs_trailing_punch_packets_and_connects() {
    let srv_sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let cli_sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let srv_addr = srv_sock.local_addr().unwrap();
    let cli_addr = cli_sock.local_addr().unwrap();

    // Send a trailing 12-byte punch probe before the client starts QUIC, simulating
    // late punch packets in flight on a NAT-punched socket.
    let mut late_probe = [0u8; 12];
    late_probe[..4].copy_from_slice(b"RDP?");
    cli_sock.send_to(&late_probe, srv_addr).await.unwrap();

    let cli_sock_for_task = cli_sock.clone();
    let client = tokio::spawn(async move {
        let (mut stream, transport) =
            connect_from_punched_udp(cli_sock_for_task, srv_addr, Duration::from_secs(5))
                .await
                .unwrap();
        stream.send_raw(b"punched-ping".to_vec()).await.unwrap();
        let pong = stream.next().await.unwrap().unwrap();
        assert_eq!(&pong[..], b"punched-pong");
        transport.close(b"done").await;
    });

    // Read the first non-punch packet manually (just like `punch_udp_negotiate` does on
    // the listener side) and hand it as `first_pkt` into `accept_from_punched_udp`.
    let mut buf = [0u8; 2048];
    let first_pkt = loop {
        let (n, from) = tokio::time::timeout(Duration::from_secs(3), srv_sock.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(from, cli_addr);
        if crate::common::is_punch_control_packet(&buf[..n]) {
            continue;
        }
        break BytesMut::from(&buf[..n]);
    };

    // Inject another late punch ack after the Initial packet is queued.
    let mut late_ack = [0u8; 12];
    late_ack[..4].copy_from_slice(b"RDP!");
    cli_sock.send_to(&late_ack, srv_addr).await.unwrap();

    let (mut srv_stream, media) =
        accept_from_punched_udp(srv_sock, cli_addr, Some(first_pkt), Duration::from_secs(5))
            .await
            .unwrap();
    let ping = srv_stream.next().await.unwrap().unwrap();
    assert_eq!(&ping[..], b"punched-ping");
    srv_stream.send_raw(b"punched-pong".to_vec()).await.unwrap();
    client.await.unwrap();
    media.close().await;
}

#[tokio::test]
async fn connect_target_or_tcp_falls_back_to_tcp_when_udp_absent() {
    let tcp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();

    let accept_task = tokio::spawn(async move {
        let (mut sock, _) = tcp_listener.accept().await.unwrap();
        let _ = sock.write_all(&[0u8]).await;
    });

    let (stream, typ) = connect_target_or_tcp(&addr.to_string(), None, 3000)
        .await
        .unwrap();
    assert_eq!(typ, "TCP");
    drop(stream);
    accept_task.await.unwrap();
}
