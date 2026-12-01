//! Sign-in and Drive sync against a fake of the Google endpoints Tracks uses.
#![cfg(feature = "drive")]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use tracks_store::{NewTodo, Store};
use tracks_sync::google::{Account, DriveRemote, Endpoints, GoogleClient, SignIn};
use tracks_sync::{Remote, Syncer};

#[derive(Default)]
struct Fake {
    /// id → (name, parent, bytes)
    files: BTreeMap<String, (String, String, Vec<u8>)>,
    next_id: usize,
    /// The access token currently accepted.
    access: String,
    tokens_issued: usize,
    /// The PKCE challenge the sign-in used, to check the verifier against.
    challenge: String,
    requests: Vec<String>,
}

struct Request {
    method: String,
    path: String,
    query: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

fn unescape(text: &str) -> String {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn form(text: &str) -> BTreeMap<String, String> {
    text.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (unescape(k), unescape(v))
        })
        .collect()
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (k, v) = header.split_once(':')?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path: path.to_owned(),
        query: form(query),
        headers,
        body,
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The metadata and content of a multipart/related upload.
fn split_multipart(request: &Request) -> (serde_json::Value, Vec<u8>) {
    let boundary = request.headers["content-type"]
        .split("boundary=")
        .nth(1)
        .unwrap()
        .to_owned();
    let delimiter = format!("--{boundary}");
    let body = &request.body;
    let mut parts = Vec::new();
    let mut rest = &body[..];
    while let Some(start) = find(rest, delimiter.as_bytes()) {
        rest = &rest[start + delimiter.len()..];
        if rest.starts_with(b"--") {
            break;
        }
        let head_end = find(rest, b"\r\n\r\n").unwrap() + 4;
        let end = find(&rest[head_end..], delimiter.as_bytes()).unwrap() + head_end;
        // Each part's content ends with the CRLF before the next delimiter.
        parts.push(rest[head_end..end - 2].to_vec());
        rest = &rest[end..];
    }
    (serde_json::from_slice(&parts[0]).unwrap(), parts[1].clone())
}

fn respond(mut stream: TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
}

fn json(stream: TcpStream, status: u16, value: serde_json::Value) {
    respond(
        stream,
        status,
        "application/json",
        value.to_string().as_bytes(),
    );
}

fn serve(fake: Arc<Mutex<Fake>>, stream: TcpStream) {
    let Some(request) = read_request(&stream) else {
        return;
    };
    let mut fake = fake.lock().unwrap();
    fake.requests
        .push(format!("{} {}", request.method, request.path));

    if request.method == "POST" && request.path == "/token" {
        let params = form(std::str::from_utf8(&request.body).unwrap());
        assert_eq!(params["client_id"], "client-1");
        assert_eq!(params["client_secret"], "secret-1");
        match params["grant_type"].as_str() {
            "authorization_code" => {
                assert_eq!(params["code"], "the-code");
                let expected = tracks_sync_challenge(&params["code_verifier"]);
                assert_eq!(
                    expected, fake.challenge,
                    "PKCE verifier matches the challenge"
                );
            }
            "refresh_token" => {
                if params["refresh_token"] != "refresh-1" {
                    return json(stream, 400, serde_json::json!({"error": "invalid_grant"}));
                }
            }
            other => panic!("grant type {other}"),
        }
        fake.tokens_issued += 1;
        fake.access = format!("access-{}", fake.tokens_issued);
        return json(
            stream,
            200,
            serde_json::json!({
                "access_token": fake.access,
                "expires_in": 3600,
                "refresh_token": "refresh-1",
            }),
        );
    }

    if request.headers.get("authorization") != Some(&format!("Bearer {}", fake.access)) {
        return json(
            stream,
            401,
            serde_json::json!({"error": {"message": "Invalid Credentials"}}),
        );
    }

    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/drive/v3/about") => json(
            stream,
            200,
            serde_json::json!({"user": {"emailAddress": "me@example.com"}}),
        ),
        ("GET", "/drive/v3/files") => {
            assert_eq!(request.query["spaces"], "appDataFolder");
            let files: Vec<serde_json::Value> = fake
                .files
                .iter()
                .filter(|(_, (_, parent, _))| parent == "appDataFolder")
                .map(|(id, (name, _, bytes))| {
                    serde_json::json!({
                        "id": id,
                        "name": name,
                        "md5Checksum": format!("{:x}-{}", bytes.len(), bytes.iter().map(|&b| b as u64).sum::<u64>()),
                    })
                })
                .collect();
            json(stream, 200, serde_json::json!({ "files": files }))
        }
        ("GET", path) if path.starts_with("/drive/v3/files/") => {
            assert_eq!(request.query["alt"], "media");
            let id = &path["/drive/v3/files/".len()..];
            match fake.files.get(id) {
                Some((_, _, bytes)) => respond(stream, 200, "application/octet-stream", bytes),
                None => json(
                    stream,
                    404,
                    serde_json::json!({"error": {"message": "File not found"}}),
                ),
            }
        }
        ("POST", "/upload/drive/v3/files") => {
            assert_eq!(request.query["uploadType"], "multipart");
            let (metadata, content) = split_multipart(&request);
            fake.next_id += 1;
            let id = format!("file{}", fake.next_id);
            fake.files.insert(
                id.clone(),
                (
                    metadata["name"].as_str().unwrap().to_owned(),
                    metadata["parents"][0].as_str().unwrap().to_owned(),
                    content,
                ),
            );
            json(stream, 200, serde_json::json!({ "id": id }))
        }
        ("PATCH", path) if path.starts_with("/upload/drive/v3/files/") => {
            assert_eq!(request.query["uploadType"], "media");
            let id = path["/upload/drive/v3/files/".len()..].to_owned();
            let body = request.body.clone();
            fake.files.get_mut(&id).unwrap().2 = body;
            json(stream, 200, serde_json::json!({ "id": id }))
        }
        (method, path) => panic!("unexpected {method} {path}"),
    }
}

