//! Google sign-in and Google Drive as a [`Remote`].
//!
//! Sign-in is OAuth 2.0 for installed apps: the browser shows Google's consent
//! page and redirects to a one-shot server on the loopback interface, and PKCE
//! ties the code it brings back to this process. The only scope asked for is
//! `drive.appdata`: a hidden folder private to this app, and nothing else in
//! the user's Drive.
//!
//! The account (its refresh token) is kept in the sync folder, readable only by
//! the user.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::http::Response;

use crate::files::read_optional;
use crate::remote::{Remote, RemoteFile, is_document_name};
use crate::{Result, SyncError};

pub const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
const ACCOUNT_FILE: &str = "google-account.json";
/// Documents are a few megabytes; this is far past any real one.
const MAX_DOCUMENT: u64 = 256 * 1024 * 1024;

/// Where the Google APIs are. Tests point these at a fake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    /// The Drive v3 `files` collection.
    pub files: String,
    /// The Drive v3 upload endpoint for `files`.
    pub upload: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            files: "https://www.googleapis.com/drive/v3/files".into(),
            upload: "https://www.googleapis.com/upload/drive/v3/files".into(),
        }
    }
}

/// The app's OAuth client, from the Google Cloud console ("Desktop app"
/// type). For an installed app the secret is not secret, Google says so; PKCE
/// is what protects the sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleClient {
    pub client_id: String,
    pub client_secret: String,
    pub endpoints: Endpoints,
}

impl GoogleClient {
    pub fn new(client_id: impl Into<String>, client_secret: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            endpoints: Endpoints::default(),
        }
    }

    /// The client from `TRACKS_GOOGLE_CLIENT_ID` and `TRACKS_GOOGLE_CLIENT_SECRET`
    /// in the environment, or else as they were when the app was built. `None`
    /// if neither has them: this build cannot use Google Drive.
    pub fn from_env() -> Option<Self> {
        let pick = |name: &str, built: Option<&str>| {
            std::env::var(name)
                .ok()
                .or(built.map(str::to_owned))
                .filter(|v| !v.trim().is_empty())
        };
        Some(Self::new(
            pick(
                "TRACKS_GOOGLE_CLIENT_ID",
                option_env!("TRACKS_GOOGLE_CLIENT_ID"),
            )?,
            pick(
                "TRACKS_GOOGLE_CLIENT_SECRET",
                option_env!("TRACKS_GOOGLE_CLIENT_SECRET"),
            )?,
        ))
    }
}

/// A signed-in Google account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub refresh_token: String,
    /// For display; empty if Google did not say.
    pub email: String,
}

impl Account {
    /// The account saved in the sync folder `dir`, if any.
    pub fn load(dir: &Path) -> Result<Option<Account>> {
        let Some(bytes) = read_optional(&dir.join(ACCOUNT_FILE))? else {
            return Ok(None);
        };
        let json: Json = serde_json::from_slice(&bytes)
            .map_err(|e| SyncError::Remote(format!("{ACCOUNT_FILE}: {e}")))?;
        Ok(json["refresh_token"].as_str().map(|token| Account {
            refresh_token: token.to_owned(),
            email: json["email"].as_str().unwrap_or_default().to_owned(),
        }))
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)
            .map_err(SyncError::io(format!("creating {}", dir.display())))?;
        let json = json!({ "refresh_token": self.refresh_token, "email": self.email });
        write_private(&dir.join(ACCOUNT_FILE), json.to_string().as_bytes())
    }

    /// Sign out on this device: forget the account. Revoking the app's access
    /// altogether is done in the Google account settings.
    pub fn forget(dir: &Path) -> Result<()> {
        match std::fs::remove_file(dir.join(ACCOUNT_FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(SyncError::io("forgetting the Google account")(e))
            }
            _ => Ok(()),
        }
    }
}

/// Write a file only the user can read.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let name = path.display().to_string();
    let mut file = options
        .open(&tmp)
        .map_err(SyncError::io(format!("writing {name}")))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(SyncError::io(format!("writing {name}")))?;
    std::fs::rename(&tmp, path).map_err(SyncError::io(format!("replacing {name}")))
}

fn agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .into()
}

fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the system random number generator works");
    URL_SAFE_NO_PAD.encode(buf)
}

/// The PKCE S256 challenge for a verifier (RFC 7636).
pub(crate) fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn decode(text: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(hi), Some(lo)) => {
                    out.push(hi << 4 | lo);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('=').or(Some((pair, ""))))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

fn read_json(response: &mut Response<ureq::Body>) -> Result<Json> {
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| SyncError::Remote(format!("reading Google's reply: {e}")))?;
    serde_json::from_str(&text).map_err(|e| SyncError::Remote(format!("Google's reply: {e}")))
}

