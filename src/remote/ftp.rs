// SPDX-License-Identifier: MPL-2.0
use super::{valid_name, Client, Config, Entry, MAX_ENTRIES};
// Passive FTP / explicit FTPS. No implicit upgrade, redirects, host trust
// exceptions or authentication fallback. Never put a server reply in an
// error: servers can echo credentials, paths and other untrusted text.
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(12);
const MAX_REPLY: u64 = 64 * 1024;
type Outcome<T> = Result<T, String>;
fn safe(value: &str) -> bool {
    !value.is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
}
fn dial(address: SocketAddr) -> Outcome<TcpStream> {
    let s = TcpStream::connect_timeout(&address, TIMEOUT)
        .map_err(|_| "FTP connection failed or timed out.")?;
    s.set_read_timeout(Some(TIMEOUT))
        .and_then(|_| s.set_write_timeout(Some(TIMEOUT)))
        .map_err(|_| "Cannot set FTP timeout.")?;
    Ok(s)
}
#[cfg(test)]
thread_local! {
    static TEST_ROOT:std::cell::Cell<Option<rustls::pki_types::CertificateDer<'static>>>=const { std::cell::Cell::new(None) };
}
struct Tls {
    config: Arc<ClientConfig>,
    name: ServerName<'static>,
}
impl Tls {
    fn new(host: &str) -> Outcome<Self> {
        let name = ServerName::try_from(host.to_owned()).map_err(|_| "Invalid TLS hostname.")?;
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[cfg(test)]
        let roots = if let Some(cert) = TEST_ROOT.take() {
            let mut test_roots = RootCertStore::empty();
            test_roots.add(cert).unwrap();
            test_roots
        } else {
            roots
        };
        // This build explicitly selects the same ring provider as reqwest.
        // rustls 0.23.48 deprecated it for lack of post-quantum suites.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(|_| "No supported TLS protocol.")?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Self {
            config: Arc::new(config),
            name,
        })
    }
    fn secure(&self, s: TcpStream) -> Outcome<Wire> {
        let conn = ClientConnection::new(self.config.clone(), self.name.clone())
            .map_err(|_| "Cannot initialize FTPS.")?;
        let mut stream = StreamOwned::new(conn, s);
        while stream.conn.is_handshaking() {
            stream
                .conn
                .complete_io(&mut stream.sock)
                .map_err(|_| "FTPS handshake failed. Verify the hostname and certificate chain.")?;
        }
        Ok(Wire::Encrypted(Box::new(stream)))
    }
}
enum Wire {
    Plain(TcpStream),
    Encrypted(Box<StreamOwned<ClientConnection, TcpStream>>),
}
impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Encrypted(s) => s.read(buf),
        }
    }
}
impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(buf),
            Self::Encrypted(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Encrypted(s) => s.flush(),
        }
    }
}
struct Reply {
    code: u16,
    last: String,
}
fn reply(input: &mut impl BufRead) -> Outcome<Reply> {
    let mut budget = input.take(MAX_REPLY);
    let mut expected: Option<[u8; 3]> = None;
    let mut line = Vec::new();
    for _ in 0..256 {
        line.clear();
        budget
            .read_until(b'\n', &mut line)
            .map_err(|_| "FTP response unavailable or timed out.")?;
        if !line.ends_with(b"\n") {
            return Err("Incomplete or oversized FTP response.".into());
        }
        let final_line = if let Some(code) = expected {
            line.starts_with(&code) && line.get(3) == Some(&b' ')
        } else {
            if line.len() < 4 || !line[..3].iter().all(u8::is_ascii_digit) {
                return Err("Invalid FTP response.".into());
            }
            match line[3] {
                b' ' | b'\r' | b'\n' => true,
                b'-' => {
                    expected = Some([line[0], line[1], line[2]]);
                    false
                }
                _ => return Err("Invalid FTP response.".into()),
            }
        };
        if final_line {
            let last = String::from_utf8_lossy(&line).into_owned();
            let code = last[..3]
                .parse()
                .map_err(|_| "Invalid FTP response code.")?;
            return Ok(Reply { code, last });
        }
    }
    Err("FTP response has too many lines.".into())
}
impl Reply {
    fn expect(self, codes: &[u16]) -> Outcome<Self> {
        if codes.contains(&self.code) {
            Ok(self)
        } else {
            Err(format!("FTP server refused the request ({}).", self.code))
        }
    }
}