/// The S256 challenge, computed independently of the code under test.
fn tracks_sync_challenge(verifier: &str) -> String {
    use base64::Engine as _;
    use sha2::Digest as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier))
}

fn start_fake() -> (Arc<Mutex<Fake>>, GoogleClient) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let fake = Arc::new(Mutex::new(Fake::default()));
    let shared = fake.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let shared = shared.clone();
            std::thread::spawn(move || serve(shared, stream));
        }
    });
    let mut client = GoogleClient::new("client-1", "secret-1");
    client.endpoints = Endpoints {
        authorize: format!("{base}/authorize"),
        token: format!("{base}/token"),
        files: format!("{base}/drive/v3/files"),
        upload: format!("{base}/upload/drive/v3/files"),
    };
    (fake, client)
}

fn scratch() -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tracks-drive-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

#[test]
fn signing_in_through_the_browser_gives_an_account() {
    let (fake, client) = start_fake();
    let sign_in = SignIn::start(&client).unwrap();
    let query = form(sign_in.url().split_once('?').unwrap().1);
    fake.lock().unwrap().challenge = query["code_challenge"].clone();
    let redirect = query["redirect_uri"].clone();
    let state = query["state"].clone();

    let finishing = {
        let client = client.clone();
        std::thread::spawn(move || {
            sign_in.finish(&client, Duration::from_secs(20), &AtomicBool::new(false))
        })
    };
    // What the browser does: a stray request first, then Google's redirect.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let favicon = agent.get(format!("{redirect}/favicon.ico")).call().unwrap();
    assert_eq!(favicon.status().as_u16(), 404);
    let mut page = agent
        .get(&redirect)
        .query("state", &state)
        .query("code", "the-code")
        .query("scope", tracks_sync::google::SCOPE)
        .call()
        .unwrap();
    assert!(
        page.body_mut()
            .read_to_string()
            .unwrap()
            .contains("connected")
    );

    let account = finishing.join().unwrap().unwrap();
    assert_eq!(
        account,
        Account {
            refresh_token: "refresh-1".into(),
            email: "me@example.com".into()
        }
    );
}

