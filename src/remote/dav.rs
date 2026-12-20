// SPDX-License-Identifier: MPL-2.0
//! WebDAV responses are data. Never follow a server-supplied link with credentials.
use super::{valid_name, Client, Config, Entry, MAX_ENTRIES};
use percent_encoding::percent_decode_str;
use reqwest::{
    blocking::{Body, Client as Http, RequestBuilder, Response},
    redirect::Policy,
    Method, StatusCode, Url,
};
use std::{
    collections::HashSet,
    io::{self, Read, Write},
    sync::mpsc,
    time::Duration,
};

const LIMIT: u64 = 8 * 1024 * 1024;
const PROPS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>"#;

fn client(origin: &Url) -> Result<Http, String> {
    let mut builder = Http::builder();
    if matches!(origin.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        builder = builder.no_proxy();
    }
    builder
        .use_rustls_tls()
        .redirect(Policy::none())
        .referer(false)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| "Could not initialize WebDAV TLS.".to_owned())
}
fn send(request: RequestBuilder) -> Result<Response, String> {
    let response = request.send().map_err(|e| {
        if e.is_timeout() {
            "WebDAV request timed out."
        } else {
            "WebDAV connection failed. Check the address, network and TLS certificate."
        }
    })?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    Err(match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            "WebDAV access denied. Check credentials and permissions.".into()
        }
        StatusCode::NOT_FOUND => "WebDAV path not found.".into(),
        StatusCode::PRECONDITION_FAILED => "An item with that name already exists.".into(),
        _ if status.is_redirection() => {
            "WebDAV redirects are disabled. Enter the final URL directly.".into()
        }
        _ => format!("WebDAV returned HTTP {}.", status.as_u16()),
    })
}

fn decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'%'
            && !bytes
                .get(i + 1..i + 3)
                .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
        {
            return None;
        }
    }
    let s = percent_decode_str(segment).decode_utf8().ok()?;
    if matches!(s.as_ref(), "" | "." | "..")
        || s.contains(['/', '\\'])
        || s.chars().any(char::is_control)
    {
        return None;
    }
    Some(s.into_owned())
}
fn parts(url: &Url) -> Option<Vec<String>> {
    let path = url.path().strip_prefix('/')?.trim_end_matches('/');
    if path.is_empty() {
        Some(vec![])
    } else {
        path.split('/').map(decode).collect()
    }
}
fn clean(url: &Url) -> bool {
    url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.query().is_none()
}
fn child(base: &Url, parent: &[String], href: &str) -> Option<String> {
    if href.starts_with("//") || href.contains('\\') || href.chars().any(char::is_control) {
        return None;
    }
    // URL parsers normalize dot segments; reject them before normalization.
    let raw = href
        .split_once("://")
        .map_or(href, |(_, v)| v.split_once('/').map_or("", |(_, p)| p));
    if raw
        .split('/')
        .filter(|v| !v.is_empty())
        .any(|s| decode(s).is_none())
    {
        return None;
    }
    let url = base.join(href).ok()?;
    if !clean(&url) || url.origin() != base.origin() {
        return None;
    }
    let mut path = parts(&url)?;
    let name = path.pop()?;
    (path == parent).then_some(name)
}

fn prop<'a, 'b>(node: roxmltree::Node<'a, 'b>, name: &str) -> Option<roxmltree::Node<'a, 'b>> {
    node.children().find(|c| c.has_tag_name(("DAV:", name)))
}
fn ok(node: roxmltree::Node<'_, '_>) -> bool {
    prop(node, "status")
        .and_then(|v| v.text())
        .and_then(|v| v.split_whitespace().nth(1))
        == Some("200")
}

struct Dav {
    http: Http,
    origin: Url,
    root: String,
    user: String,
    password: zeroize::Zeroizing<String>,
}

