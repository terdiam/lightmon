//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use std::io::Write;

use axum::{
    Json, Router,
    extract::Path,
    http::StatusCode,
    routing::{get, post},
};
use common::{PASSWORD, database, run_id, serve};
use lightmon_server::vulns::{Engine, Sources};
use serde_json::{Value, json};
use sqlx::PgPool;

/// Always in the future, or the data would be refused as out of date some day.
fn modified() -> String {
    let days = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() / 86_400;
    format!("{:04}-01-01T00:00:00Z", 1970 + days / 365 + 1)
}

fn record(id: &str) -> Value {
    let (fixed, score) = match id {
        "DEBIAN-CVE-2024-0001" => (Some("3.0.11-1~deb12u3"), "C:H/I:H/A:H"),
        "DEBIAN-CVE-2024-0002" => (None, "C:L/I:N/A:N"),
        _ => (Some("1.0-1"), "C:H/I:N/A:N"),
    };
    let mut events = vec![json!({"introduced": "0"})];
    events.extend(fixed.map(|f| json!({"fixed": f})));
    json!({
        "id": id, "modified": modified(), "published": "2024-05-01T00:00:00Z",
        "upstream": [id.trim_start_matches("DEBIAN-")], "details": "Something is wrong.",
        "severity": [{"type": "CVSS_V3", "score": format!("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/{score}")}],
        "affected": [{"package": {"name": "openssl", "ecosystem": "Debian:12"},
                      "ranges": [{"type": "ECOSYSTEM", "events": events}]}]
    })
}

const IDS: [&str; 3] = [
    "DEBIAN-CVE-2024-0001",
    "DEBIAN-CVE-2024-0002",
    "DEBIAN-CVE-2024-0003",
];

