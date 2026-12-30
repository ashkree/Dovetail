//! The bridge over HTTP, so the page can run in an ordinary browser while it is being built. Debug
//! builds only, and only with sample data: it answers any program on this computer.
//!
//! The calls of `bridge.rs` but `ask_shown`, as a browser tab closes without asking.
//! Each is a POST with its arguments as JSON; pictures are a GET, as the page's `<img>` asks. `subscribe` answers with an endless list of events
//! (`text/event-stream`).

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use dovetail_api::agent::AgentId;
use serde::Deserialize;

use crate::bridge::Bridge;
use crate::picture::Pictures;

/// Where Vite's dev server expects it (`ui/vite.config.ts`).
const PORT: u16 = 47_816;

#[derive(Deserialize)]
struct SliceArgs {
    agent: String,
    from: u32,
    count: u32,
}

#[derive(Deserialize)]
struct ActArgs {
    act: crate::act::Act,
}

/// Serves `bridge` until the process is stopped.
pub fn run(bridge: Bridge, pictures: Arc<Pictures>) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))?;
    println!("Sample data is ready. Now run `npm run dev` in crates/dovetail-gui/ui.");
    let bridge = Arc::new(bridge);
    for stream in listener.incoming() {
        let (stream, bridge) = (stream?, Arc::clone(&bridge));
        let pictures = Arc::clone(&pictures);
        // An error is a browser that went away.
        thread::spawn(move || drop(answer(&bridge, &pictures, stream)));
    }
    Ok(())
}

fn answer(bridge: &Bridge, pictures: &Pictures, mut stream: TcpStream) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut length = 0;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = Vec::new();
    reader.take(length).read_to_end(&mut body)?;

    match path.as_str() {
        "/bridge/subscribe" => {
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")?;
            bridge.subscribe(Box::new(move |msg| {
                let json = serde_json::to_string(msg).unwrap_or_default();
                (&stream)
                    .write_all(format!("data: {json}\n\n").as_bytes())
                    .is_ok()
            }));
            Ok(())
        }
        "/bridge/chat_slice" => match serde_json::from_slice::<SliceArgs>(&body) {
            Ok(args) => {
                let slice = bridge.chat_slice(AgentId(args.agent), args.from, args.count);
                respond(&mut stream, "200 OK", &serde_json::to_string(&slice)?)
            }
            Err(e) => respond(&mut stream, "400 Bad Request", &e.to_string()),
        },
        "/bridge/act" => match serde_json::from_slice::<ActArgs>(&body) {
            Ok(args) => {
                bridge.act(args.act);
                respond(&mut stream, "200 OK", "null")
            }
            Err(e) => respond(&mut stream, "400 Bad Request", &e.to_string()),
        },
        _ if path.starts_with("/bridge/picture/") => {
            let there = path.trim_start_matches("/bridge/picture").parse();
            let answer = pictures.answer(&there.unwrap_or_default());
            write!(stream, "HTTP/1.1 {}\r\n", answer.status())?;
            for (name, value) in answer.headers() {
                write!(stream, "{name}: {}\r\n", value.to_str().unwrap_or_default())?;
            }
            write!(stream, "Connection: close\r\n\r\n")?;
            stream.write_all(answer.body())
        }
        _ => respond(&mut stream, "404 Not Found", "no such call"),
    }
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