pub(super) fn connect(config: &Config, password: &str) -> Result<Box<dyn Client>, String> {
    let host = config.host.trim();
    if host.is_empty()
        || host.contains(['/', '\\', '@', '#', '?', '%'])
        || host.chars().any(char::is_whitespace)
        || host.chars().any(char::is_control)
        || config.port == 0
    {
        return Err("Invalid WebDAV host or port.".into());
    }
    if config.user.contains(':')
        || config.user.chars().any(char::is_control)
        || (config.user.is_empty() && !password.is_empty())
    {
        return Err("Invalid WebDAV username.".into());
    }
    let scheme = if config.secure { "https" } else { "http" };
    let authority = if let Ok(address) = host.parse::<std::net::Ipv6Addr>() {
        format!("[{address}]")
    } else {
        host.to_owned()
    };
    let origin = Url::parse(&format!("{scheme}://{authority}:{}/", config.port))
        .map_err(|_| "Invalid WebDAV address.")?;
    if !clean(&origin)
        || origin.port_or_known_default() != Some(config.port)
        || origin.path() != "/"
    {
        return Err("Invalid WebDAV address.".into());
    }
    let dav = Dav {
        http: client(&origin)?,
        origin,
        root: config.root.trim_end_matches('/').to_owned(),
        user: config.user.clone(),
        password: zeroize::Zeroizing::new(password.into()),
    };
    dav.url(&config.root, true)?;
    Ok(Box::new(dav))
}

impl Dav {
    fn url(&self, path: &str, folder: bool) -> Result<Url, String> {
        let p = path.trim_end_matches('/');
        if !path.starts_with('/')
            || path.contains("//")
            || !(p == self.root
                || p.strip_prefix(&self.root)
                    .is_some_and(|s| s.starts_with('/')))
        {
            return Err("Outside the configured WebDAV folder.".into());
        }
        let mut target = self.origin.clone();
        if !p.is_empty() {
            let mut segments = target
                .path_segments_mut()
                .map_err(|_| "Invalid WebDAV address.")?;
            segments.clear();
            for name in p[1..].split('/') {
                if !valid_name(name) || matches!(name, "" | "." | "..") || name.contains('\\') {
                    return Err("Unsupported WebDAV path component.".into());
                }
                segments.push(name);
            }
            if folder {
                segments.push("");
            }
        }
        Ok(target)
    }
    fn request(
        &self,
        method: &'static [u8],
        path: &str,
        dir: bool,
    ) -> Result<RequestBuilder, String> {
        if method != b"PROPFIND" && path.trim_end_matches('/') == self.root {
            return Err("Select an item inside the WebDAV root.".into());
        }
        let url = self.url(path, dir)?;
        let mut request = self.http.request(
            Method::from_bytes(method).map_err(|_| "Invalid WebDAV method.")?,
            url,
        );
        if !self.user.is_empty() {
            request = request.basic_auth(&self.user, Some(self.password.as_str()));
        }
        Ok(request)
    }
    fn list_inner(&self, path: &str, inspect: Option<bool>) -> Result<Vec<Entry>, String> {
        let dir = inspect.unwrap_or(true);
        let base = self.url(path, dir)?;
        let request = self
            .request(b"PROPFIND", path, dir)?
            .header("Depth", if dir { "1" } else { "0" })
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(PROPS);
        let response = send(request)?;
        if response.status() != StatusCode::MULTI_STATUS {
            return Err("Expected a WebDAV multistatus response.".into());
        }
        let mut bytes = Vec::new();
        response
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "WebDAV listing was interrupted.")?;
        if bytes.len() as u64 > LIMIT {
            return Err("WebDAV listing exceeds 8 MiB.".into());
        }
        let xml = std::str::from_utf8(&bytes).map_err(|_| "WebDAV returned non-UTF-8 XML.")?;
        listing(&base, xml, inspect)
    }
}