/// A stand-in for OSV.dev and CISA.
async fn sources() -> Sources {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for id in IDS {
        zip.start_file(format!("{id}.json"), options).unwrap();
        zip.write_all(record(id).to_string().as_bytes()).unwrap();
    }
    zip.start_file("DEBIAN-CVE-broken.json", options).unwrap();
    zip.write_all(b"{").unwrap();
    let zip = zip.finish().unwrap().into_inner();
    let app = Router::new()
        .route("/Debian/all.zip", get(|| async move { zip }))
        .route("/kev", get(|| async {
            Json(json!({"vulnerabilities": [{"cveID": "CVE-2024-0001", "dateAdded": "2024-06-01",
                "knownRansomwareCampaignUse": "Known"}]}))
        }))
        .route("/v1/querybatch", post(|Json(q): Json<Value>| async move {
            let answer = |q: &Value| {
                assert_eq!(q["package"]["ecosystem"], "Debian:12");
                // The second one comes on a page of its own.
                let vuln = |id| json!({"id": id, "modified": modified()});
                match (q["package"]["name"] == "openssl", q.get("page_token").is_some()) {
                    (false, _) => json!({}),
                    (true, false) => json!({"vulns": [vuln(IDS[0]), vuln("DSA-1-1")], "next_page_token": "2"}),
                    (true, true) => json!({"vulns": [vuln(IDS[1])]}),
                }
            };
            let queries = q["queries"].as_array().unwrap();
            Json(json!({"results": queries.iter().map(answer).collect::<Vec<_>>()}))
        }))
        .route("/v1/vulns/{id}", get(|Path(id): Path<String>| async move {
            if IDS.contains(&id.as_str()) { Ok(Json(record(&id))) } else { Err(StatusCode::NOT_FOUND) }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Sources {
        // The first one does not answer.
        downloads: vec![format!("{url}/gone/{{}}"), format!("{url}/{{}}/all.zip")],
        api: url.clone(),
        exploited: format!("{url}/kev"),
    }
}

async fn state(db: &PgPool, host: i64, kind: &str, data: Value) {
    sqlx::query(
        "INSERT INTO host_state (host_id, kind, data) VALUES ($1, $2, $3)
         ON CONFLICT (host_id, kind) DO UPDATE SET data = excluded.data, updated_at = now()",
    )
    .bind(host)
    .bind(kind)
    .bind(data)
    .execute(db)
    .await
    .unwrap();
}

fn set(image: &str, os: &str, version: &str, openssl: &str) -> Value {
    json!({"image": image, "os": os, "version": version, "problem": "",
           "packages": [{"name": "openssl", "version": openssl}, {"name": "bash", "version": "5.2"}]})
}

#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn from_packages_to_findings() {
    let db = database().await;
    let run = run_id();
    let mut hosts = Vec::new();
    for name in ["old", "odd"] {
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO hosts (public_key, name, os, kernel, last_seen)
             VALUES (decode(md5($1), 'hex'), $1, '', '', now()) RETURNING id",
        )
        .bind(format!("{name}-{run}"))
        .fetch_one(&db)
        .await
        .unwrap();
        hosts.push(id);
    }
    let [old, odd] = hosts[..] else {
        unreachable!()
    };
    state(
        &db,
        old,
        "packages",
        set("", "debian", "12", "3.0.11-1~deb12u2"),
    )
    .await;
    let image = set("shop:1", "debian", "12", "3.0.11-1~deb12u3");
    state(
        &db,
        old,
        "images",
        json!([image, set("x", "arch", "", "1")]),
    )
    .await;
    state(&db, odd, "packages", set("", "fedora", "41", "1")).await;

    let browser = serve(db.clone(), |_| Default::default()).await;
    let (admin_name, viewer_name) = (format!("admin-{run}"), format!("viewer-{run}"));
    lightmon_server::upsert_admin(&db, &admin_name, PASSWORD.into())
        .await
        .unwrap();
    let (mut admin, mut viewer) = (browser(), browser());
    assert_eq!(admin.login(&admin_name, PASSWORD).await, 200);
    let create = json!({"op": "create_user", "username": viewer_name, "password": PASSWORD, "role": "viewer", "groups": []});
    assert_eq!(admin.call(create).await.0, 200);
    assert_eq!(viewer.login(&viewer_name, PASSWORD).await, 200);

    let source = |s: &str| json!({"op": "set_vulnerability_source", "source": s});
    let list = |all: bool| json!({"op": "vulnerabilities", "host_id": old, "all": all});
    assert_eq!(admin.call(source("elsewhere")).await.0, 422);
    assert_eq!(viewer.call(source("api")).await.0, 403);
    assert_eq!(
        viewer
            .call(json!({"op": "refresh_vulnerabilities"}))
            .await
            .0,
        403
    );

    let engine = Engine::new(db.clone(), sources().await);
    engine.scan().await.unwrap();
    let scanned = "SELECT count(*) FROM host_scans WHERE host_id = $1";
    let (rows,): (i64,) = sqlx::query_as(scanned)
        .bind(old)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rows, 0, "no data yet is not the same as nothing found");

    // Both ways end in the same result.
    for way in ["download", "api"] {
        assert_eq!(admin.call(source(way)).await.0, 200);
        assert_eq!(
            admin.call(json!({"op": "refresh_vulnerabilities"})).await.0,
            200
        );
        engine.fetch().await.unwrap();
        engine.scan().await.unwrap();
        let (status, found) = admin.call(list(false)).await;
        assert_eq!(status, 200);
        assert_eq!(
            (&found["total"], &found["waiting"]),
            (&json!(1), &json!(1)),
            "{way}: {found}"
        );
        let one = &found["list"][0];
        assert_eq!(one["cves"], json!(["CVE-2024-0001"]));
        assert_eq!(
            (&one["severity"], &one["exploited"]),
            (&json!(4), &json!(true))
        );
        assert_eq!(
            (&one["installed"], &one["fixed"]),
            (&json!("3.0.11-1~deb12u2"), &json!("3.0.11-1~deb12u3"))
        );
        let (_, all) = admin.call(list(true)).await;
        assert_eq!(
            (
                &all["total"],
                &all["list"][1]["hosts"],
                &all["list"][1]["images"]
            ),
            (&json!(2), &json!(1), &json!(1))
        );
        assert_eq!(
            viewer.call(list(true)).await.1["total"],
            0,
            "not their host"
        );
    }
    // As in a new installation, where nobody has asked yet.
    sqlx::query("UPDATE vuln_settings SET requested_at = NULL")
        .execute(&db)
        .await
        .unwrap();
    engine.fetch().await.unwrap();
    let places =
        json!({"op": "vulnerability", "release": "Debian:12", "id": IDS[1], "package": "openssl"});
    let (_, found) = admin.call(places.clone()).await;
    let images = found
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["host_id"] == json!(old));
    assert_eq!(
        images
            .map(|p| p["image"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["", "shop:1"]
    );
    assert_eq!(viewer.call(places).await.1, json!([]));

    let number = "SELECT m.value FROM samples m JOIN series s ON s.id = m.series_id
        WHERE s.host_id = $1 AND s.name = $2 ORDER BY m.time DESC LIMIT 1";
    let read = async |host: i64, name: &str| -> Option<f64> {
        let row = sqlx::query_as(number)
            .bind(host)
            .bind(name)
            .fetch_optional(&db)
            .await;
        row.unwrap().map(|(v,): (f64,)| v)
    };
    assert_eq!(read(old, "vulnerabilities_exploited").await, Some(1.0));
    assert_eq!(read(old, "vulnerabilities_high").await, Some(0.0));
    assert_eq!(
        read(odd, "vulnerabilities_high").await,
        None,
        "not a wrong zero"
    );

    let (_, overview) = admin.call(json!({"op": "security_overview"})).await;
    let host = |id: i64| {
        overview["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["id"] == json!(id))
            .unwrap()
    };
    assert_eq!(
        (&host(old)["critical"], &host(old)["waiting"]),
        (&json!(1), &json!(2))
    );
    assert_eq!(host(odd)["problem"], "There is no CVE data for fedora 41.");
    assert_eq!(
        viewer.call(json!({"op": "security_overview"})).await.1["hosts"],
        json!([])
    );

    // Updated: the finding is gone, and the date of the other one stays.
    let since =
        "SELECT first_seen::text FROM findings WHERE host_id = $1 AND advisory = $2 AND image = ''";
    let first = async || -> String {
        let row = sqlx::query_as(since)
            .bind(old)
            .bind(IDS[1])
            .fetch_one(&db)
            .await;
        row.map(|(t,): (String,)| t).unwrap()
    };
    let before = first().await;
    state(
        &db,
        old,
        "packages",
        set("", "debian", "12", "3.0.11-1~deb12u3"),
    )
    .await;
    engine.scan().await.unwrap();
    assert_eq!(admin.call(list(false)).await.1["total"], 0);
    assert_eq!(first().await, before);

    assert_eq!(admin.call(source("off")).await.0, 200);
    engine.scan().await.unwrap();
    assert_eq!(admin.call(list(true)).await.1["total"], 0);
    // The next run starts as a new installation does.
    sqlx::query("DELETE FROM hosts WHERE id = ANY($1)")
        .bind(&hosts)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM vuln_feeds")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(admin.call(source("download")).await.0, 200);
}
