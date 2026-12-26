//! What the tests of pages in WebKit share.
use std::collections::HashMap;
use std::io::Read as _;
use std::net::TcpListener;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use objc2_foundation::{NSDate, NSRunLoop};

/// WebKit answers on the main thread's run loop.
pub fn turn() {
    NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.01));
}

/// The processes that run web pages on this Mac, each with its processor share in percent.
#[allow(dead_code)]
pub fn page_processes() -> HashMap<u32, f32> {
    let ps = Command::new("/bin/ps")
        .args(["-Axo", "pid=,pcpu=,comm="])
        .output()
        .unwrap();
    let listed = String::from_utf8_lossy(&ps.stdout);
    let pages = listed
        .lines()
        .filter(|line| line.contains("WebKit.WebContent"));
    pages
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            Some((pid, words.next()?.replace(',', ".").parse().ok()?))
        })
        .collect()
}

/// A server that must hear nothing.
#[allow(dead_code)]
pub struct Listener {
    pub port: u16,
    heard: Arc<AtomicUsize>,
}

#[allow(dead_code)]
impl Listener {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut request = [0; 256];
                let read = stream.unwrap().read(&mut request).unwrap_or(0);
                println!("heard: {}", String::from_utf8_lossy(&request[..read]));
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self { port, heard }
    }

    pub fn heard(&self) -> usize {
        self.heard.load(Ordering::SeqCst)
    }
}

/// Every way out a page could try.
#[allow(dead_code)]
pub fn reaching_out(port: u16) -> String {
    let at = format!("127.0.0.1:{port}");
    format!(
        r#"<!doctype html><meta http-equiv="refresh" content="1; url=http://{at}/refresh">
<link rel="stylesheet" href="http://{at}/css"><script src="http://{at}/script"></script>
<img src="http://{at}/img"><iframe src="http://{at}/frame"></iframe>
<style>@import url("http://{at}/import"); body {{ background: url("http://{at}/bg") }}</style>
<form id="f" action="http://{at}/form"></form>
<script>
fetch("http://{at}/fetch").catch(() => {{}});
try {{ new WebSocket("ws://{at}/socket"); }} catch {{}}
try {{ navigator.sendBeacon("http://{at}/beacon"); }} catch {{}}
try {{ new EventSource("http://{at}/events"); }} catch {{}}
try {{ new RTCPeerConnection({{ iceServers: [{{ urls: "stun:{at}" }}] }}); }} catch {{}}
try {{ window.open("http://{at}/open"); }} catch {{}}
setTimeout(() => document.getElementById("f").submit(), 100);
setTimeout(() => {{ location.href = "http://{at}/leave"; }}, 200);
</script>"#
    )
}
