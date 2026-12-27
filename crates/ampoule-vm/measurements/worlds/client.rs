//! A guest fixture. Hold the reply while the caller snapshots at the stdin read.
use std::io::{Read, Write};

fn main() {
    let mut stream = std::net::TcpStream::connect("127.0.0.1:8080").expect("guest proxy");
    stream
        .write_all(
            b"GET http://stand-in.test/data HTTP/1.1\r\nHost: stand-in.test\r\n\
              Authorization: Bearer ampoule-placeholder-TOKEN\r\nConnection: close\r\n\r\n",
        )
        .expect("write request");
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).expect("read response");
    drop(stream);
    assert!(reply.starts_with(b"HTTP/1.1 200"));
    assert!(reply.ends_with(b"verified"));
    println!("received");
    std::io::stdin().read_exact(&mut [0]).expect("resume input");
    std::hint::black_box(reply);
}