#[test]
fn a_redirect_with_the_wrong_state_is_refused() {
    let (_fake, client) = start_fake();
    let sign_in = SignIn::start(&client).unwrap();
    let redirect = form(sign_in.url().split_once('?').unwrap().1)["redirect_uri"].clone();
    let finishing = {
        let client = client.clone();
        std::thread::spawn(move || {
            sign_in.finish(&client, Duration::from_secs(20), &AtomicBool::new(false))
        })
    };
    let _ = ureq::get(&redirect)
        .query("state", "forged")
        .query("code", "the-code")
        .call();
    assert!(finishing.join().unwrap().is_err());
}

#[test]
fn a_cancelled_sign_in_stops_waiting() {
    let (_fake, client) = start_fake();
    let sign_in = SignIn::start(&client).unwrap();
    let cancel = AtomicBool::new(true);
    assert!(
        sign_in
            .finish(&client, Duration::from_secs(20), &cancel)
            .is_err()
    );
}

#[test]
fn two_devices_sync_through_drive() {
    let (fake, client) = start_fake();
    let account = Account {
        refresh_token: "refresh-1".into(),
        email: String::new(),
    };
    let (dir_a, dir_b) = (scratch(), scratch());
    let mut a = (
        Store::open_in_memory().unwrap(),
        Syncer::open(&dir_a).unwrap(),
    );
    let mut b = (
        Store::open_in_memory().unwrap(),
        Syncer::open(&dir_b).unwrap(),
    );
    let mut drive_a = DriveRemote::new(client.clone(), account.clone());
    let mut drive_b = DriveRemote::new(client.clone(), account.clone());

    let desk = a.0.create_context("desk", now()).unwrap();
    a.0.create_todo(NewTodo::new("from the desktop", desk.id), now())
        .unwrap();
    let report = a.1.sync(&mut a.0, &mut drive_a, now()).unwrap();
    assert!(report.uploaded);

    let report = b.1.sync(&mut b.0, &mut drive_b, now()).unwrap();
    assert_eq!(report.downloaded, 1);
    assert!(report.changed);
    let phone = b.0.context_by_name("desk").unwrap().unwrap();
    b.0.create_todo(NewTodo::new("from the phone", phone.id), now())
        .unwrap();
    b.1.sync(&mut b.0, &mut drive_b, now()).unwrap();

    // Make A's access token stale: the next request is refused once, then
    // retried with a new token.
    fake.lock().unwrap().access = "expired".into();
    let report = a.1.sync(&mut a.0, &mut drive_a, now()).unwrap();
    assert_eq!(report.downloaded, 1);
    assert_eq!(a.0.sync_snapshot().unwrap(), b.0.sync_snapshot().unwrap());

    let fake = fake.lock().unwrap();
    assert_eq!(fake.files.len(), 2, "one file per device");
    assert!(
        fake.files
            .values()
            .all(|(name, parent, _)| parent == "appDataFolder" && name.ends_with(".automerge"))
    );
    assert!(fake.requests.iter().any(|r| r.starts_with("PATCH")));
    drop(fake);

    let _ = std::fs::remove_dir_all(dir_a);
    let _ = std::fs::remove_dir_all(dir_b);
}

#[test]
fn a_revoked_account_reports_not_signed_in() {
    let (_fake, client) = start_fake();
    let mut drive = DriveRemote::new(
        client,
        Account {
            refresh_token: "revoked".into(),
            email: String::new(),
        },
    );
    assert!(matches!(
        drive.list(),
        Err(tracks_sync::SyncError::NotSignedIn)
    ));
}
