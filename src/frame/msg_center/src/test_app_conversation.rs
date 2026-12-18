use super::*;
use buckyos_api::{
    AppConversationError as Error, AppConversationReply as Reply, AppRequestStatus as Status,
    MsgCenterGetAppRequestReq as Query, MsgCenterOpenAppSessionReq as Open,
    MsgCenterSendAppRequestReq as Send, OpenedAppSession,
};

fn target() -> Open {
    Open::from_json(json!({
        "owner": "did:bns:player",
        "peer_did": "did:bns:jarvis",
        "app_id": "gomoku.example",
        "conversation_key": " game/42 ",
        "title": "Game 42",
        "memory_mode": "no_read_write"
    }))
    .unwrap()
}

fn success<T: std::fmt::Debug>(value: Reply<T>) -> T {
    let Reply::Ok(result) = value else {
        panic!("unexpected {value:?}")
    };
    result
}

async fn open(center: &MessageCenter, req: Open) -> OpenedAppSession {
    success(center.handle_open_app_session(req, ctx()).await.unwrap())
}

fn query(session_id: &str) -> Query {
    Query::new(
        target().owner,
        target().app_id,
        session_id.into(),
        "move-5".into(),
    )
}

fn send(session_id: &str) -> Send {
    Send::from_json(json!({
        "owner": target().owner, "app_id": target().app_id, "session_id": session_id,
        "request_id": " move-5 ", "text": "black H8"
    }))
    .unwrap()
}

#[tokio::test]
async fn business_keys_are_atomic_and_never_retarget_or_retitle() {
    let (center, tmp) = new_center("embed").await;
    let (a, b) = tokio::join!(open(&center, target()), open(&center, target()));
    assert_ne!(a.created, b.created);
    assert_eq!(a.session, b.session);
    assert_eq!(a.session.title.as_deref(), Some("Game 42"));
    assert_eq!(a.session.memory_mode, SessionMemoryMode::NoReadWrite);
    let id = a.session.session_id.clone();
    let mut edited = a.session;
    edited.title = Some("Renamed".into());
    center
        .msg_box_db
        .upsert_owner_session(&edited)
        .await
        .unwrap();
    drop(center);
    let center = open_center_at(&format!(
        "sqlite:///{}?mode=rwc",
        tmp.path().join("msg-center.db").display()
    ))
    .await;
    let mut retry = target();
    retry.conversation_key = Some("game/42".into());
    retry.memory_mode = None;
    let existing = open(&center, retry).await;
    assert!(!existing.created);
    assert_eq!(existing.session, edited);
    for other in [
        Open {
            owner: DID::new("bns", "other"),
            ..target()
        },
        Open {
            peer_did: Some(DID::new("bns", "second")),
            ..target()
        },
        Open {
            app_id: "other.example".into(),
            ..target()
        },
        Open {
            conversation_key: Some("game/43".into()),
            ..target()
        },
    ] {
        assert_ne!(open(&center, other).await.session.session_id, id);
    }
    let new_target = Open {
        conversation_key: None,
        ..target()
    };
    assert_ne!(
        open(&center, new_target.clone()).await.session.session_id,
        open(&center, new_target).await.session.session_id
    );
    let mismatch = Open {
        memory_mode: Some(SessionMemoryMode::Normal),
        ..target()
    };
    assert!(matches!(
        center
            .handle_open_app_session(mismatch, ctx())
            .await
            .unwrap(),
        Reply::Error {
            error: Error::MemoryModeConflict,
            ..
        }
    ));
    let by_id =
        Open::from_json(json!({"owner":target().owner,"app_id":target().app_id,"session_id":id}))
            .unwrap();
    assert_eq!(open(&center, by_id.clone()).await.session, edited);
    let other = Open {
        app_id: "other".into(),
        ..by_id.clone()
    };
    assert!(matches!(
        center.handle_open_app_session(other, ctx()).await.unwrap(),
        Reply::Error {
            error: Error::Denied,
            ..
        }
    ));
    center
        .handle_archive_session(target().owner, id.clone(), ctx())
        .await
        .unwrap();
    assert!(matches!(
        center
            .handle_open_app_session(target(), ctx())
            .await
            .unwrap(),
        Reply::Error {
            error: Error::Archived,
            ..
        }
    ));
    assert!(matches!(
        center
            .handle_send_app_request(send(&id), ctx())
            .await
            .unwrap(),
        Reply::Error {
            error: Error::Archived,
            ..
        }
    ));
    center
        .handle_restore_session(target().owner, id.clone(), ctx())
        .await
        .unwrap();
    center
        .handle_delete_session(target().owner, id.clone(), ctx())
        .await
        .unwrap();
    for request in [target(), by_id] {
        assert!(matches!(
            center
                .handle_open_app_session(request, ctx())
                .await
                .unwrap(),
            Reply::Error {
                error: Error::Deleted,
                ..
            }
        ));
    }
}

