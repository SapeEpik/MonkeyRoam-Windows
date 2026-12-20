// SPDX-License-Identifier: MPL-2.0
//! SFTP v3 on an authenticated SSH channel. Orbit calls this adapter on its
//! blocking remote worker. Each session has a private runtime and pinned host.
use super::{valid_name, Client, Config, Entry, MAX_ENTRIES};
use russh::{
    client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
};
use russh_sftp::{
    client::{error::Error, RawSftpSession},
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use std::{
    io::{Read, Write},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::runtime::Runtime;

struct Pin {
    expected: String,
    observed: Arc<OnceLock<String>>,
}
impl client::Handler for Pin {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let ok = self.expected == fingerprint;
        let _ = self.observed.set(fingerprint);
        Ok(ok)
    }
}

struct Connection {
    api: RawSftpSession,
    _ssh: client::Handle<Pin>,
    runtime: Runtime,
}
fn protocol_error(e: Error) -> String {
    match e {
        Error::Status(s) => format!("SFTP: {}", s.status_code),
        Error::Timeout => "SFTP request timed out.".into(),
        _ => "SFTP request failed. Check the connection and permissions.".into(),
    }
}
fn eof(e: &Error) -> bool {
    matches!(e,Error::Status(s) if s.status_code==StatusCode::Eof)
}

fn private_key(file: &str, passphrase: &str) -> Result<russh::keys::PrivateKey, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Component, Path, Prefix};
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDriveTypeW};
    let path = Path::new(file);
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err("Choose a local SSH private key file.".into());
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err("Choose a local SSH private key file.".into());
    };
    let root = [letter as u16, 58, 92, 0];
    if !path.is_absolute()
        || file[2..].contains(':')
        || path.components().any(|c| c == Component::ParentDir)
        || !matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3 | 6)
    {
        return Err("Choose an absolute SSH key path on a local drive.".into());
    }
    for parent in path
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if std::fs::symlink_metadata(parent)
            .map_err(|_| "Cannot read the SSH key directory.")?
            .file_attributes()
            & 0x400
            != 0
        {
            return Err("Choose a key outside redirected folders.".into());
        }
    }
    let key = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x00200000)
        .open(path)
        .map_err(|_| "Cannot read the SSH private key file.")?;
    let metadata = key
        .metadata()
        .map_err(|_| "Cannot read the SSH private key file.")?;
    if !metadata.is_file()
        || metadata.file_attributes() & 0x400 != 0
        || metadata.len() > 1024 * 1024
    {
        return Err("Choose a regular SSH private key file under 1 MiB.".into());
    }
    let mut secret = zeroize::Zeroizing::new(String::new());
    key.take(1024 * 1024 + 1)
        .read_to_string(&mut secret)
        .map_err(|_| "Unable to read SSH private key.")?;
    if secret.len() > 1024 * 1024 {
        return Err("SSH key is too large.".into());
    }
    russh::keys::decode_secret_key(&secret, (!passphrase.is_empty()).then_some(passphrase))
        .map_err(|_| "Unable to unlock the SSH key. Check its format and passphrase.".into())
}

