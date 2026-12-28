#![cfg(feature = "maven")]

use std::{net::TcpListener, sync::mpsc, thread, time::Duration};

use nsh_native_deps::maven::{Repositories, Source};

#[test]
fn a_silent_repository_fails_instead_of_hanging() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    let (sent, done) = mpsc::channel();
    thread::spawn(move || {
        let mut source = Repositories::new(&[url]).unwrap();
        let _ = sent.send(source.get("a/b/1/b-1.pom").map(|_| ()));
    });
    let result = done
        .recv_timeout(Duration::from_secs(90))
        .expect("still waiting for a repository that never answers");
    assert!(
        result.is_err(),
        "a repository that never answered succeeded"
    );
}
