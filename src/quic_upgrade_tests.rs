use super::*;
use base::message_proto::{message, misc};

#[tokio::test]
async fn in_band_direct_quic_upgrade_authenticates_and_exchanges_datagrams() {
    let mut client_state = ClientUpgradeState::default();
    let offer_msg = begin_client_offer_inner(&mut client_state, true).expect("client offer");
    let offer = match offer_msg.union {
        Some(message::Union::Misc(m)) => match m.union {
            Some(misc::Union::DirectQuicOffer(o)) => o,
            _ => panic!("expected DirectQuicOffer"),
        },
        _ => panic!("expected Misc"),
    };

    let (answer_msg, server_rx) = handle_server_offer_inner(offer, true).expect("server answer");
    let answer = match answer_msg.union {
        Some(message::Union::Misc(m)) => match m.union {
            Some(misc::Union::DirectQuicAnswer(a)) => a,
            _ => panic!("expected DirectQuicAnswer"),
        },
        _ => panic!("expected Misc"),
    };
    handle_client_answer_inner(&mut client_state, answer, true);

    let (client_up, server_up) = tokio::join!(client_state.poll(), async {
        let mut opt = Some(server_rx);
        poll_oneshot(&mut opt).await
    });
    let mut client_up = client_up.expect("client upgrade must succeed");
    let mut server_up = server_up.expect("server upgrade must succeed");

    assert!(client_up.media.mtu().is_some());
    assert!(server_up.media.mtu().is_some());

    let frame = vec![0x5au8; 4096];
    server_up.media.send_frame(&frame).await.unwrap();
    let got_frame = tokio::time::timeout(Duration::from_secs(2), client_up.rx_media.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got_frame.payload, frame);

    assert!(client_up.media.send_message(b"mouse-move"));
    let got_msg = tokio::time::timeout(Duration::from_secs(2), server_up.rx_message.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got_msg, b"mouse-move");

    client_up.media.close().await;
    server_up.media.close().await;
}

#[tokio::test]
async fn in_band_upgrade_rejects_mismatched_cert_fingerprint() {
    let mut client_state = ClientUpgradeState::default();
    let offer_msg = begin_client_offer_inner(&mut client_state, true).expect("client offer");
    let offer = match offer_msg.union {
        Some(message::Union::Misc(m)) => match m.union {
            Some(misc::Union::DirectQuicOffer(o)) => o,
            _ => panic!("expected DirectQuicOffer"),
        },
        _ => panic!("expected Misc"),
    };

    let (answer_msg, server_rx) = handle_server_offer_inner(offer, true).expect("server answer");
    let mut answer = match answer_msg.union {
        Some(message::Union::Misc(m)) => match m.union {
            Some(misc::Union::DirectQuicAnswer(a)) => a,
            _ => panic!("expected DirectQuicAnswer"),
        },
        _ => panic!("expected Misc"),
    };
    answer.cert_fingerprint = "quic-sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned();
    handle_client_answer_inner(&mut client_state, answer, true);

    let client_res = tokio::time::timeout(Duration::from_secs(4), client_state.poll())
        .await
        .unwrap();
    assert!(
        client_res.is_none(),
        "MITM fingerprint mismatch must fail closed"
    );
    drop(server_rx);
}