fn network(e: ureq::Error) -> SyncError {
    SyncError::Remote(format!("cannot reach Google: {e}"))
}

/// Google's explanation of a failed request.
fn failure(what: &str, response: &mut Response<ureq::Body>) -> SyncError {
    let status = response.status().as_u16();
    let detail = read_json(response).ok().and_then(|json| {
        json["error"]["message"]
            .as_str()
            .or(json["error_description"].as_str())
            .or(json["error"].as_str())
            .map(str::to_owned)
    });
    SyncError::Remote(match detail {
        Some(detail) => format!("{what} failed ({status}): {detail}"),
        None => format!("{what} failed ({status})"),
    })
}

/// A sign-in in progress: show [`SignIn::url`] in a browser, then call
/// [`SignIn::finish`] to wait for Google to send the browser back.
pub struct SignIn {
    url: String,
    listener: TcpListener,
    redirect_uri: String,
    verifier: String,
    state: String,
}

impl SignIn {
    pub fn start(client: &GoogleClient) -> Result<SignIn> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(SyncError::io("opening a port for the sign-in"))?;
        let port = listener
            .local_addr()
            .map_err(SyncError::io("opening a port for the sign-in"))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}");
        let verifier = random_token(48);
        let state = random_token(16);
        let params = [
            ("client_id", client.client_id.as_str()),
            ("redirect_uri", &redirect_uri),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("code_challenge", &pkce_challenge(&verifier)),
            ("code_challenge_method", "S256"),
            ("state", &state),
            // A refresh token, so sync keeps working without signing in again.
            ("access_type", "offline"),
            ("prompt", "consent"),
        ];
        let query: Vec<String> = params
            .iter()
            .map(|(k, v)| format!("{k}={}", encode(v)))
            .collect();
        let url = format!("{}?{}", client.endpoints.authorize, query.join("&"));
        Ok(SignIn {
            url,
            listener,
            redirect_uri,
            verifier,
            state,
        })
    }

    /// The page to open in the user's browser.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Wait for the browser to come back, then trade the code for an account.
    /// Gives up after `timeout`, or as soon as `cancel` is set.
    pub fn finish(
        self,
        client: &GoogleClient,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Account> {
        let code = self.wait_for_code(timeout, cancel)?;
        let mut response = agent()
            .post(&client.endpoints.token)
            .send_form([
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("client_id", client.client_id.as_str()),
                ("client_secret", client.client_secret.as_str()),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("code_verifier", self.verifier.as_str()),
            ])
            .map_err(network)?;
        if !response.status().is_success() {
            return Err(failure("Signing in", &mut response));
        }
        let json = read_json(&mut response)?;
        let refresh_token = json["refresh_token"]
            .as_str()
            .ok_or_else(|| SyncError::Remote("Google sent no refresh token".into()))?
            .to_owned();
        let mut account = Account {
            refresh_token,
            email: String::new(),
        };
        if let Some(access) = json["access_token"].as_str() {
            account.email = fetch_email(&client.endpoints, access).unwrap_or_default();
        }
        Ok(account)
    }

    fn wait_for_code(&self, timeout: Duration, cancel: &AtomicBool) -> Result<String> {
        self.listener
            .set_nonblocking(true)
            .map_err(SyncError::io("waiting for the sign-in"))?;
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(SyncError::Remote("sign-in cancelled".into()));
            }
            if Instant::now() > deadline {
                return Err(SyncError::Remote("sign-in timed out".into()));
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(result) = self.handle(stream) {
                        return result;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(SyncError::io("waiting for the sign-in")(e)),
            }
        }
    }

    /// Answer one request to the loopback server. `None` for requests that are
    /// not the redirect, such as the browser asking for a favicon.
    fn handle(&self, mut stream: TcpStream) -> Option<Result<String>> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).ok()?;
        let target = line.split_whitespace().nth(1)?;
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != "/" {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return None;
        }
        let params = parse_query(query);
        let result = if params.get("state") != Some(&self.state) {
            Err(SyncError::Remote(
                "the sign-in reply did not match the request".into(),
            ))
        } else if let Some(code) = params.get("code") {
            Ok(code.clone())
        } else {
            let reason = params.get("error").map_or("no code", String::as_str);
            Err(SyncError::Remote(format!("sign-in refused: {reason}")))
        };
        let message = match &result {
            Ok(_) => "Tracks is connected to Google Drive. You can close this tab.",
            Err(_) => {
                "Tracks could not connect to Google Drive. You can close this tab and try again."
            }
        };
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>Tracks</title>\
             <body style=\"font:16px system-ui;margin:3em\"><p>{message}</p>"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        Some(result)
    }
}

