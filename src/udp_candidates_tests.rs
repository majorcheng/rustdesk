use super::*;
use hbb_common::{protobuf::Message as _, rendezvous_proto::PunchHoleRequest};

#[test]
fn candidates_roundtrip_and_filter_unsafe_addrs() {
    let input: Vec<SocketAddr> = vec![
        "127.0.0.1:50000".parse().unwrap(),
        "0.0.0.0:50000".parse().unwrap(),
        "169.254.1.2:50000".parse().unwrap(),
        "198.18.0.5:50000".parse().unwrap(),
        "[fe80::1]:50000".parse().unwrap(),
        "192.168.1.99:54321".parse().unwrap(),
        "10.1.100.36:58123".parse().unwrap(),
        "[2001:db8::1]:54321".parse().unwrap(),
    ];
    let mut req = PunchHoleRequest::default();
    attach_candidates(&mut req.special_fields, &input);
    let raw = req.write_to_bytes().unwrap();
    let parsed = PunchHoleRequest::parse_from_bytes(&raw).unwrap();
    let decoded = extract_candidates(&parsed.special_fields);
    assert_eq!(
        decoded,
        vec![
            "192.168.1.99:54321".parse::<SocketAddr>().unwrap(),
            "10.1.100.36:58123".parse::<SocketAddr>().unwrap(),
            "[2001:db8::1]:54321".parse::<SocketAddr>().unwrap(),
        ]
    );
}

#[test]
fn symmetric_hint_adds_port_predictions_only_for_public_ipv4() {
    let pub_addr: SocketAddr = "61.51.65.160:54974".parse().unwrap();
    let lan_addr: SocketAddr = "192.168.1.99:54321".parse().unwrap();
    let targets = build_punch_targets(Some(pub_addr), &[lan_addr], true);
    assert_eq!(targets[0], lan_addr);
    assert_eq!(targets[1], pub_addr);
    assert!(targets.contains(&"61.51.65.160:54975".parse().unwrap()));
    assert!(targets.contains(&"61.51.65.160:54973".parse().unwrap()));

    let lan_only = build_punch_targets(Some(lan_addr), &[], true);
    assert_eq!(lan_only, vec![lan_addr]);
}

#[tokio::test]
async fn multi_punch_picks_live_candidate_and_learns_prflx() {
    let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let a_addr = a.local_addr().unwrap();
    let b_addr = b.local_addr().unwrap();
    let dead: SocketAddr = "127.0.0.1:1".parse().unwrap();

    // Listener only knows a dead address initially and must learn `a_addr` via prflx.
    let b_clone = b.clone();
    let listener = tokio::spawn(async move {
        punch_udp_multi(b_clone, &[dead], true, Duration::from_secs(2))
            .await
            .unwrap()
    });

    let winner = punch_udp_multi(a.clone(), &[dead, b_addr], false, Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(winner.peer_addr, b_addr);
    assert!(winner.use_quic);

    let mut fake_initial = vec![0u8; 1200];
    fake_initial[0] = 0xc3;
    fake_initial[1..5].copy_from_slice(&[0, 0, 0, 1]);
    a.send_to(&fake_initial, winner.peer_addr).await.unwrap();

    let listen_res = listener.await.unwrap();
    assert_eq!(listen_res.peer_addr, a_addr);
    assert!(listen_res.use_quic);
    assert_eq!(listen_res.first_packet.unwrap().len(), 1200);
}

#[tokio::test]
async fn multi_punch_accepts_quic_initial_from_asymmetric_snat_prflx_when_confirmed_on_other_path()
{
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let a_path1 = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let a_path2 = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b_addr = b.local_addr().unwrap();
    let path1_addr = a_path1.local_addr().unwrap();
    let path2_addr = a_path2.local_addr().unwrap();

    let b_clone = b.clone();
    let listener = tokio::spawn(async move {
        punch_udp_multi(b_clone, &[path1_addr], true, Duration::from_secs(2))
            .await
            .unwrap()
    });

    // Path 1 answers the listener's probe so listener locks `confirmed_peer = Some(path1_addr)`.
    let mut buf = [0u8; 256];
    let (n, from) = tokio::time::timeout(Duration::from_secs(1), a_path1.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    let b_tid = punch_tid(&buf[..n], &PUNCH_PROBE).expect("probe from listener");
    a_path1
        .send_to(&punch_packet(&PUNCH_ACK, b_tid ^ PUNCH_QUIC_ACK_XOR), from)
        .await
        .unwrap();

    // Path 2 simulates an asymmetric SNAT egress sending the connector's probe and QUIC Initial.
    let winner = punch_udp_multi(a_path2.clone(), &[b_addr], false, Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(winner.peer_addr, b_addr);
    assert!(winner.use_quic);

    let mut fake_initial = vec![0u8; 1200];
    fake_initial[0] = 0xc3;
    fake_initial[1..5].copy_from_slice(&[0, 0, 0, 1]);
    a_path2.send_to(&fake_initial, b_addr).await.unwrap();

    let listen_res = listener.await.unwrap();
    assert_eq!(listen_res.peer_addr, path2_addr);
    assert!(listen_res.use_quic);
    assert_eq!(listen_res.first_packet.unwrap().len(), 1200);
}