fn listing(base: &Url, xml: &str, inspect: Option<bool>) -> Result<Vec<Entry>, String> {
    let require_empty = inspect.is_some();
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 500_000,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, opts)
        .map_err(|_| "Invalid or oversized WebDAV XML.")?;
    let root = doc.root_element();
    if !root.has_tag_name(("DAV:", "multistatus")) {
        return Err("Invalid WebDAV response.".into());
    }
    let parent = parts(base).ok_or("Invalid folder path.")?;
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut has_parent = false;
    for r in root.children().filter(|n| n.is_element()) {
        if !r.has_tag_name(("DAV:", "response")) {
            if require_empty {
                return Err("Cannot verify that the folder is empty.".into());
            }
            continue;
        }
        let href = prop(r, "href")
            .and_then(|v| v.text())
            .ok_or("Missing WebDAV path.")?;
        let mut dir = None;
        let mut size = None;
        for s in r
            .children()
            .filter(|n| n.has_tag_name(("DAV:", "propstat")) && ok(*n))
        {
            let Some(p) = prop(s, "prop") else {
                continue;
            };
            if let Some(t) = prop(p, "resourcetype") {
                dir = Some(prop(t, "collection").is_some());
            }
            if let Some(length) = prop(p, "getcontentlength").and_then(|v| v.text()) {
                size = length.trim().parse::<u64>().ok();
            }
        }
        if base.join(href).is_ok_and(|url| {
            url.origin() == base.origin() && clean(&url) && parts(&url).as_ref() == Some(&parent)
        }) {
            if dir != Some(inspect.unwrap_or(true)) || has_parent {
                return Err("WebDAV resource type changed or could not be verified.".into());
            }
            has_parent = true;
            continue;
        }
        if require_empty {
            return Err("Folder is not empty or its contents could not be verified.".into());
        }
        let Some(name) = child(base, &parent, href) else {
            continue;
        };
        if !valid_name(&name) || !seen.insert(name.clone()) {
            return Err("Unsafe or duplicate WebDAV entry.".into());
        }
        if items.len() >= MAX_ENTRIES {
            return Err("Too many WebDAV entries.".into());
        }
        let dir = dir.ok_or("WebDAV omitted resource type or denied access.")?;
        items.push(Entry {
            name,
            dir,
            size: if dir { None } else { size },
        });
    }
    if !has_parent {
        return Err("WebDAV did not confirm the requested folder.".into());
    }
    Ok(items)
}

fn mutation(request: RequestBuilder) -> Result<(), String> {
    match send(request)?.status() {
        StatusCode::CREATED | StatusCode::NO_CONTENT | StatusCode::OK => Ok(()),
        status => Err(format!(
            "WebDAV returned HTTP {}. Refresh before retrying.",
            status.as_u16()
        )),
    }
}