#[tokio::test]
async fn concurrent_retry_restart_and_lookup_keep_one_message_and_one_delivery() {
    let (center, tmp) = new_center("embed").await;
    let hub = DID::new("bns", "hub");
    center.set_message_hub_did(hub.clone());
    let id = open(&center, target()).await.session.session_id;
    let get = query(&id);
    let miss = success(
        center
            .handle_get_app_request(get.clone(), ctx())
            .await
            .unwrap(),
    );
    assert_eq!(miss.status, Status::NotFound);
    assert!(center
        .handle_get_next_delivery(hub.clone(), Some(true), None, ctx())
        .await
        .unwrap()
        .is_none());
    let (a, b) = tokio::join!(
        center.handle_send_app_request(send(&id), ctx()),
        center.handle_send_app_request(send(&id), ctx()),
    );
    let receipt = success(a.unwrap());
    assert_eq!(receipt, success(b.unwrap()));
    assert_eq!(receipt.request_id, "move-5");
    assert_eq!(receipt.status, Status::Accepted);
    let msg_id = receipt.message_id.as_ref().unwrap();
    assert_eq!(
        center
            .msg_box_db
            .list_message_records(msg_id)
            .await
            .unwrap()
            .len(),
        1
    );
    let stored = center.load_message(msg_id).await.unwrap();
    assert_eq!(stored.to_session.as_deref(), Some(id.as_str()));
    assert_eq!(stored.content.content, "black H8");
    assert_eq!(stored.to, vec![target().peer_did.unwrap()]);
    drop(center);
    let center = open_center_at(&format!(
        "sqlite:///{}?mode=rwc",
        tmp.path().join("msg-center.db").display()
    ))
    .await;
    center.set_message_hub_did(hub.clone());
    assert_eq!(
        success(
            center
                .handle_get_app_request(get.clone(), ctx())
                .await
                .unwrap()
        ),
        receipt
    );
    assert_eq!(
        success(
            center
                .handle_send_app_request(send(&id), ctx())
                .await
                .unwrap()
        ),
        receipt
    );
    let different = Send {
        text: "black G7".into(),
        ..send(&id)
    };
    let changed_attachment = Send {
        attachments: vec!["new".into()],
        ..send(&id)
    };
    for request in [different, changed_attachment] {
        assert!(matches!(
            center
                .handle_send_app_request(request, ctx())
                .await
                .unwrap(),
            Reply::Error {
                error: Error::Conflict,
                retryable: false
            }
        ));
    }
    let wrong_app = Query {
        app_id: "other".into(),
        ..get.clone()
    };
    assert!(matches!(
        center
            .handle_get_app_request(wrong_app, ctx())
            .await
            .unwrap(),
        Reply::Error {
            error: Error::Denied,
            ..
        }
    ));
    let mut delivery = center
        .msg_box_db
        .take_next_delivery(&hub, MessageCenter::now_ms(), true)
        .await
        .unwrap()
        .unwrap();
    assert!(center
        .msg_box_db
        .take_next_delivery(&hub, MessageCenter::now_ms(), true)
        .await
        .unwrap()
        .is_none());
    delivery.state = DeliveryState::Dead;
    center.msg_box_db.upsert_delivery(&delivery).await.unwrap();
    let dead = success(center.handle_get_app_request(get, ctx()).await.unwrap());
    assert_eq!(dead.status, Status::Failed);
    assert_eq!(dead.error, Some(Error::DeliveryFailed));
    assert_eq!(dead.message_id, receipt.message_id);
    let other = open(
        &center,
        Open {
            conversation_key: Some("game/43".into()),
            ..target()
        },
    )
    .await
    .session
    .session_id;
    let next = success(
        center
            .handle_send_app_request(send(&other), ctx())
            .await
            .unwrap(),
    );
    assert_ne!(next.message_id, receipt.message_id);
}

