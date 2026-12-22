//! Authenticated local TCP and private process pipes.
#![cfg(feature = "automation")]
use meneau::{
    automation::{AutomationOptions, AutomationServer, AutomationTransport},
    prelude::*,
    testing::TestSession,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Probe;
impl View for Probe {
    fn view(&self, ui: &Ui<Self>) -> Node {
        div()
            .size_full()
            .key("root")
            .on_activate(ui.action(|_, tx| tx.notify()))
            .into_node()
    }
}
fn serve(options: AutomationOptions) {
    let mut s = TestSession::new().unwrap();
    let id = s.mount(Probe).unwrap();
    AutomationServer::bind(options)
        .unwrap()
        .serve(&mut s, id)
        .unwrap();
}
fn call(io: &mut BufReader<TcpStream>, payload: Value) -> Value {
    writeln!(io.get_mut(), "{payload}").unwrap();
    let mut line = String::new();
    io.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}
fn loopback(test: impl FnOnce(SocketAddrV4, String) + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let mut session = TestSession::new().unwrap();
    let id = session.mount(Probe).unwrap();
    let server = AutomationServer::bind(
        AutomationOptions::new(AutomationTransport::Loopback { port: 0 })
            .on_bound(move |addr, secret| tx.send((addr, secret.to_owned())).unwrap()),
    )
    .unwrap();
    let stop = server.stop_handle();
    let thread = std::thread::spawn(move || {
        let (addr, secret) = rx.recv().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(addr, secret)));
        stop();
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
    });
    server.serve(&mut session, id).unwrap();
    thread.join().unwrap();
}
fn connect(addr: SocketAddrV4) -> BufReader<TcpStream> {
    let socket = TcpStream::connect_timeout(&addr.into(), Duration::from_secs(5)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(7)))
        .unwrap();
    BufReader::new(socket)
}
fn auth(credential: &str) -> Value {
    json!({"jsonrpc":"2.0","id":2,"method":"authenticate","params":{"token":credential}})
}
#[test]
fn idle_unauthenticated_peer_times_out_and_the_listener_recovers() {
    loopback(|addr, secret| {
        let mut idle = connect(addr);
        idle.get_mut().write_all(b"{").unwrap();
        assert_eq!(idle.read_line(&mut String::new()).unwrap(), 0);
        assert_eq!(call(&mut connect(addr), auth(&secret))["result"], true);
    });
}
#[test]
fn unauthenticated_disconnect_and_bad_token_do_not_disable_ui_automation() {
    loopback(|addr, secret| {
        drop(connect(addr));
        let mut rejected = connect(addr);
        assert_eq!(call(&mut rejected, auth("wrong"))["error"]["code"], -32001);
        assert_eq!(rejected.read_line(&mut String::new()).unwrap(), 0);
        for _ in 0..2 {
            let mut client = connect(addr);
            assert_eq!(call(&mut client, auth(&secret))["result"], true);
            let click = json!({"jsonrpc":"2.0","id":3,"method":"click","params":{"key":"root"}});
            assert_eq!(call(&mut client, click)["result"]["committed"], true);
        }
    });
}
#[test]
fn a04_a05_a06_loopback_authentication_explicit_ipv4_and_frame_limits() {
    loopback(|addr, secret| {
        assert_eq!(*addr.ip(), Ipv4Addr::LOCALHOST);
        assert_ne!(addr.port(), 0);
        assert_eq!(secret.len(), 44);
        let query = json!({"jsonrpc":"2.0","id":1,"method":"query_semantic_tree"});
        assert_eq!(
            call(&mut connect(addr), query.clone())["error"]["code"],
            -32001
        );
        let mut io = connect(addr);
        assert_eq!(call(&mut io, auth(&secret))["result"], true);
        assert!(call(&mut io, query)["result"]["nodes"].is_array());
        assert_eq!(
            call(
                &mut io,
                json!({"jsonrpc":"2.0","id":3,"method":"find","Origin":"https://example.invalid"})
            )["error"]["code"],
            -32600
        );
        io.get_mut()
            .write_all(&vec![b' '; 1024 * 1024 + 1])
            .unwrap();
        let mut line = String::new();
        io.read_line(&mut line).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap()["error"]["code"],
            -32600
        );
    });
}

#[test]
fn a01_a02_a03_stdio_parent_pipe_and_explicit_activation() {
    const CHILD: &str = "MENEAU_AUTOMATION_TRANSPORT_TEST";
    if let Ok(mode) = std::env::var(CHILD) {
        // With one test thread libtest leaves its progress prefix on stdout.
        println!();
        if mode == "stdio" {
            serve(AutomationOptions::new(AutomationTransport::Stdio))
        } else {
            let mut s = TestSession::new().unwrap();
            s.mount(Probe).unwrap();
        }
        return;
    }
    for mode in ["unbound", "stdio"] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a01_a02_a03_stdio_parent_pipe_and_explicit_activation",
                "--nocapture",
            ])
            .env(CHILD, mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        if mode == "stdio" {
            let mut pipe = child.stdin.take().unwrap();
            pipe.write_all(b"invalid\n").unwrap();
            writeln!(
                pipe,
                "{}",
                json!({"jsonrpc":"2.0","method":"find","params":{"key":"root"},"id":1})
            )
            .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let stdout = String::from_utf8(out.stdout).unwrap();
        let replies: Vec<Value> = stdout
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        if mode == "stdio" {
            assert_eq!(replies.len(), 2);
            assert_eq!(replies[0]["error"]["code"], -32700);
            assert_eq!(replies[1]["result"]["key"], "root");
        } else {
            assert!(replies.is_empty());
        }
    }
}
