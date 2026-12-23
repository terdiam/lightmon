//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use common::{PASSWORD, database, run_id, serve};
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn roles_scope_lockout_and_replay() {
    let db = database().await;
    // Unique per run, so the test can be repeated on one database.
    let run = run_id();
    let [admin_name, viewer_name, group] =
        ["admin", "viewer", "group"].map(|p| format!("{p}-{run}"));
    let password = PASSWORD;
    lightmon_server::upsert_admin(&db, &admin_name, password.into())
        .await
        .unwrap();

    let browser = serve(db.clone(), |_| Default::default()).await;

    let (mut admin, mut viewer) = (browser(), browser());
    assert_eq!(
        admin.call(json!({"op": "hosts"})).await.0,
        401,
        "no session"
    );
    assert_eq!(admin.login(&admin_name, password).await, 200);

    let create = json!({"op": "create_user", "username": viewer_name,
        "password": password, "role": "viewer", "groups": []});
    let (status, created) = admin.call(create.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(admin.call(create).await.0, 409, "duplicate name");

    assert_eq!(viewer.login(&viewer_name, password).await, 200);

    // Everyone manages their own photo; only a JPEG data URL is stored.
    let photo = "data:image/jpeg;base64,/9j/4AAQ";
    let (status, me) = viewer
        .call(json!({"op": "set_avatar", "avatar": photo}))
        .await;
    assert_eq!((status, me["avatar"].as_str()), (200, Some(photo)));
    let svg = "data:image/svg+xml;base64,PHN2Zz4=";
    let (status, _) = viewer
        .call(json!({"op": "set_avatar", "avatar": svg}))
        .await;
    assert_eq!(status, 422);
    for op in [
        json!({"op": "users"}),
        json!({"op": "audit"}),
        json!({"op": "create_token", "reusable": false}),
        json!({"op": "tokens"}),
        json!({"op": "revoke_token", "id": 1}),
        json!({"op": "set_group_members", "id": 1, "hosts": [], "users": []}),
        json!({"op": "delete_host", "host_id": 1}),
        json!({"op": "create_group", "name": "x"}),
        json!({"op": "delete_user", "id": 1}),
        json!({"op": "update_group", "id": 1, "name": "x"}),
        json!({"op": "set_retention", "raw_days": 7, "m1_days": 30, "h1_days": 365, "logs_days": 14}),
    ] {
        assert_eq!(viewer.call(op.clone()).await.0, 403, "viewer: {op}");
    }

    // A viewer sees a host only through a shared group.
    let (host,): (i64,) = sqlx::query_as(
        "INSERT INTO hosts (public_key, name, os, kernel)
         VALUES (decode(md5($1), 'hex'), $1, '', '') RETURNING id",
    )
    .bind(format!("host-{run}"))
    .fetch_one(&db)
    .await
    .unwrap();
    let metrics =
        json!({"op": "metrics", "host_id": host, "names": ["cpu_percent"], "range": "1h"});
    let sees = |hosts: &Value| hosts.as_array().unwrap().iter().any(|h| h["id"] == host);
    assert!(!sees(&viewer.call(json!({"op": "hosts"})).await.1));
    assert_eq!(viewer.call(metrics.clone()).await.0, 404);

    assert_eq!(
        admin
            .call(json!({"op": "create_group", "name": group}))
            .await
            .0,
        200
    );
    let (group_id,): (i64,) = sqlx::query_as("SELECT id FROM host_groups WHERE name = $1")
        .bind(&group)
        .fetch_one(&db)
        .await
        .unwrap();
    for (id, name, icon, color, expected) in [
        (group_id, group.as_str(), "<b>", "gray", 422),
        (group_id, group.as_str(), "cloud", "", 422),
        (group_id, " ", "cloud", "teal", 422),
        (-1, group.as_str(), "cloud", "teal", 404),
        (group_id, group.as_str(), "cloud", "teal", 200),
    ] {
        let change =
            json!({"op": "update_group", "id": id, "name": name, "icon": icon, "color": color});
        assert_eq!(admin.call(change.clone()).await.0, expected, "{change}");
    }
    let assign = json!({"op": "set_host_group", "host_id": host, "group_id": group_id});
    assert_eq!(admin.call(assign).await.0, 200);
    let grant = json!({"op": "update_user", "id": created["id"], "role": "viewer",
        "disabled": false, "groups": [group_id], "password": null});
    assert_eq!(admin.call(grant).await.0, 200);
    assert_eq!(
        viewer.call(json!({"op": "me"})).await.0,
        401,
        "change ends sessions"
    );
    assert_eq!(viewer.login(&viewer_name, password).await, 200);
    assert!(sees(&viewer.call(json!({"op": "hosts"})).await.1));
    let groups = json!({"op": "groups"});
    let (_, all) = admin.call(groups.clone()).await;
    let shared = all.as_array().unwrap().iter().find(|g| g["id"] == group_id);
    assert_eq!(
        shared,
        Some(
            &json!({"id": group_id, "name": group, "icon": "cloud", "color": "teal", "hosts": 1, "users": 1})
        )
    );
    let (_, own) = viewer.call(groups).await;
    assert_eq!(
        own,
        json!([{"id": group_id, "name": group, "icon": "cloud", "color": "teal", "hosts": 1, "users": null}])
    );
    for range in ["1h", "24h", "7d", "30d", "1y"] {
        let mut op = metrics.clone();
        op["range"] = json!(range);
        assert_eq!(viewer.call(op).await.0, 200, "{range}");
    }

    let days = json!({"op": "set_retention", "raw_days": 5, "m1_days": 20, "h1_days": 100, "logs_days": 14});
    assert_eq!(admin.call(days).await.0, 200);
    assert_eq!(
        admin.call(json!({"op": "retention"})).await.1["m1_days"],
        20
    );
    let too_short = json!({"op": "set_retention", "raw_days": 1, "m1_days": 20, "h1_days": 100, "logs_days": 14});
    assert_eq!(admin.call(too_short).await.0, 422);
    let back = json!({"op": "set_retention", "raw_days": 7, "m1_days": 30, "h1_days": 365, "logs_days": 14});
    assert_eq!(admin.call(back).await.0, 200);

    // Replay and plaintext.
    let (body, _) = admin.seal(json!({"op": "me"}));
    assert_eq!(admin.send(body.clone()).await.status(), 200);
    assert_eq!(admin.send(body).await.status(), 409);
    assert_eq!(admin.send(br#"{"op":"me"}"#.to_vec()).await.status(), 400);

    assert_eq!(viewer.call(json!({"op": "logout"})).await.0, 200);
    assert_eq!(viewer.call(json!({"op": "me"})).await.0, 401);

    // Five wrong passwords lock the account, even for the right one.
    for _ in 0..5 {
        assert_eq!(viewer.login(&viewer_name, "wrong password!!").await, 401);
    }
    assert_eq!(viewer.login(&viewer_name, password).await, 401);

    // Deactivated, changed in role, and deleted: each ends the sessions at once.
    let id = created["id"].as_i64().unwrap();
    let change = |role: &str, disabled: bool| json!({"op": "update_user", "id": id, "role": role, "disabled": disabled});
    let me = || json!({"op": "me"});
    assert_eq!(admin.call(change("viewer", false)).await.0, 200, "unlocks");
    assert_eq!(viewer.login(&viewer_name, password).await, 200);
    assert_eq!(admin.call(change("viewer", true)).await.0, 200);
    assert_eq!(viewer.call(me()).await.0, 401);
    assert_eq!(viewer.login(&viewer_name, password).await, 401);
    assert_eq!(admin.call(change("operator", false)).await.0, 200);
    assert_eq!(viewer.login(&viewer_name, password).await, 200);
    assert_eq!(viewer.call(me()).await.1["role"], "operator");

    let (own_id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(&admin_name)
        .fetch_one(&db)
        .await
        .unwrap();
    let delete = |id: i64| json!({"op": "delete_user", "id": id});
    assert_eq!(admin.call(delete(own_id)).await.0, 422, "not yourself");
    assert_eq!(admin.call(delete(id)).await.0, 200);
    assert_eq!(viewer.call(me()).await.0, 401);
    assert_eq!(viewer.login(&viewer_name, password).await, 401);
    assert_eq!(admin.call(delete(id)).await.0, 404, "already gone");
    let (_, log) = admin.call(json!({"op": "audit"})).await;
    let deleted = |e: &Value| e["action"] == "delete_user" && e["detail"] == json!(viewer_name);
    assert!(log.as_array().unwrap().iter().any(deleted));
}