/// The signed-in account's address, for showing who is signed in.
pub fn fetch_email(endpoints: &Endpoints, access_token: &str) -> Option<String> {
    let about = endpoints.files.trim_end_matches("/files");
    let mut response = agent()
        .get(format!("{about}/about"))
        .query("fields", "user(emailAddress)")
        .header("Authorization", format!("Bearer {access_token}"))
        .call()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    read_json(&mut response).ok()?["user"]["emailAddress"]
        .as_str()
        .map(str::to_owned)
}

/// Where a [`DriveRemote`] gets its access tokens.
pub trait TokenSource: Send {
    /// A token good for the `drive.appdata` scope, and how long it lasts.
    /// [`SyncError::NotSignedIn`] if the user has to sign in again.
    fn access_token(&mut self) -> Result<(String, Duration)>;
}

/// Tokens from a refresh token, on the desktop.
struct RefreshTokens {
    client: GoogleClient,
    account: Account,
    agent: Agent,
}

impl TokenSource for RefreshTokens {
    fn access_token(&mut self) -> Result<(String, Duration)> {
        let mut response = self
            .agent
            .post(&self.client.endpoints.token)
            .send_form([
                ("grant_type", "refresh_token"),
                ("refresh_token", self.account.refresh_token.as_str()),
                ("client_id", self.client.client_id.as_str()),
                ("client_secret", self.client.client_secret.as_str()),
            ])
            .map_err(network)?;
        if response.status().as_u16() == 400 || response.status().as_u16() == 401 {
            let json = read_json(&mut response).unwrap_or_default();
            if json["error"].as_str() == Some("invalid_grant") {
                // Revoked, expired, or the password changed.
                return Err(SyncError::NotSignedIn);
            }
            return Err(SyncError::Remote(format!(
                "Google refused the sign-in: {}",
                json["error_description"]
                    .as_str()
                    .unwrap_or("no reason given")
            )));
        }
        if !response.status().is_success() {
            return Err(failure("Refreshing the sign-in", &mut response));
        }
        let json = read_json(&mut response)?;
        let token = json["access_token"]
            .as_str()
            .ok_or_else(|| SyncError::Remote("Google sent no access token".into()))?
            .to_owned();
        let lifetime = json["expires_in"].as_u64().unwrap_or(3600);
        Ok((token, Duration::from_secs(lifetime)))
    }
}

/// Google Drive's app data folder as a [`Remote`].
pub struct DriveRemote {
    endpoints: Endpoints,
    tokens: Box<dyn TokenSource>,
    agent: Agent,
    access: Option<(String, Instant)>,
    /// File name → Drive file id, from the last listing.
    ids: HashMap<String, String>,
}

impl DriveRemote {
    /// Drive for a desktop sign-in: tokens from the account's refresh token.
    pub fn new(client: GoogleClient, account: Account) -> Self {
        let endpoints = client.endpoints.clone();
        Self::with_tokens(
            endpoints,
            Box::new(RefreshTokens {
                client,
                account,
                agent: agent(),
            }),
        )
    }

    /// Drive with tokens from elsewhere, such as Android's own Google sign-in.
    pub fn with_tokens(endpoints: Endpoints, tokens: Box<dyn TokenSource>) -> Self {
        Self {
            endpoints,
            tokens,
            agent: agent(),
            access: None,
            ids: HashMap::new(),
        }
    }

    fn access_token(&mut self) -> Result<String> {
        if let Some((token, expires)) = &self.access
            && Instant::now() < *expires
        {
            return Ok(token.clone());
        }
        let (token, lifetime) = self.tokens.access_token()?;
        // Renew a minute early rather than have a request fail.
        let expires = Instant::now() + lifetime.saturating_sub(Duration::from_secs(60));
        self.access = Some((token.clone(), expires));
        Ok(token)
    }

    /// Send a request with a fresh token, once more with a new token if Google
    /// says the first was no good.
    fn send(
        &mut self,
        what: &str,
        request: impl Fn(&Agent, &str) -> std::result::Result<Response<ureq::Body>, ureq::Error>,
    ) -> Result<Response<ureq::Body>> {
        for attempt in 0..2 {
            let token = self.access_token()?;
            let mut response = request(&self.agent, &format!("Bearer {token}")).map_err(network)?;
            if response.status().as_u16() == 401 && attempt == 0 {
                self.access = None;
                continue;
            }
            if !response.status().is_success() {
                return Err(failure(what, &mut response));
            }
            return Ok(response);
        }
        unreachable!("the loop returns on its second pass")
    }
}

