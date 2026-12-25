//! Discord's local connection: finding its socket, and its messages. Each message is
//! an opcode and a length (both u32, little-endian), then JSON.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;
/// Far more than Discord ever sends; stops a stray program from filling the memory.
const MAX_LEN: u32 = 1 << 20;

#[derive(Debug, PartialEq)]
pub enum Error {
    /// Discord isn't there, or closed the connection.
    Gone,
    /// It answered with an error message.
    Refused(String),
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Error::Gone
    }
}

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Stream = std::fs::File;

pub struct Link {
    stream: Stream,
    count: u64,
}

/// Connects to the first Discord that answers.
pub fn connect(id: &str) -> Result<Link, Error> {
    let mut last = Error::Gone;
    for path in sockets() {
        let Ok(stream) = open(&path) else {
            continue;
        };
        let mut link = Link { stream, count: 0 };
        match link.shake_hands(id) {
            Ok(()) => return Ok(link),
            Err(Error::Gone) => {}
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(unix)]
fn open(path: &std::path::Path) -> io::Result<Stream> {
    let s = Stream::connect(path)?;
    let limit = Some(std::time::Duration::from_secs(5));
    s.set_read_timeout(limit)?;
    s.set_write_timeout(limit)?;
    Ok(s)
}

#[cfg(windows)]
fn open(path: &std::path::Path) -> io::Result<Stream> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
}

#[cfg(windows)]
fn sockets() -> Vec<PathBuf> {
    (0..10)
        .map(|i| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{i}")))
        .collect()
}

#[cfg(unix)]
fn sockets() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    roots.push("/tmp".into());
    sockets_in(&roots)
}

/// The sockets under these folders. The usual Discord puts its own right there, a Flatpak
/// (Discord, Vesktop and others) or Snap in a folder of its own.
#[cfg(unix)]
fn sockets_in(roots: &[PathBuf]) -> Vec<PathBuf> {
    let list = |dir: PathBuf| {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        all.sort();
        all
    };
    let mut dirs = Vec::new();
    for root in roots {
        dirs.push(root.clone());
        dirs.extend(list(root.join("app")));
        dirs.extend(
            list(root.join(".flatpak"))
                .iter()
                .map(|d| d.join("xdg-run")),
        );
        dirs.extend(["snap.discord", "snap.discord-canary"].map(|d| root.join(d)));
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        for i in 0..10 {
            let p = dir.join(format!("discord-ipc-{i}"));
            if !found.contains(&p) && p.exists() {
                found.push(p);
            }
        }
    }
    found
}

impl Link {
    fn shake_hands(&mut self, id: &str) -> Result<(), Error> {
        self.send(HANDSHAKE, &json!({ "v": 1, "client_id": id }))?;
        self.answer(None).map(drop)
    }

    pub fn set_activity(&mut self, activity: &Value) -> Result<(), Error> {
        self.count += 1;
        let nonce = self.count.to_string();
        let args = json!({ "pid": std::process::id(), "activity": activity });
        self.send(
            FRAME,
            &json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": nonce }),
        )?;
        self.answer(Some(&nonce)).map(drop)
    }

    fn send(&mut self, op: u32, body: &Value) -> io::Result<()> {
        self.send_raw(op, body.to_string().as_bytes())
    }

    fn send_raw(&mut self, op: u32, body: &[u8]) -> io::Result<()> {
        // In one piece: Discord reads a message at a time from the Windows pipe.
        let mut msg = Vec::with_capacity(8 + body.len());
        msg.extend(op.to_le_bytes());
        msg.extend((body.len() as u32).to_le_bytes());
        msg.extend(body);
        self.stream.write_all(&msg)
    }

    /// Reads up to the answer with this nonce, or for None the next message.
    fn answer(&mut self, nonce: Option<&str>) -> Result<Value, Error> {
        loop {
            let mut head = [0; 8];
            self.stream.read_exact(&mut head)?;
            let [a, b, c, d, e, f, g, h] = head;
            let (op, len) = (
                u32::from_le_bytes([a, b, c, d]),
                u32::from_le_bytes([e, f, g, h]),
            );
            if len > MAX_LEN {
                return Err(Error::Gone);
            }
            let mut body = vec![0; len as usize];
            self.stream.read_exact(&mut body)?;
            if op == PING {
                self.send_raw(PONG, &body)?;
                continue;
            }
            let v: Value = serde_json::from_slice(&body).unwrap_or_default();
            if op == CLOSE {
                return Err(refused(&v));
            }
            if op != FRAME || nonce.is_some_and(|n| v["nonce"] != n) {
                continue;
            }
            return match v["evt"].as_str() {
                Some("ERROR") => Err(refused(&v["data"])),
                _ => Ok(v),
            };
        }
    }
}

fn refused(v: &Value) -> Error {
    match v["message"].as_str() {
        Some(m) if !m.is_empty() => Error::Refused(m.to_string()),
        _ => Error::Gone,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{Doing, Options, Presence, Status};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    /// Reads one message as Discord would.
    fn read(s: &mut Stream) -> Option<(u32, Value)> {
        let mut head = [0; 8];
        s.read_exact(&mut head).ok()?;
        let op = u32::from_le_bytes(head[..4].try_into().unwrap());
        let len = u32::from_le_bytes(head[4..].try_into().unwrap());
        let mut body = vec![0; len as usize];
        s.read_exact(&mut body).ok()?;
        Some((op, serde_json::from_slice(&body).unwrap()))
    }

    fn write(s: Stream, op: u32, v: Value) -> Stream {
        let mut l = Link {
            stream: s,
            count: 0,
        };
        l.send(op, &v).unwrap();
        l.stream
    }

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "waited for {what}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// One test, because the folder is found through the environment.
    #[test]
    fn talks_to_a_stand_in_discord() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_RUNTIME_DIR", dir.path());
        for v in ["TMPDIR", "TMP", "TEMP"] {
            std::env::remove_var(v);
        }
        // Where the Flatpak puts it. A dead socket in the usual place is passed over.
        let flatpak = dir.path().join("app/com.discordapp.Discord");
        std::fs::create_dir_all(&flatpak).unwrap();
        drop(UnixListener::bind(dir.path().join("discord-ipc-0")).unwrap());
        let discord = UnixListener::bind(flatpak.join("discord-ipc-0")).unwrap();

        let mut p = Presence::new("123");
        let doing = Doing {
            plain: "Editing a model",
            ..Default::default()
        };
        let mut o = Options {
            on: true,
            ..Options::default()
        };
        p.show(o, doing.clone());

        let (mut s, _) = discord.accept().unwrap();
        let (op, hello) = read(&mut s).unwrap();
        assert_eq!((op, &hello["client_id"]), (HANDSHAKE, &json!("123")));
        s = write(s, FRAME, json!({ "cmd": "DISPATCH", "evt": "READY" }));
        let (op, set) = read(&mut s).unwrap();
        assert_eq!((op, &set["cmd"]), (FRAME, &json!("SET_ACTIVITY")));
        assert_eq!(set["args"]["activity"]["details"], "Editing a model");
        assert_eq!(set["args"]["pid"], std::process::id());
        // A ping in between gets its answer.
        s = write(s, PING, json!({ "n": 1 }));
        assert_eq!(read(&mut s).unwrap(), (PONG, json!({ "n": 1 })));
        s = write(s, FRAME, json!({ "evt": null, "nonce": set["nonce"] }));
        until("Shown", || p.status() == Status::Shown);

        // Switched off: the connection closes, which takes it off the profile.
        o.on = false;
        p.show(o, doing.clone());
        assert!(read(&mut s).is_none());
        until("Off", || p.status() == Status::Off);

        // On again, with an application Discord doesn't know.
        o.on = true;
        p.show(o, doing);
        let (mut s, _) = discord.accept().unwrap();
        read(&mut s).unwrap();
        write(
            s,
            CLOSE,
            json!({ "code": 4000, "message": "Invalid Client ID" }),
        );
        until("Refused", || {
            p.status() == Status::Refused("Invalid Client ID".into())
        });
    }
}
