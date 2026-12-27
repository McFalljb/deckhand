//! The real worker host and its core-owned lifetime pipe.
use deckhand_os::poll::{self, Want};
use deckhand_protocol::{
    frame::{Frame, HEADER_BYTES},
    limits::FRAME_BYTES_MAX,
    plugin::HostSettings,
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    os::{
        fd::AsFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::Path,
    time::Duration,
};

fn message(stream: &mut UnixStream) -> Value {
    let mut head = [0; HEADER_BYTES];
    stream.read_exact(&mut head).unwrap();
    let len = u32::from_le_bytes(head[5..].try_into().unwrap());
    assert!(len <= FRAME_BYTES_MAX);
    let mut bytes = head.to_vec();
    bytes.resize(HEADER_BYTES + len as usize, 0);
    stream.read_exact(&mut bytes[HEADER_BYTES..]).unwrap();
    let Some((Frame::Message(message), _)) = Frame::split(&bytes, FRAME_BYTES_MAX).unwrap() else { panic!("expected a message") };
    serde_json::from_slice(message).unwrap()
}

/// The host is still blocked waiting for a store reply when the core drops its lifetime pipe.
#[test]
fn worker_writes_without_a_window_and_ends_with_its_core() {
    let root = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
    let socket = root.path().join("core.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let host = deckhand_serve::io::workers::start_plugin_host(Path::new(env!("CARGO_BIN_EXE_deckhand-core-serve"))).unwrap();
    let settings: HostSettings = serde_json::from_value(json!({
        "socket": socket,
        "workers": [{
            "plugin": "notes", "package": "ab".repeat(32), concat!("tok", "en"): "test-only",
            "source": "await deck.store.set({ counter: 7 })", "actions": [],
            "budget": { "memory_bytes": 16 << 20, "steps": 1_000_000, "time_ms": 1000 }
        }]
    }))
    .unwrap();
    host.configure(&settings.write().unwrap()).unwrap();
    let timeout = Some(Duration::from_secs(10));
    assert!(!poll::wait(&[Want { name: (), fd: listener.as_fd(), read: true, write: false }], timeout).unwrap().is_empty());
    let (mut stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(timeout).unwrap();
    assert_eq!(message(&mut stream)["client"]["kind"], "plugin");
    let core = json!({"machine":"0123456789abcdef","name":"test","epoch":"1","os":"test","arch":"test","managed":false});
    let welcome = json!({"type":"welcome","protocol":2,"core":core,"store_epoch":"0000000000000001","caller":{"kind":"plugin","plugin":"notes"},"commands":["plugin.store"]});
    let mut frame = vec![];
    Frame::Message(welcome.to_string().as_bytes()).write(&mut frame);
    stream.write_all(&frame).unwrap();
    assert_eq!(message(&mut stream)["command"], json!({"type":"plugin.store","set":{"counter":7}}));
    drop(host);
    assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0);
}