/// A multipart/related body: the file's metadata, then its content.
pub(crate) fn multipart(boundary: &str, metadata: &Json, content: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(content.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n\
             --{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

impl Remote for DriveRemote {
    fn list(&mut self) -> Result<Vec<RemoteFile>> {
        let mut files = Vec::new();
        let mut ids = HashMap::new();
        let mut page: Option<String> = None;
        let url = self.endpoints.files.clone();
        loop {
            let page_token = page.clone();
            let mut response = self.send("Listing the sync files", |agent, auth| {
                let mut request = agent
                    .get(&url)
                    .query("spaces", "appDataFolder")
                    .query("pageSize", "1000")
                    .query(
                        "fields",
                        "nextPageToken,files(id,name,md5Checksum,modifiedTime)",
                    )
                    .header("Authorization", auth);
                if let Some(token) = &page_token {
                    request = request.query("pageToken", token);
                }
                request.call()
            })?;
            let json = read_json(&mut response)?;
            for file in json["files"].as_array().into_iter().flatten() {
                let (Some(id), Some(name)) = (file["id"].as_str(), file["name"].as_str()) else {
                    continue;
                };
                if !is_document_name(name) || ids.contains_key(name) {
                    continue;
                }
                let version = file["md5Checksum"]
                    .as_str()
                    .or(file["modifiedTime"].as_str())
                    .unwrap_or_default();
                ids.insert(name.to_owned(), id.to_owned());
                files.push(RemoteFile {
                    name: name.to_owned(),
                    version: version.to_owned(),
                });
            }
            page = json["nextPageToken"].as_str().map(str::to_owned);
            if page.is_none() {
                break;
            }
        }
        self.ids = ids;
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(files)
    }

    fn download(&mut self, name: &str) -> Result<Vec<u8>> {
        if !self.ids.contains_key(name) {
            self.list()?;
        }
        let id = self
            .ids
            .get(name)
            .cloned()
            .ok_or_else(|| SyncError::Remote(format!("{name} is not in Google Drive")))?;
        let url = format!("{}/{id}", self.endpoints.files);
        let mut response = self.send(&format!("Downloading {name}"), |agent, auth| {
            agent
                .get(&url)
                .query("alt", "media")
                .header("Authorization", auth)
                .call()
        })?;
        response
            .body_mut()
            .with_config()
            .limit(MAX_DOCUMENT)
            .read_to_vec()
            .map_err(|e| SyncError::Remote(format!("downloading {name}: {e}")))
    }

    fn upload(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        if !self.ids.contains_key(name) {
            self.list()?;
        }
        match self.ids.get(name).cloned() {
            Some(id) => {
                let url = format!("{}/{id}", self.endpoints.upload);
                self.send(&format!("Uploading {name}"), |agent, auth| {
                    agent
                        .patch(&url)
                        .query("uploadType", "media")
                        .header("Authorization", auth)
                        .header("Content-Type", "application/octet-stream")
                        .send(bytes)
                })?;
            }
            None => {
                let boundary = format!("tracks-{}", random_token(12));
                let metadata = json!({ "name": name, "parents": ["appDataFolder"] });
                let body = multipart(&boundary, &metadata, bytes);
                let url = self.endpoints.upload.clone();
                let mut response = self.send(&format!("Uploading {name}"), |agent, auth| {
                    agent
                        .post(&url)
                        .query("uploadType", "multipart")
                        .query("fields", "id")
                        .header("Authorization", auth)
                        .header(
                            "Content-Type",
                            format!("multipart/related; boundary={boundary}"),
                        )
                        .send(&body[..])
                })?;
                if let Some(id) = read_json(&mut response)?["id"].as_str() {
                    self.ids.insert(name.to_owned(), id.to_owned());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_the_rfc_example() {
        // RFC 7636, appendix B.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn query_strings_round_trip() {
        let text = "a b/c?d=e&f";
        assert_eq!(decode(&encode(text)), text);
        let params = parse_query("code=4%2F0Ab&state=xyz&scope=a+b");
        assert_eq!(params["code"], "4/0Ab");
        assert_eq!(params["scope"], "a b");
        assert_eq!(decode("100%"), "100%");
    }

    #[test]
    fn the_sign_in_url_asks_only_for_app_data() {
        let client = GoogleClient::new("id-1", "secret");
        let sign_in = SignIn::start(&client).unwrap();
        let (_, query) = sign_in.url().split_once('?').unwrap();
        let params = parse_query(query);
        assert_eq!(params["scope"], SCOPE);
        assert_eq!(params["client_id"], "id-1");
        assert_eq!(params["code_challenge_method"], "S256");
        assert!(params["redirect_uri"].starts_with("http://127.0.0.1:"));
        assert!(!sign_in.url().contains("secret"));
    }

    #[test]
    fn the_account_file_is_private() {
        let dir = std::env::temp_dir().join(format!("tracks-account-{}", std::process::id()));
        let account = Account {
            refresh_token: "r".into(),
            email: "a@example.com".into(),
        };
        account.save(&dir).unwrap();
        assert_eq!(Account::load(&dir).unwrap(), Some(account));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(ACCOUNT_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        Account::forget(&dir).unwrap();
        assert_eq!(Account::load(&dir).unwrap(), None);
        Account::forget(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