// reqwest's blocking body owns its reader. This bounded pipe allows the UI
// worker to stream from a borrowed file without buffering the whole upload.
struct Pipe {
    rx: mpsc::Receiver<Vec<u8>>,
    chunk: io::Cursor<Vec<u8>>,
}
impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.chunk.position() as usize == self.chunk.get_ref().len() {
            self.chunk = io::Cursor::new(self.rx.recv().map_err(|_| io::ErrorKind::UnexpectedEof)?);
        }
        self.chunk.read(buf)
    }
}
impl Client for Dav {
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        self.list_inner(path, None)
    }
    fn download(&mut self, path: &str, out: &mut dyn Write) -> Result<(), String> {
        let mut response = send(self.request(b"GET", path, false)?)?;
        if response.status() != StatusCode::OK {
            return Err("Expected a complete WebDAV file.".into());
        }
        let len = response.content_length();
        let copied = io::copy(&mut response, out)
            .map_err(|_| "WebDAV download interrupted or output unavailable.")?;
        if len.is_some_and(|n| n != copied) {
            return Err("Incomplete WebDAV download.".into());
        }
        Ok(())
    }
    fn upload(&mut self, path: &str, input: &mut dyn Read, len: u64) -> Result<(), String> {
        let request = self
            .request(b"PUT", path, false)?
            .header("If-None-Match", "*");
        if len == 0 {
            return mutation(request.body(Vec::new()));
        }
        let (tx, rx) = mpsc::sync_channel(2);
        let body = Body::sized(
            Pipe {
                rx,
                chunk: io::Cursor::new(Vec::new()),
            }
            .take(len),
            len,
        );
        std::thread::scope(|scope| {
            let run = std::thread::Builder::new()
                .name("orbit-dav-upload".into())
                .spawn_scoped(scope, move || mutation(request.body(body)))
                .map_err(|_| "Cannot start WebDAV upload.")?;
            let mut remaining = len;
            while remaining > 0 {
                let mut part = vec![0; remaining.min(64 * 1024) as usize];
                if input.read_exact(&mut part).is_err() {
                    break;
                }
                let n = part.len();
                if tx.send(part).is_err() {
                    break;
                }
                remaining -= n as u64;
            }
            drop(tx);
            run.join().map_err(|_| "WebDAV upload interrupted.")??;
            if remaining > 0 {
                return Err("Incomplete WebDAV upload. Refresh before retrying.".into());
            }
            Ok(())
        })
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        mutation(
            self.request(b"MKCOL", path, true)?
                .header("If-None-Match", "*"),
        )
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        if to.trim_end_matches('/') == self.root {
            return Err("Cannot replace the WebDAV root.".into());
        }
        let target = self.url(to, false)?;
        mutation(
            self.request(b"MOVE", from, false)?
                .header("Destination", target.as_str())
                .header("Overwrite", "F"),
        )
    }
    fn delete(&mut self, path: &str, dir: bool) -> Result<(), String> {
        self.list_inner(path, Some(dir))?;
        mutation(self.request(b"DELETE", path, dir)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };
    const SELF: &str = r#"<d:response><d:href>/files/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#;
    fn xml(extra: &str) -> String {
        format!(r#"<d:multistatus xmlns:d="DAV:">{SELF}{extra}</d:multistatus>"#)
    }
    fn entry(href: &str) -> String {
        format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>3</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
    }
    #[test]
    fn dav_direct_children_only_and_no_entities() {
        let url = Url::parse("https://example.test/files/").unwrap();
        let parent = parts(&url).unwrap();
        for href in [
            "https://other.invalid/files/escaped",
            "http://example.test/files/down",
            "//evil/path",
            "/files/a/b",
            "/files/../files/secret",
            "/files/%2E%2E",
            "/files/f%2Fb",
            "/files/a%5Cb",
            "/files/value?x=y",
            "/files/%ZZ",
        ] {
            assert!(child(&url, &parent, href).is_none(), "{href}");
            assert!(listing(&url, &xml(&entry(href)), Some(true)).is_err());
        }
        let rows = listing(&url, &xml(&entry("/files/hello%20%E2%98%83")), None).unwrap();
        assert_eq!(rows[0].name, "hello ☃");
        assert!(listing(&url, "<!DOCTYPE x [<!ENTITY x 'test'>]><x>&x;</x>", None).is_err());
        assert!(listing(&url, &xml(""), Some(true)).is_ok());
        assert!(listing(&url, &xml(""), Some(false)).is_err());
    }

    #[test]
    fn https_requires_trust_and_downloads_over_verified_tls() {
        use rustls::{pki_types::PrivatePkcs8KeyDer, ServerConfig, ServerConnection, StreamOwned};
        use std::sync::Arc;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let pair = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let root = reqwest::Certificate::from_der(pair.cert.der().as_ref()).unwrap();
        let key = PrivatePkcs8KeyDer::from(pair.key_pair.serialize_der());
        // The loopback server mirrors reqwest's configured ring provider.
        // rustls 0.23.48 deprecated it for lacking post-quantum suites.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![pair.cert.der().clone()], key.into())
                .unwrap(),
        );
        let worker = std::thread::spawn(move || {
            for trusted in [false, true] {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(8)))
                    .unwrap();
                let conn = ServerConnection::new(tls.clone()).unwrap();
                let mut reader = BufReader::new(StreamOwned::new(conn, stream));
                let mut line = String::new();
                let first = reader.read_line(&mut line);
                if !trusted {
                    assert!(first.is_err() || first.unwrap() == 0);
                    continue;
                }
                first.unwrap();
                assert_eq!(line.trim(), "GET /files/sample HTTP/1.1");
                let mut authenticated = false;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    authenticated |= line
                        .to_ascii_lowercase()
                        .starts_with("authorization: basic ");
                }
                assert!(authenticated);
                let io = reader.get_mut();
                io.write_all(
                    b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\nOrbit",
                )
                .unwrap();
                io.conn.send_close_notify();
                io.flush().unwrap();
            }
        });
        let config = Config {
            host: "127.0.0.1".into(),
            port,
            user: "guest".into(),
            secure: true,
            root: "/files".into(),
            ..Default::default()
        };
        let mut out = Vec::new();
        assert!(connect(&config, "synthetic")
            .unwrap()
            .download("/files/sample", &mut out)
            .is_err());
        assert!(out.is_empty());
        // Trust only this ephemeral certificate in this test client. No system
        // roots, hostname checks, or production verification settings change.
        let mut trusted = Dav {
            http: Http::builder()
                .use_rustls_tls()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(Duration::from_secs(8))
                .tls_built_in_root_certs(false)
                .add_root_certificate(root)
                .build()
                .unwrap(),
            origin: Url::parse(&format!("https://127.0.0.1:{port}/")).unwrap(),
            root: config.root,
            user: config.user,
            password: zeroize::Zeroizing::new("synthetic".into()),
        };
        trusted.download("/files/sample", &mut out).unwrap();
        assert_eq!(out, b"Orbit");
        worker.join().unwrap();
    }

    #[test]
    fn secure_dav_refuses_cleartext_without_sending_authorization() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = Config {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            user: "guest".into(),
            secure: true,
            root: "/".into(),
            ..Default::default()
        };
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(8)))
                .unwrap();
            let mut prefix = [0; 5];
            stream.read_exact(&mut prefix).unwrap();
            assert_eq!(prefix[0], 22, "expected TLS handshake");
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        });
        let mut client = connect(&config, "synthetic").unwrap();
        let error = client.list("/").unwrap_err();
        assert!(error.contains("TLS") && !error.contains("synthetic"));
        worker.join().unwrap();
    }

    #[test]
    fn dav_loopback_methods_and_redirect_protection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = Config {
            host: "127.0.0.1".into(),
            port,
            user: "a".into(),
            secure: false,
            root: "/files".into(),
            ..Default::default()
        };
        let worker = std::thread::spawn(move || {
            for (method, path, status) in [
                ("PROPFIND", "/files/", "207 Multi-Status"),
                ("GET", "/files/a%20b", "200 OK"),
                ("PUT", "/files/out", "201 Created"),
                ("MKCOL", "/files/new/", "201 Created"),
                ("MOVE", "/files/out", "201 Created"),
                ("PROPFIND", "/files/busy/", "207 Multi-Status"),
                ("PROPFIND", "/files/done", "207 Multi-Status"),
                ("DELETE", "/files/done", "204 No Content"),
                ("GET", "/files/old", "302 Found"),
            ] {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(8)))
                    .unwrap();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim(), format!("{method} {path} HTTP/1.1"));
                let mut length = 0;
                let mut headers = String::new();
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(len) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                        length = len.trim().parse::<usize>().unwrap();
                    }
                    headers.push_str(&line.to_ascii_lowercase());
                }
                assert!(headers.contains("authorization: basic "));
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let response = match method {
                    "PROPFIND" if path == "/files/done" => {
                        assert!(headers.contains("depth: 0"));
                        xml("")
                            .replace("/files/", path)
                            .replace("<d:collection/>", "")
                    }
                    "PROPFIND" => {
                        assert!(headers.contains("depth: 1"));
                        xml(&entry("/files/a%20b")).replace("/files/", path)
                    }
                    "PUT" => {
                        assert!(headers.contains("if-none-match: *"));
                        assert_eq!(body, vec![77; 200_000]);
                        String::new()
                    }
                    "MOVE" => {
                        assert!(headers.contains("overwrite: f"));
                        assert!(headers
                            .contains(&format!("destination: http://127.0.0.1:{port}/files/done")));
                        String::new()
                    }
                    "GET" if status.starts_with("200") => "xyz".into(),
                    _ => String::new(),
                };
                let redirect = if status.starts_with("302") {
                    "Location: /files/next\r\n"
                } else {
                    ""
                };
                write!(reader.get_mut(),"HTTP/1.1 {status}\r\nConnection: close\r\n{redirect}Content-Length: {}\r\n\r\n{response}",response.len()).unwrap();
            }
        });
        let mut client = connect(&config, "b").unwrap();
        let items = client.list("/files").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "a b");
        assert_eq!(items[0].size, Some(3));
        assert!(!items[0].dir);
        let mut out = Vec::new();
        assert!(client.download("/elsewhere", &mut out).is_err());
        assert!(client.download("/files/../escape", &mut out).is_err());
        client.download("/files/a b", &mut out).unwrap();
        assert_eq!(out, b"xyz");
        client
            .upload("/files/out", &mut &vec![77; 200_000][..], 200_000)
            .unwrap();
        client.mkdir("/files/new").unwrap();
        client.rename("/files/out", "/files/done").unwrap();
        assert!(client.delete("/files/busy", true).is_err());
        client.delete("/files/done", false).unwrap();
        assert!(client
            .download("/files/old", &mut out)
            .unwrap_err()
            .contains("redirect"));
        worker.join().unwrap();
    }
}