pub(super) fn connect(config: &Config, password: &str) -> Result<Box<dyn Client>, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let observed = Arc::new(OnceLock::new());
    let pin = Pin {
        expected: config.fingerprint.trim().to_owned(),
        observed: observed.clone(),
    };
    let (ssh, api) = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(30), async {
            let policy = client::Config {
                inactivity_timeout: Some(Duration::from_secs(300)),
                ..Default::default()
            };
            let mut ssh =
                client::connect(Arc::new(policy), (config.host.as_str(), config.port), pin)
                    .await
                    .map_err(|_| match observed.get() {
                        Some(actual) if config.fingerprint.trim().is_empty() => {
                            format!("Host key: {actual}")
                        }
                        Some(actual) if actual != config.fingerprint.trim() => format!(
                            "SFTP host key changed. Refusing authentication. Received {actual}"
                        ),
                        _ => {
                            "SSH connection failed. Check host, port and server algorithms.".into()
                        }
                    })?;
            // Never send a password, sign a challenge, or read a local key until
            // the server has presented the exact user-confirmed SHA256 fingerprint.
            if observed
                .get()
                .is_none_or(|key| key != config.fingerprint.trim())
            {
                return Err("SSH host verification failed.".to_owned());
            }
            let auth = if config.key_file.is_empty() {
                ssh.authenticate_password(config.user.as_str(), password)
                    .await
            } else {
                let key = private_key(&config.key_file, password)?;
                let alg = ssh
                    .best_supported_rsa_hash()
                    .await
                    .map_err(|_| "SSH signature negotiation failed.")?
                    .flatten();
                ssh.authenticate_publickey(
                    config.user.as_str(),
                    PrivateKeyWithHashAlg::new(Arc::new(key), alg),
                )
                .await
            }
            .map_err(|_| "SSH authentication failed.")?;
            if !auth.success() {
                return Err("SSH authentication rejected.".to_owned());
            }
            let channel = ssh
                .channel_open_session()
                .await
                .map_err(|_| "Unable to open SSH channel.")?;
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(|_| "SFTP subsystem unavailable.")?;
            let api = RawSftpSession::new(channel.into_stream());
            api.set_timeout(20);
            api.init().await.map_err(protocol_error)?;
            Ok((ssh, api))
        })
        .await
        .map_err(|_| "SFTP connection timed out.")?
    })?;
    Ok(Box::new(Connection {
        api,
        _ssh: ssh,
        runtime,
    }))
}