fn port(r: Reply) -> Outcome<u16> {
    let bad = "Invalid passive FTP port.";
    let inner = r
        .last
        .split_once('(')
        .and_then(|(_, part)| part.split_once(')'))
        .map(|(s, _)| s)
        .ok_or(bad)?;
    let result = match r.code {
        229 => {
            let sep = inner
                .chars()
                .next()
                .filter(|c| c.is_ascii_graphic())
                .ok_or(bad)?;
            let parts: Vec<_> = inner.split(sep).collect();
            match parts.as_slice() {
                ["", "", "", n, ""] => n.parse::<u16>().map_err(|_| bad)?,
                _ => return Err(bad.into()),
            }
        }
        227 => {
            let nums: Vec<u8> = inner
                .split(',')
                .map(|s| s.trim().parse::<u8>())
                .collect::<Result<_, _>>()
                .map_err(|_| bad)?;
            let [_, _, _, _, high, low] = nums.as_slice() else {
                return Err(bad.into());
            };
            u16::from_be_bytes([*high, *low])
        }
        _ => return Err(bad.into()),
    };
    if result < 1024 {
        return Err("Unsafe passive FTP port.".into());
    }
    Ok(result)
}
struct Session {
    control: BufReader<Wire>,
    peer: SocketAddr,
    tls: Option<Tls>,
}
impl Session {
    fn cmd(&mut self, verb: &str, arg: Option<&str>) -> Outcome<Reply> {
        let s = self.control.get_mut();
        let write = if let Some(value) = arg {
            if !safe(value) {
                return Err("Invalid FTP argument.".into());
            }
            write!(s, "{verb} {value}\r\n")
        } else {
            write!(s, "{verb}\r\n")
        };
        write
            .and_then(|_| s.flush())
            .map_err(|_| "Could not send FTP command.")?;
        reply(&mut self.control)
    }
    fn login(host: &str, port: u16, username: &str, password: &str, secure: bool) -> Outcome<Self> {
        if !safe(host) || !safe(username) || (!password.is_empty() && !safe(password)) || port == 0
        {
            return Err("Invalid FTP connection details.".into());
        }
        let s = (host, port)
            .to_socket_addrs()
            .map_err(|_| "FTP host lookup failed.")?
            .take(4)
            .find_map(|addr| dial(addr).ok())
            .ok_or("FTP connection failed.")?;
        let peer = s.peer_addr().map_err(|_| "FTP peer unavailable.")?;
        let mut session = Self {
            control: BufReader::new(Wire::Plain(s)),
            peer,
            tls: None,
        };
        reply(&mut session.control)?.expect(&[220])?;
        if secure {
            let tls = Tls::new(host)?;
            session.cmd("AUTH", Some("TLS"))?.expect(&[234])?;
            let Wire::Plain(socket) = session.control.into_inner() else {
                unreachable!()
            };
            session.control = BufReader::new(tls.secure(socket)?);
            session.tls = Some(tls);
        }
        if session
            .cmd("USER", Some(username))?
            .expect(&[230, 331])?
            .code
            == 331
        {
            if password.is_empty() {
                return Err("This server requires a password.".into());
            }
            session.cmd("PASS", Some(password))?.expect(&[230])?;
        }
        if secure {
            session.cmd("PBSZ", Some("0"))?.expect(&[200])?;
            session.cmd("PROT", Some("P"))?.expect(&[200])?;
        }
        session.cmd("TYPE", Some("I"))?.expect(&[200])?;
        Ok(session)
    }
    fn data(&mut self, verb: &str, arg: Option<&str>) -> Outcome<Wire> {
        let epsv = self.cmd("EPSV", None)?;
        let r = if self.peer.is_ipv4() && matches!(epsv.code, 500 | 501 | 502 | 504 | 522) {
            self.cmd("PASV", None)?.expect(&[227])?
        } else {
            epsv.expect(&[229])?
        };
        // Ignore the PASV address. Only the authenticated control peer may
        // supply a data endpoint, including behind a NAT.
        let mut addr = self.peer;
        addr.set_port(port(r)?);
        if addr == self.peer {
            return Err("Invalid FTP data endpoint.".into());
        }
        let data = dial(addr)?;
        self.cmd(verb, arg)?.expect(&[125, 150])?;
        match &self.tls {
            Some(t) => t.secure(data),
            None => Ok(Wire::Plain(data)),
        }
    }
    fn finish(&mut self) -> Outcome<()> {
        reply(&mut self.control)?.expect(&[226, 250])?;
        Ok(())
    }
}

