//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use common::{PASSWORD, database, run_id, serve_with};
use lightmon_protocol::{ENROLL_PATH, EnrollRequest, Keypair, seal_request};
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn tokens_place_hosts_expire_and_stay_listed() {
    let db = database().await;
    let run = run_id();
    let named = |what: &str| format!("{what}-{run}");
    lightmon_server::upsert_admin(&db, &named("admin"), PASSWORD.into())
        .await
        .unwrap();
    let server = Keypair::generate();
    let address = std::sync::OnceLock::new();
    let browser = serve_with(db.clone(), server.clone(), |b| {
        address.set(b.to_string()).unwrap();
        Default::default()
    })
    .await;
    let base = address.get().unwrap();
    let mut admin = browser();
    assert_eq!(admin.login(&named("admin"), PASSWORD).await, 200);

    let create = json!({ "op": "create_group", "name": named("group") });
    assert_eq!(admin.call(create).await.0, 200);
    let (group,): (i64,) = sqlx::query_as("SELECT id FROM host_groups WHERE name = $1")
        .bind(named("group"))
        .fetch_one(&db)
        .await
        .unwrap();

    for (why, bad) in [
        ("too short", json!({ "reusable": false, "valid_s": 299 })),
        ("in the past", json!({ "reusable": false, "valid_s": -1 })),
        (
            "too long",
            json!({ "reusable": false, "valid_s": i64::MAX }),
        ),
        (
            "no such group",
            json!({ "reusable": false, "group_id": -1 }),
        ),
        (
            "one node only",
            json!({ "reusable": false, "cluster": "k" }),
        ),
        ("no name", json!({ "reusable": true, "cluster": " " })),
    ] {
        let mut op = bad;
        op["op"] = json!("create_token");
        assert_eq!(admin.call(op).await.0, 422, "{why}");
    }

    let http = reqwest::Client::new();
    let enroll = async |token: &Value, hostname: String, os: &str| {
        let request = EnrollRequest {
            sent_at_us: run_id() as i64,
            token: token.as_str().unwrap().into(),
            hostname,
            os: os.into(),
            kernel: "6".into(),
        };
        let agent = Keypair::generate();
        let (body, _) = seal_request(&server.public(), &agent, ENROLL_PATH, &request).unwrap();
        let sent = http.post(format!("{base}{ENROLL_PATH}")).body(body);
        sent.send().await.unwrap().status().as_u16()
    };
    let group_of = async |name: String| {
        let row: Option<(Option<i64>,)> =
            sqlx::query_as("SELECT group_id FROM hosts WHERE name = $1")
                .bind(name)
                .fetch_optional(&db)
                .await
                .unwrap();
        row.expect("the host exists").0
    };

    // Once, into the group.
    let once =
        json!({ "op": "create_token", "reusable": false, "valid_s": 3600, "group_id": group });
    let (status, once) = admin.call(once).await;
    assert_eq!(status, 200);
    let once = &once["token"];
    assert_eq!(enroll(once, named("one"), "Linux").await, 200);
    assert_eq!(enroll(once, named("two"), "Linux").await, 401);
    assert_eq!(group_of(named("one")).await, Some(group));

    // A cluster: its nodes keep their names, its own agent takes the cluster's.
    let cluster = json!({ "op": "create_token", "reusable": true, "cluster": named("cluster"), "group_id": group });
    let (_, cluster) = admin.call(cluster).await;
    let cluster = &cluster["token"];
    assert_eq!(enroll(cluster, named("node"), "Linux").await, 200);
    assert_eq!(
        enroll(cluster, "kubernetes".into(), "Kubernetes").await,
        200
    );
    assert_eq!(group_of(named("node")).await, Some(group));
    assert_eq!(group_of(named("cluster")).await, Some(group));

    let many = json!({ "op": "create_token", "reusable": true, "valid_s": 300 });
    let (_, many) = admin.call(many).await;
    let many = &many["token"];
    assert_eq!(enroll(many, named("three"), "Linux").await, 200);
    assert_eq!(enroll(many, named("four"), "Linux").await, 200);
    assert_eq!(group_of(named("four")).await, None);
    sqlx::query("UPDATE enroll_tokens SET expires_at = now() WHERE prefix = $1")
        .bind(&many.as_str().unwrap()[..6])
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(enroll(many, named("five"), "Linux").await, 401);

    let (_, list) = admin.call(json!({ "op": "tokens" })).await;
    let entry = |token: &Value| {
        let prefix = &token.as_str().unwrap()[..6];
        let all = list.as_array().unwrap();
        all.iter().find(|t| t["prefix"] == prefix).unwrap().clone()
    };
    assert!(!list.to_string().contains(once.as_str().unwrap()));
    let seen = |t: &Value| (t["status"].clone(), t["uses"].clone(), t["group"].clone());
    assert_eq!(
        seen(&entry(once)),
        (json!("used"), json!(1), json!(named("group")))
    );
    assert_eq!(
        seen(&entry(many)),
        (json!("expired"), json!(2), Value::Null)
    );
    let open = entry(cluster);
    assert_eq!(open["cluster"], named("cluster"));
    assert_eq!(
        (&open["expires"], &open["status"]),
        (&Value::Null, &json!("active"))
    );

    let revoke = json!({ "op": "revoke_token", "id": open["id"] });
    assert_eq!(admin.call(revoke.clone()).await.0, 200);
    assert_eq!(admin.call(revoke).await.0, 404, "only once");
    assert_eq!(enroll(cluster, named("late"), "Linux").await, 401);
    let (_, list) = admin.call(json!({ "op": "tokens" })).await;
    let gone = list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == open["id"]);
    assert_eq!(gone.unwrap()["status"], "revoked");

    // Members of a group: a host moves out of its old one, a user's role is not touched.
    let user = json!({ "op": "create_user", "username": named("viewer"), "password": PASSWORD, "role": "viewer", "groups": [] });
    let (_, user) = admin.call(user).await;
    let id = async |name: String| {
        let (id,): (i64,) = sqlx::query_as("SELECT id FROM hosts WHERE name = $1")
            .bind(name)
            .fetch_one(&db)
            .await
            .unwrap();
        id
    };
    let (node, four) = (id(named("node")).await, id(named("four")).await);
    let members = |id: i64, hosts: Value, users: Value| json!({ "op": "set_group_members", "id": id, "hosts": hosts, "users": users });
    let set = members(group, json!([node, four]), json!([user["id"]]));
    assert_eq!(admin.call(set.clone()).await.0, 200);
    assert_eq!(admin.call(set).await.0, 200, "again");
    assert_eq!(group_of(named("one")).await, None);
    assert_eq!(group_of(named("node")).await, Some(group));
    assert_eq!(group_of(named("four")).await, Some(group));
    let mut viewer = browser();
    assert_eq!(viewer.login(&named("viewer"), PASSWORD).await, 200);
    let (_, hosts) = viewer.call(json!({ "op": "hosts" })).await;
    assert_eq!(hosts.as_array().unwrap().len(), 2);

    // Saving the user without naming groups leaves them.
    let save = json!({ "op": "update_user", "id": user["id"], "role": "viewer", "disabled": false, "password": null });
    assert_eq!(admin.call(save).await.0, 200);
    let nobody = members(group, json!([]), json!([-1]));
    assert_eq!(admin.call(nobody).await.0, 422, "unknown user");
    assert_eq!(group_of(named("node")).await, Some(group), "all or nothing");
    let (groups,): (i64,) = sqlx::query_as("SELECT count(*) FROM user_groups WHERE user_id = $1")
        .bind(user["id"].as_i64())
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(groups, 1);
    let missing = members(-1, json!([]), json!([]));
    assert_eq!(admin.call(missing).await.0, 404);
}