const CHUNK: u32 = 32 * 1024;
impl Connection {
    fn vacant(&self, path: &str) -> Result<(), String> {
        match self.runtime.block_on(self.api.lstat(path)) {
            Err(Error::Status(s)) if s.status_code == StatusCode::NoSuchFile => Ok(()),
            Ok(_) => Err("The remote destination already exists.".into()),
            Err(e) => Err(protocol_error(e)),
        }
    }
}
impl Client for Connection {
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        let handle = self
            .runtime
            .block_on(self.api.opendir(path))
            .map_err(protocol_error)?
            .handle;
        let result = (|| {
            let mut entries = vec![];
            let mut count = 0;
            loop {
                let page = match self.runtime.block_on(self.api.readdir(handle.clone())) {
                    Ok(n) => n,
                    Err(e) if eof(&e) => break,
                    Err(e) => return Err(protocol_error(e)),
                };
                if page.files.is_empty() {
                    break;
                }
                for item in page.files {
                    count += 1;
                    if count > MAX_ENTRIES + 2 {
                        return Err("Too many SFTP items. Select a smaller folder.".into());
                    }
                    let name = item.filename.as_str();
                    // This crate decodes remote names lossily by default.
                    // Never let a replacement character redirect an operation.
                    if name.contains('\u{fffd}') {
                        return Err("Cannot safely represent a remote SFTP filename.".into());
                    }
                    if !valid_name(name) || matches!(name, "." | "..") || item.attrs.is_symlink() {
                        continue;
                    }
                    if entries.len() >= MAX_ENTRIES {
                        return Err("Too many SFTP items. Select a smaller folder.".into());
                    }
                    entries.push(Entry {
                        name: name.to_string(),
                        dir: item.attrs.is_dir(),
                        size: item.attrs.size,
                    });
                }
            }
            Ok(entries)
        })();
        let closed = self
            .runtime
            .block_on(self.api.close(handle))
            .map_err(protocol_error);
        result.and_then(|rows| closed.map(|_| rows))
    }
    fn download(&mut self, path: &str, out: &mut dyn Write) -> Result<(), String> {
        let handle = self
            .runtime
            .block_on(
                self.api
                    .open(path, OpenFlags::READ, FileAttributes::empty()),
            )
            .map_err(protocol_error)?
            .handle;
        let result = (|| {
            let before = self
                .runtime
                .block_on(self.api.fstat(handle.clone()))
                .map_err(protocol_error)?
                .attrs;
            let mut offset = 0u64;
            loop {
                let block =
                    match self
                        .runtime
                        .block_on(self.api.read(handle.clone(), offset, CHUNK))
                    {
                        Ok(block) => block.data,
                        Err(e) if eof(&e) => break,
                        Err(e) => return Err(protocol_error(e)),
                    };
                if block.is_empty() || block.len() > CHUNK as usize {
                    return Err("Invalid SFTP read response.".into());
                }
                offset = offset
                    .checked_add(block.len() as u64)
                    .ok_or("Download exceeds supported size.")?;
                if before.size.is_some_and(|size| offset > size) {
                    return Err("Remote file grew while downloading.".into());
                }
                out.write_all(&block).map_err(|e| e.to_string())?;
            }
            let after = self
                .runtime
                .block_on(self.api.fstat(handle.clone()))
                .map_err(protocol_error)?
                .attrs;
            if before.size.is_some_and(|size| offset != size)
                || after.size != before.size
                || after.mtime != before.mtime
            {
                return Err("Remote file changed or download was incomplete.".to_string());
            }
            Ok(())
        })();
        let closed = self
            .runtime
            .block_on(self.api.close(handle))
            .map_err(protocol_error);
        result.and(closed.map(|_| ()))
    }
    fn upload(&mut self, path: &str, input: &mut dyn Read, len: u64) -> Result<(), String> {
        use std::hash::{BuildHasher, RandomState};
        self.vacant(path)?;
        let parent = path
            .rsplit_once('/')
            .ok_or("Expected an absolute upload path.")?
            .0;
        let nonce = RandomState::new().hash_one(path);
        let temp = format!("{parent}/.orbit-{nonce:016x}.partial");
        let handle = self
            .runtime
            .block_on(self.api.open(
                temp.as_str(),
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                FileAttributes::empty(),
            ))
            .map_err(protocol_error)?
            .handle;
        let result = (|| {
            let mut offset = 0;
            while offset < len {
                let mut block = vec![0u8; (len - offset).min(CHUNK as u64) as usize];
                input.read_exact(&mut block).map_err(|e| e.to_string())?;
                let n = block.len();
                self.runtime
                    .block_on(self.api.write(handle.clone(), offset, block))
                    .map_err(protocol_error)?;
                offset += n as u64;
            }
            if input.read(&mut [0u8; 1]).map_err(|e| e.to_string())? != 0 {
                return Err("Source grew during upload.".to_owned());
            }
            let attrs = self
                .runtime
                .block_on(self.api.fstat(handle.clone()))
                .map_err(protocol_error)?
                .attrs;
            if attrs.size != Some(len) {
                return Err("SFTP could not verify uploaded size.".to_string());
            }
            Ok(())
        })();
        let closed = self
            .runtime
            .block_on(self.api.close(handle))
            .map_err(protocol_error);
        let published = result
            .and(closed.map(|_| ()))
            .and_then(|_| self.rename(&temp, path));
        if let Err(e) = published {
            if self
                .runtime
                .block_on(self.api.remove(temp.as_str()))
                .is_err()
            {
                return Err(format!("{e} Check the temporary upload {temp}."));
            }
            return Err(e);
        }
        Ok(())
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.runtime
            .block_on(self.api.mkdir(path, FileAttributes::empty()))
            .map(|_| ())
            .map_err(protocol_error)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.vacant(to)?;
        self.runtime
            .block_on(self.api.rename(from, to))
            .map(|_| ())
            .map_err(protocol_error)
    }
    fn delete(&mut self, path: &str, dir: bool) -> Result<(), String> {
        if dir {
            self.runtime.block_on(self.api.rmdir(path))
        } else {
            self.runtime.block_on(self.api.remove(path))
        }
        .map(|_| ())
        .map_err(protocol_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::{
        keys::{
            ssh_key::{private::Ed25519Keypair, LineEnding},
            PrivateKey,
        },
        server::{self, Auth, ChannelOpenHandle, Msg, Session, VerifiedPublicKey},
        Channel, ChannelId,
    };
    use russh_sftp::protocol::{Attrs, Data, File, Handle, Name, SftpHandle, SftpString, Status};
    use std::{
        collections::BTreeMap,
        sync::atomic::{AtomicUsize, Ordering::Relaxed},
    };

    // Fixed keys only for this in-memory, loopback-only test server.
    fn key(byte: u8) -> PrivateKey {
        Ed25519Keypair::from_seed(&[byte; 32]).into()
    }
    struct Peer {
        attempts: Arc<AtomicUsize>,
        channel: Option<Channel<Msg>>,
    }
    impl server::Handler for Peer {
        type Error = russh::Error;
        async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
            self.attempts.fetch_add(1, Relaxed);
            Ok(if user == "tester" && password == "fixture" {
                Auth::Accept
            } else {
                Auth::reject()
            })
        }
        async fn auth_publickey(
            &mut self,
            user: &str,
            key_in: VerifiedPublicKey<'_>,
        ) -> Result<Auth, Self::Error> {
            self.attempts.fetch_add(1, Relaxed);
            Ok(
                if user == "tester" && key_in.public_key == key(2).public_key() {
                    Auth::Accept
                } else {
                    Auth::reject()
                },
            )
        }
        async fn channel_open_session(
            &mut self,
            channel: Channel<Msg>,
            reply: ChannelOpenHandle,
            _: &mut Session,
        ) -> Result<(), Self::Error> {
            self.channel = Some(channel);
            reply.accept().await;
            Ok(())
        }
        async fn subsystem_request(
            &mut self,
            id: ChannelId,
            name: &str,
            session: &mut Session,
        ) -> Result<(), Self::Error> {
            if name == "sftp" {
                session.channel_success(id)?;
                russh_sftp::server::run(
                    self.channel.take().unwrap().into_stream(),
                    Files::default(),
                )
                .await;
            } else {
                session.channel_failure(id)?;
            }
            Ok(())
        }
    }
    #[derive(Default)]
    struct Files {
        items: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
        listed: bool,
    }
    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        }
    }
    fn attrs(data: &Option<Vec<u8>>) -> FileAttributes {
        let mut a = FileAttributes::empty();
        a.size = data.as_ref().map(|b| b.len() as u64);
        if data.is_none() {
            a.set_dir(true);
        } else {
            a.set_regular(true);
        }
        a
    }
    impl Files {
        fn properties(&self, id: u32, p: &[u8]) -> Result<Attrs, StatusCode> {
            self.items
                .get(p)
                .map(|d| Attrs {
                    id,
                    attrs: attrs(d),
                })
                .ok_or(StatusCode::NoSuchFile)
        }
    }
    impl russh_sftp::server::Handler for Files {
        type Error = StatusCode;
        fn unimplemented(&self) -> StatusCode {
            StatusCode::OpUnsupported
        }
        async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, StatusCode> {
            self.listed = false;
            Ok(Handle {
                id,
                handle: path.into(),
            })
        }
        async fn readdir(&mut self, id: u32, _: SftpHandle) -> Result<Name, StatusCode> {
            if self.listed {
                return Err(StatusCode::Eof);
            }
            self.listed = true;
            let mut files = vec![File::dummy("."), File::dummy("..")];
            files.extend(self.items.iter().map(|(name, data)| {
                File::new(std::str::from_utf8(&name[1..]).unwrap(), attrs(data))
            }));
            Ok(Name { id, files })
        }
        async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, StatusCode> {
            Ok(ok(id))
        }
        async fn open(
            &mut self,
            id: u32,
            path: SftpString,
            flags: OpenFlags,
            _: FileAttributes,
        ) -> Result<Handle, StatusCode> {
            if flags.contains(OpenFlags::WRITE) {
                if !flags.contains(OpenFlags::CREATE | OpenFlags::EXCLUDE)
                    || self.items.contains_key(path.as_bytes())
                {
                    return Err(StatusCode::Failure);
                }
                self.items.insert(path.as_bytes().to_vec(), Some(vec![]));
            } else if !self.items.contains_key(path.as_bytes()) {
                return Err(StatusCode::NoSuchFile);
            }
            Ok(Handle {
                id,
                handle: path.into(),
            })
        }
        async fn read(
            &mut self,
            id: u32,
            h: SftpHandle,
            offset: u64,
            len: u32,
        ) -> Result<Data, StatusCode> {
            let file = self
                .items
                .get(h.as_bytes())
                .and_then(Option::as_ref)
                .ok_or(StatusCode::NoSuchFile)?;
            let start = offset as usize;
            if start >= file.len() {
                return Err(StatusCode::Eof);
            }
            Ok(Data {
                id,
                data: file[start..file.len().min(start + len as usize)].to_vec(),
            })
        }
        async fn write(
            &mut self,
            id: u32,
            h: SftpHandle,
            offset: u64,
            data: Vec<u8>,
        ) -> Result<Status, StatusCode> {
            let file = self
                .items
                .get_mut(h.as_bytes())
                .and_then(Option::as_mut)
                .ok_or(StatusCode::NoSuchFile)?;
            if file.len() as u64 != offset {
                return Err(StatusCode::Failure);
            }
            file.extend(data);
            Ok(ok(id))
        }
        async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
            self.properties(id, path.as_bytes())
        }
        async fn fstat(&mut self, id: u32, h: SftpHandle) -> Result<Attrs, StatusCode> {
            self.properties(id, h.as_bytes())
        }
        async fn mkdir(
            &mut self,
            id: u32,
            path: SftpString,
            _: FileAttributes,
        ) -> Result<Status, StatusCode> {
            self.items.insert(path.into_bytes(), None);
            Ok(ok(id))
        }
        async fn rename(
            &mut self,
            id: u32,
            a: SftpString,
            b: SftpString,
        ) -> Result<Status, StatusCode> {
            if self.items.contains_key(b.as_bytes()) {
                return Err(StatusCode::Failure);
            }
            let data = self
                .items
                .remove(a.as_bytes())
                .ok_or(StatusCode::NoSuchFile)?;
            self.items.insert(b.into_bytes(), data);
            Ok(ok(id))
        }
        async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
            self.items
                .remove(path.as_bytes())
                .ok_or(StatusCode::NoSuchFile)?;
            Ok(ok(id))
        }
        async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, StatusCode> {
            self.remove(id, path).await
        }
    }

    struct Server {
        port: u16,
        attempts: Arc<AtomicUsize>,
        _rt: Runtime,
    }
    impl Server {
        fn new() -> Self {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            let listener = rt
                .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
                .unwrap();
            let port = listener.local_addr().unwrap().port();
            let attempts = Arc::new(AtomicUsize::new(0));
            let auth = attempts.clone();
            let cfg = Arc::new(server::Config {
                keys: vec![key(1)],
                auth_rejection_time: Duration::from_millis(5),
                auth_rejection_time_initial: Some(Duration::ZERO),
                ..Default::default()
            });
            rt.spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let cfg = cfg.clone();
                    let peer = Peer {
                        attempts: auth.clone(),
                        channel: None,
                    };
                    tokio::spawn(async move {
                        if let Ok(session) = server::run_stream(cfg, socket, peer).await {
                            let _ = session.await;
                        }
                    });
                }
            });
            Self {
                port,
                attempts,
                _rt: rt,
            }
        }
        fn config(&self) -> Config {
            Config {
                host: "127.0.0.1".into(),
                port: self.port,
                user: "tester".into(),
                root: "/".into(),
                fingerprint: key(1).public_key().fingerprint(HashAlg::Sha256).to_string(),
                ..Default::default()
            }
        }
    }

    #[test]
    fn full_session_worker_remote_browser_roundtrip() {
        use crate::remote::{Op, Protocol, Remote};
        let server = Server::new();
        let ctx = eframe::egui::Context::default();
        let mut r = Remote {
            config: server.config(),
            ..Default::default()
        };
        r.config.protocol = Protocol::Sftp;
        r.config.fingerprint.clear();
        r.secret.push_str("fixture");
        let wait = |r: &mut Remote| {
            let deadline = std::time::Instant::now() + Duration::from_secs(12);
            while r.busy() {
                r.poll(&ctx);
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(r.error.is_empty(), "{}", r.error);
        };
        r.start(&ctx).unwrap();
        wait(&mut r);
        assert_eq!(server.attempts.load(Relaxed), 0);
        r.config.fingerprint = r.pin.take().unwrap();
        assert_eq!(r.config.fingerprint, server.config().fingerprint);
        r.start(&ctx).unwrap();
        wait(&mut r);
        assert!(r.connected() && r.secret.is_empty());
        let temp = std::env::temp_dir().join(format!(
            "Orbit-SFTP-roundtrip-{}-{}",
            std::process::id(),
            server.port
        ));
        std::fs::create_dir(&temp).unwrap();
        let file = temp.join("sample.bin");
        std::fs::write(&file, b"Orbit fixture").unwrap();
        r.run(Op::Upload(file.clone()));
        wait(&mut r);
        assert_eq!(r.entries[0].name, "sample.bin");
        r.run(Op::Rename("sample.bin".into(), "new.bin".into()));
        wait(&mut r);
        r.run(Op::Download(r.entries[0].clone(), temp.clone()));
        wait(&mut r);
        assert_eq!(
            std::fs::read(temp.join("new.bin")).unwrap(),
            b"Orbit fixture"
        );
        r.run(Op::Delete(r.entries[0].clone()));
        wait(&mut r);
        assert!(r.entries.is_empty());
        r.run(Op::Mkdir("Books".into()));
        wait(&mut r);
        assert!(r.entries[0].dir);
        r.run(Op::List("/Books".into()));
        wait(&mut r);
        assert_eq!(r.dir, "/Books");
        r.reset();
        assert!(r.session.is_none() && !r.connected());
        std::fs::remove_dir_all(temp).unwrap();
    }
    #[test]
    fn localhost_first_contact_and_key_change_block_authentication() {
        let server = Server::new();
        let mut c = server.config();
        let expected = std::mem::take(&mut c.fingerprint);
        assert_eq!(
            connect(&c, "fixture").err().unwrap(),
            format!("Host key: {expected}")
        );
        c.fingerprint = key(3).public_key().fingerprint(HashAlg::Sha256).to_string();
        assert!(connect(&c, "fixture").err().unwrap().contains("changed"));
        assert_eq!(server.attempts.load(Relaxed), 0);
        c.fingerprint = expected;
        assert!(connect(&c, "incorrect").is_err());
        assert_eq!(server.attempts.load(Relaxed), 1);
    }
    #[test]
    fn localhost_password_roundtrip_and_failed_upload_cleanup() {
        let server = Server::new();
        let mut c = connect(&server.config(), "fixture").unwrap();
        c.mkdir("/Docs").unwrap();
        let body = (0..100_001).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        c.upload("/résumé.bin", &mut body.as_slice(), body.len() as u64)
            .unwrap();
        let list = c.list("/").unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|e| e.name == "Docs" && e.dir));
        assert!(list
            .iter()
            .any(|e| e.name == "résumé.bin" && e.size == Some(body.len() as u64)));
        assert!(c.upload("/résumé.bin", &mut &b"bad"[..], 3).is_err());
        assert!(c.upload("/truncated", &mut &b"bad"[..], 4).is_err());
        assert!(c.upload("/growing", &mut &b"bad"[..], 2).is_err());
        assert!(c.rename("/résumé.bin", "/Docs").is_err());
        c.rename("/résumé.bin", "/final.bin").unwrap();
        let mut target = vec![];
        c.download("/final.bin", &mut target).unwrap();
        assert_eq!(body, target);
        c.delete("/final.bin", false).unwrap();
        c.delete("/Docs", true).unwrap();
        assert!(c.list("/").unwrap().is_empty());
    }
    #[test]
    fn key_paths_reject_unc_and_device_forms_before_file_access() {
        for path in [
            r"\\example.invalid\test\id",
            r"\\?\UNC\example.invalid\test\id",
            r"c:relative",
            r"C:\key:stream",
            r"C:\keys\..\id",
        ] {
            assert!(private_key(path, "").is_err());
        }
    }
    #[test]
    fn localhost_ed25519_private_key_auth() {
        let server = Server::new();
        let mut config = server.config();
        let path = std::env::temp_dir().join(format!(
            "Orbit-SFTP-{}-{}.key",
            std::process::id(),
            server.port
        ));
        let mut file = std::fs::File::create_new(&path).unwrap();
        file.write_all(key(2).to_openssh(LineEnding::LF).unwrap().as_bytes())
            .unwrap();
        drop(file);
        config.key_file = path.to_str().unwrap().into();
        let result = connect(&config, "");
        std::fs::remove_file(path).unwrap();
        let mut client = result.unwrap();
        assert!(client.list("/").unwrap().is_empty());
        assert_eq!(server.attempts.load(Relaxed), 1);
    }
}