fn check_path(path: &str) -> Outcome<()> {
    if !safe(path) || !path.starts_with('/') || path != "/" && !path[1..].split('/').all(valid_name)
    {
        return Err("Invalid FTP path.".into());
    }
    Ok(())
}
fn split_path(path: &str) -> Outcome<(&str, &str)> {
    check_path(path)?;
    let (parent, name) = path.rsplit_once('/').ok_or("Missing FTP path.")?;
    if !valid_name(name) {
        return Err("Expected an FTP item name.".into());
    }
    Ok((if parent.is_empty() { "/" } else { parent }, name))
}
fn entry(line: &str, machine: bool) -> Outcome<Option<Entry>> {
    let bad = "Unsupported or malformed FTP directory listing.";
    let (name, dir, size) = if machine {
        let (facts, name) = line.split_once(' ').ok_or(bad)?;
        let mut dir = None;
        let mut size = None;
        for fact in facts.split(';').filter(|v| !v.is_empty()) {
            let (field, value) = fact.split_once('=').ok_or(bad)?;
            if field.eq_ignore_ascii_case("type") {
                dir = match value.to_ascii_lowercase().as_str() {
                    "file" => Some(false),
                    "dir" => Some(true),
                    "cdir" | "pdir" => return Ok(None),
                    _ => {
                        return Err(
                            "FTP listings containing links or special files are unsupported."
                                .into(),
                        )
                    }
                }
            } else if field.eq_ignore_ascii_case("size") {
                size = value.parse().ok();
            }
        }
        (name, dir.ok_or(bad)?, size)
    } else {
        let mut rest = line.trim_start();
        if rest
            .strip_prefix("total ")
            .is_some_and(|count| count.trim().parse::<u64>().is_ok())
        {
            return Ok(None);
        }
        let mut field = || -> Outcome<&str> {
            let (first, tail) = rest.split_once(char::is_whitespace).ok_or(bad)?;
            rest = tail.trim_start();
            Ok(first)
        };
        let first = field()?;

        if first.starts_with(['d', '-']) && first.len() >= 10 {
            for _ in 0..3 {
                field()?;
            }
            let size = field()?.parse().ok();
            for _ in 0..3 {
                field()?;
            }
            (rest, first.starts_with('d'), size)
        } else if first.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            field()?;
            let value = field()?;
            let dir = value.eq_ignore_ascii_case("<DIR>");
            let size = if dir {
                None
            } else {
                Some(value.parse().map_err(|_| bad)?)
            };
            (rest, dir, size)
        } else {
            return Err(bad.into());
        }
    };
    if matches!(name, "." | "..") {
        return Ok(None);
    }
    if !valid_name(name) {
        return Err("Unsupported filename in FTP listing.".into());
    }
    Ok(Some(Entry {
        name: name.to_owned(),
        dir,
        size: if dir { None } else { size },
    }))
}