#[tokio::test]
async fn retry_before_admission_recovers_and_attachment_content_is_checked() {
    let (center, _tmp) = new_center("embed").await;
    let id = open(&center, target()).await.session.session_id;
    let file = ndn_lib::build_named_object_by_json("file", &json!({"name":"test.png"})).0;
    let request = Send {
        text: String::new(),
        attachments: vec![file.to_string()],
        ..send(&id)
    };
    assert!(matches!(
        center
            .handle_send_app_request(request.clone(), ctx())
            .await
            .unwrap(),
        Reply::Error {
            error: Error::Unavailable,
            retryable: true
        }
    ));
    assert_eq!(
        success(
            center
                .handle_get_app_request(query(&id), ctx())
                .await
                .unwrap()
        )
        .status,
        Status::NotFound
    );
    center.set_message_hub_did(DID::new("bns", "hub"));
    let receipt = success(
        center
            .handle_send_app_request(request.clone(), ctx())
            .await
            .unwrap(),
    );
    assert_eq!(
        receipt,
        success(
            center
                .handle_send_app_request(request, ctx())
                .await
                .unwrap()
        )
    );
    let stored = center
        .load_message(&receipt.message_id.unwrap())
        .await
        .unwrap();
    assert_eq!(stored.content.refs.len(), 1);
    assert!(
        matches!(&stored.content.refs[0].target,ndn_lib::RefTarget::DataObj{obj_id,..} if obj_id==&file)
    );
}

#[tokio::test]
async fn independent_senders_cannot_commit_two_deliveries_for_the_same_request() {
    use crate::buckets::{zone_bucket, BucketHost};
    use crate::test_group_service::attachment_buckets::{bucket_host, file};
    use buckyos_api::{MSG_CENTER_ATTACHMENTS_BUCKET, MSG_CENTER_MESSAGES_BUCKET};

    let (first, tmp) = new_center("embed").await;
    let second = open_center_at(&format!(
        "sqlite:///{}?mode=rwc",
        tmp.path().join("msg-center.db").display()
    ))
    .await;
    let buckets = bucket_host(tmp.path()).await;
    let attachment = file(&buckets.store, "board.txt", b"H8").await;
    first.set_bucket_host(BucketHost::Fixed(buckets.clone()));
    second.set_bucket_host(BucketHost::Fixed(buckets.clone()));
    let hub = DID::new("bns", "hub");
    first.set_message_hub_did(hub.clone());
    second.set_message_hub_did(hub.clone());
    let (left, right) = tokio::join!(open(&first, target()), open(&second, target()));
    assert_ne!(left.created, right.created);
    let id = left.session.session_id;
    assert_eq!(id, right.session.session_id);
    for n in 0..8 {
        let mut input = send(&id);
        input.attachments.push(attachment.to_string());
        input.request.request_id = format!("move-{n}");
        let mut other = input.clone();
        if n % 2 == 1 {
            other.text = "black H9".into();
        }
        let (a, b) = tokio::join!(
            first.handle_send_app_request(input, ctx()),
            second.handle_send_app_request(other, ctx())
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        let receipt = if n % 2 == 0 {
            assert_eq!(a, b);
            success(a)
        } else {
            match (a, b) {
                (
                    Reply::Ok(receipt),
                    Reply::Error {
                        error: Error::Conflict,
                        retryable: false,
                    },
                )
                | (
                    Reply::Error {
                        error: Error::Conflict,
                        retryable: false,
                    },
                    Reply::Ok(receipt),
                ) => receipt,
                pair => panic!("expected one admission and one conflict, got {pair:?}"),
            }
        };
        let record = first
            .msg_box_db
            .take_next_delivery(&hub, MessageCenter::now_ms(), true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(Some(record.envelope.msg_id), receipt.message_id);
        assert!(buckets
            .store
            .get_object(receipt.message_id.as_ref().unwrap())
            .await
            .is_ok());
        assert!(first
            .msg_box_db
            .take_next_delivery(&hub, MessageCenter::now_ms(), true)
            .await
            .unwrap()
            .is_none());
    }
    for name in [MSG_CENTER_MESSAGES_BUCKET, MSG_CENTER_ATTACHMENTS_BUCKET] {
        let page = buckets
            .client
            .list_objects(&zone_bucket(name), &Default::default())
            .await
            .unwrap();
        assert_eq!(page.items.len(), 8, "unexpected binding count in {name}");
    }
}