impl Session {
    fn directory(&mut self, path: &str) -> Outcome<Vec<Entry>> {
        check_path(path)?;
        let (wire, machine) = match self.data("MLSD", Some(path)) {
            Ok(data) => (data, true),
            Err(e)
                if ["(500).", "(501).", "(502).", "(504)."]
                    .iter()
                    .any(|tail| e.ends_with(tail)) =>
            {
                (self.data("LIST", Some(path))?, false)
            }
            Err(e) => return Err(e),
        };
        let max = 8 * 1024 * 1024;
        let mut bytes = Vec::new();
        wire.take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "FTP directory transfer failed.")?;
        if bytes.len() as u64 > max {
            return Err("FTP directory exceeds 8 MiB.".into());
        }
        self.finish()?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "FTP directory is not UTF-8.")?;
        let mut items = Vec::new();
        for line in text.lines().filter(|s| !s.is_empty()) {
            if let Some(item) = entry(line, machine)? {
                if items.len() >= MAX_ENTRIES {
                    return Err("FTP directory item limit reached.".into());
                }
                items.push(item);
            }
        }
        Ok(items)
    }
    fn vacant(&mut self, path: &str) -> Outcome<()> {
        let (parent, name) = split_path(path)?;
        let key = name.to_uppercase();
        if self
            .directory(parent)?
            .iter()
            .any(|item| item.name.to_uppercase() == key)
        {
            return Err("A remote item already has this name.".into());
        }
        Ok(())
    }
    fn rename_checked(&mut self, from: &str, to: &str) -> Outcome<()> {
        split_path(from)?;
        self.vacant(to)?;
        // FTP has no portable no-replace RNTO. The check narrows but cannot
        // close the race with a concurrent writer on overwrite-enabled servers.
        self.cmd("RNFR", Some(from))?.expect(&[350])?;
        self.cmd("RNTO", Some(to))?.expect(&[250])?;
        Ok(())
    }
}
impl Client for Session {
    fn list(&mut self, path: &str) -> Outcome<Vec<Entry>> {
        self.directory(path)
    }
    fn download(&mut self, path: &str, out: &mut dyn Write) -> Outcome<()> {
        split_path(path)?;
        let mut wire = self.data("RETR", Some(path))?;
        std::io::copy(&mut wire, out).map_err(|_| "FTP download interrupted.")?;
        drop(wire);
        self.finish()
    }
    fn upload(&mut self, path: &str, input: &mut dyn Read, len: u64) -> Outcome<()> {
        use std::hash::{BuildHasher, RandomState};
        let (parent, _) = split_path(path)?;
        self.vacant(path)?;
        let temp = format!(
            "{}/orbit-{:016x}{:016x}.partial",
            parent.trim_end_matches('/'),
            RandomState::new().hash_one(path),
            RandomState::new().hash_one(len)
        );
        self.vacant(&temp)?;
        let mut wire = self.data("STOR", Some(&temp))?;
        let n = std::io::copy(&mut input.take(len), &mut wire)
            .map_err(|_| "FTP upload interrupted. A temporary file may remain.")?;
        if let Wire::Encrypted(t) = &mut wire {
            t.conn.send_close_notify();
        }
        wire.flush()
            .map_err(|_| "FTP upload interrupted. A temporary file may remain.")?;
        drop(wire);
        self.finish()?;
        if n != len {
            let _ = self.cmd("DELE", Some(&temp));
            return Err("Source size changed during upload.".into());
        }
        if let Err(e) = self.rename_checked(&temp, path) {
            let cleaned = self.cmd("DELE", Some(&temp)).is_ok_and(|r| r.code == 250);
            return Err(if cleaned {
                e
            } else {
                format!("{e} Temporary upload may remain.")
            });
        }
        Ok(())
    }
    fn mkdir(&mut self, path: &str) -> Outcome<()> {
        self.vacant(path)?;
        self.cmd("MKD", Some(path))?.expect(&[257, 250])?;
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Outcome<()> {
        self.rename_checked(from, to)
    }
    fn delete(&mut self, path: &str, dir: bool) -> Outcome<()> {
        split_path(path)?;
        self.cmd(if dir { "RMD" } else { "DELE" }, Some(path))?
            .expect(&[250])?;
        Ok(())
    }
}

pub(super) fn connect(config: &Config, password: &str) -> Outcome<Box<dyn Client>> {
    Ok(Box::new(Session::login(
        &config.host,
        config.port,
        &config.user,
        password,
        config.secure,
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn fixture(
        server: impl FnOnce(BufReader<TcpStream>) + Send + 'static,
    ) -> (Config, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = Config {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            user: "reader".into(),
            secure: false,
            ..Default::default()
        };
        let task = thread::spawn(move || {
            let (mut socket, peer) = listener.accept().unwrap();
            assert!(peer.ip().is_loopback());
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .write_all(b"220-Test\r\nWelcome\r\n220 Ready\r\n")
                .unwrap();
            server(BufReader::new(socket));
        });
        (config, task)
    }
    fn line(reader: &mut BufReader<impl Read>) -> String {
        let mut msg = String::new();
        reader.read_line(&mut msg).unwrap();
        msg.trim_end().to_owned()
    }
    fn answer(reader: &mut BufReader<impl Read + Write>, cmd: &str, result: &str) {
        assert_eq!(line(reader), cmd);
        write!(reader.get_mut(), "{result}\r\n").unwrap();
        reader.get_mut().flush().unwrap();
    }
    fn login(reader: &mut BufReader<TcpStream>) {
        answer(reader, "USER reader", "331 Password");
        answer(reader, "PASS test-only", "230 OK");
        answer(reader, "TYPE I", "200 Binary");
    }
    fn passive(r: &mut BufReader<impl Read + Write>, legacy: bool) -> TcpStream {
        let listen = TcpListener::bind("127.0.0.1:0").unwrap();
        let n = listen.local_addr().unwrap().port();
        if legacy {
            answer(r, "EPSV", "502 Unsupported");
            // Deliberately advertise a different loopback address. Only
            // 127.0.0.1 accepts this transfer.
            answer(
                r,
                "PASV",
                &format!("227 (127,0,0,2,{},{})", n / 256, n % 256),
            );
        } else {
            answer(
                r,
                "EPSV",
                &format!("229 Entering Extended Passive Mode (|||{n}|)"),
            );
        }
        listen.set_nonblocking(true).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok((data, _)) = listen.accept() {
                data.set_nonblocking(false).unwrap();
                data.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                return data;
            }
            assert!(std::time::Instant::now() < until, "missing data connection");
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn output(r: &mut BufReader<TcpStream>, cmd: &str, bytes: &[u8], legacy: bool) {
        let mut stream = passive(r, legacy);
        answer(r, cmd, "150 Starting");
        stream.write_all(bytes).unwrap();
        drop(stream);
        r.get_mut().write_all(b"226 Complete\r\n").unwrap();
    }
    #[test]
    fn loopback_epsv_pasv_download_collision_and_staged_upload() {
        let (config, server) = fixture(|mut r| {
            login(&mut r);
            let listing = b"type=file;size=4; old name.txt\r\ntype=dir; folder\r\n";
            output(&mut r, "MLSD /", listing, false);
            output(&mut r, "RETR /old name.txt", b"data", true);
            for _ in 0..3 {
                output(&mut r, "MLSD /", listing, false);
            }
            let mut data = passive(&mut r, false);
            let stor = line(&mut r);
            let temp = stor.strip_prefix("STOR ").unwrap();
            assert!(temp.starts_with("/orbit-") && temp.ends_with(".partial"));
            r.get_mut().write_all(b"150 Starting\r\n").unwrap();
            let mut contents = Vec::new();
            data.read_to_end(&mut contents).unwrap();
            assert_eq!(contents, b"upload");
            r.get_mut().write_all(b"226 Done\r\n").unwrap();
            output(&mut r, "MLSD /", listing, false);
            answer(&mut r, &format!("RNFR {temp}"), "350 Ready");
            answer(&mut r, "RNTO /new.txt", "250 OK");
            output(&mut r, "MLSD /", listing, false);
            answer(&mut r, "MKD /Test folder", "257 OK");
            output(&mut r, "MLSD /Test folder", b"", false);
            answer(&mut r, "RNFR /new.txt", "350 Ready");
            answer(&mut r, "RNTO /Test folder/renamed.txt", "250 OK");
            answer(&mut r, "DELE /Test folder/renamed.txt", "250 OK");
            answer(&mut r, "RMD /Test folder", "250 OK");
        });
        let mut client = connect(&config, "test-only").unwrap();
        let files = client.list("/").unwrap();
        assert_eq!(files[0].name, "old name.txt");
        assert_eq!(files[0].size, Some(4));
        assert!(files[1].dir);
        let mut result = Vec::new();
        client.download("/old name.txt", &mut result).unwrap();
        assert_eq!(result, b"data");
        assert!(client
            .upload("/OLD NAME.txt", &mut &b"nope"[..], 4)
            .is_err());
        client.upload("/new.txt", &mut &b"upload"[..], 6).unwrap();
        client.mkdir("/Test folder").unwrap();
        client
            .rename("/new.txt", "/Test folder/renamed.txt")
            .unwrap();
        client.delete("/Test folder/renamed.txt", false).unwrap();
        client.delete("/Test folder", true).unwrap();
        server.join().unwrap();
    }
    #[test]
    fn loopback_explicit_ftps_validates_both_channels() {
        use rustls::{pki_types::PrivatePkcs8KeyDer, ServerConfig, ServerConnection};
        let identity = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let cert = identity.cert.der().clone();
        let key = PrivatePkcs8KeyDer::from(identity.key_pair.serialize_der());
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let options = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert.clone()], key.into())
                .unwrap(),
        );
        let (mut config, server) = fixture(move |mut r| {
            answer(&mut r, "AUTH TLS", "234 Start TLS");
            let tls =
                |socket| StreamOwned::new(ServerConnection::new(options.clone()).unwrap(), socket);
            let mut r = BufReader::new(tls(r.into_inner()));
            answer(&mut r, "USER reader", "331 Password");
            answer(&mut r, "PASS test-only", "230 OK");
            answer(&mut r, "PBSZ 0", "200 OK");
            answer(&mut r, "PROT P", "200 Private");
            answer(&mut r, "TYPE I", "200 Binary");
            for (cmd, body) in [
                ("MLSD /", b"type=file;size=6; private.bin\r\n".as_slice()),
                ("RETR /private.bin", b"\0\x01\x02\x03\xfe\xff".as_slice()),
            ] {
                let socket = passive(&mut r, false);
                answer(&mut r, cmd, "150 Starting");
                let mut stream = tls(socket);
                stream.write_all(body).unwrap();
                stream.conn.send_close_notify();
                stream.flush().unwrap();
                drop(stream);
                r.get_mut().write_all(b"226 Complete\r\n").unwrap();
                r.get_mut().flush().unwrap();
            }
        });
        config.secure = true;
        // Only this test thread's next connection may use the ephemeral
        // certificate. rustls still validates hostname, chain and validity.
        TEST_ROOT.set(Some(cert));
        let mut client = connect(&config, "test-only").unwrap();
        let list = client.list("/").unwrap();
        assert_eq!(list[0].name, "private.bin");
        assert_eq!(list[0].size, Some(6));
        let mut body = Vec::new();
        client.download("/private.bin", &mut body).unwrap();
        assert_eq!(body, b"\0\x01\x02\x03\xfe\xff");
        drop(client);
        server.join().unwrap();
    }

    #[test]
    fn tls_refusal_never_sends_login_or_echoes_reply() {
        let (mut config, server) = fixture(|mut r| {
            answer(&mut r, "AUTH TLS", "502 secret-value");
            assert!(line(&mut r).is_empty());
        });
        config.secure = true;
        let error = connect(&config, "secret-value").err().unwrap();
        assert!(!error.contains("secret-value"));
        server.join().unwrap();
    }
    #[test]
    fn reject_unsafe_names_commands_and_malformed_replies() {
        assert!(!safe("name\r\nDELE /example"));
        assert!(check_path("/../file").is_err());
        assert!(entry("type=file; ../file", true).is_err());
        assert!(entry("type=OS.unix=slink; example", true).is_err());
        assert_eq!(
            entry("-rw-r--r-- 1 user group 123 Jan 1 11:30 a b.txt", false)
                .unwrap()
                .unwrap()
                .name,
            "a b.txt"
        );
        assert!(
            entry("12-01-26  08:15PM <DIR> A folder", false)
                .unwrap()
                .unwrap()
                .dir
        );
        assert!(reply(&mut &b"220-unfinished\r\n"[..]).is_err());
        assert!(port(Reply {
            code: 229,
            last: "229 (|||21|)".into()
        })
        .is_err());
    }
}
