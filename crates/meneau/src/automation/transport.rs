use super::*;
use protocol::{response, validate};
use std::{
    io::{BufRead, BufReader, IsTerminal, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
};

const MAX_FRAME: u64 = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
const CAPACITY: usize = 64;
type Sender = mpsc::SyncSender<Request>;

pub(super) struct Request {
    pub value: Value,
    deadline: Instant,
    responder: mpsc::SyncSender<Value>,
}
impl Request {
    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }
    pub fn reply(self, response: Value) {
        let _ = self.responder.try_send(response);
    }
}

pub(super) fn bind(
    options: AutomationOptions,
    listen: impl FnOnce(SocketAddrV4) -> io::Result<TcpListener>,
) -> Result<AutomationServer, AutomationError> {
    let (tx, queue) = mpsc::sync_channel(CAPACITY);
    let stop = Arc::new(AtomicBool::new(false));
    let signal = stop.clone();
    let worker = thread::Builder::new().name("meneau-local-rpc".into());
    let handle = match options.transport {
        AutomationTransport::Stdio => {
            if io::stdin().is_terminal() || io::stdout().is_terminal() {
                return Err(AutomationError::Interactive);
            }
            worker.spawn(move || {
                connection(io::stdin().lock(), io::stdout().lock(), None, &tx, &stop)
            })?
        }
        AutomationTransport::Loopback { port } => {
            let recipient = options
                .credentials
                .ok_or(AutomationError::MissingRecipient)?;
            let mut random = [0u8; 32];
            getrandom::fill(&mut random).map_err(|_| AutomationError::Entropy)?;
            let token = crate::verification::base64(&random);
            let listener = listen(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
            let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.local_addr()?.port());
            listener.set_nonblocking(true)?;
            recipient(addr, &token);
            worker.spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((socket, peer)) if peer.ip().is_loopback() => {
                            // Socket setup, authentication and I/O errors are local
                            // to this peer. Every new connection authenticates anew.
                            if socket.set_nonblocking(false).is_ok()
                                && socket
                                    .set_read_timeout(Some(Duration::from_millis(200)))
                                    .is_ok()
                                && socket.set_write_timeout(Some(TIMEOUT)).is_ok()
                            {
                                let input = Peer {
                                    socket: &socket,
                                    stop: &stop,
                                    started: None,
                                };
                                let _ = connection(input, &socket, Some(&token), &tx, &stop);
                            }
                        }
                        Ok(_) => {}
                        Err(_) => thread::sleep(Duration::from_millis(5)),
                    }
                }
                Ok(())
            })?
        }
    };
    Ok(AutomationServer {
        queue,
        stop: signal,
        worker: Some(handle),
    })
}

// An incomplete authentication line cannot monopolize the single worker by
// sending a byte just before every socket timeout. Check shutdown between reads.
struct Peer<'a> {
    socket: &'a TcpStream,
    stop: &'a AtomicBool,
    started: Option<Instant>,
}
impl Read for Peer<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Start counting at the read, excluding UI and response processing.
        let start = *self.started.get_or_insert_with(Instant::now);
        while !self.stop.load(Ordering::Acquire) && start.elapsed() < TIMEOUT {
            match self.socket.read(buf) {
                Ok(n) => {
                    if buf[..n].contains(&b'\n') {
                        self.started = None;
                    }
                    return Ok(n);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }
}

// Never include an authentication request, credential or user-controlled
// error string in a diagnostic. Compare all bytes of equal-length candidates.
fn authenticate(request: &Value, expected: &str) -> Result<Value, Fault> {
    let method = validate(request).map_err(|_| Fault::Unauthorized)?;
    if method != "authenticate" {
        return Err(Fault::Unauthorized);
    }
    let actual = request["params"]["token"]
        .as_str()
        .ok_or(Fault::Unauthorized)?;
    if actual.len() != expected.len()
        || actual
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |v, (a, b)| v | (a ^ b))
            != 0
    {
        return Err(Fault::Unauthorized);
    }
    Ok(json!(true))
}

// Each connection admits one outstanding request. The bounded UI mailbox
// additionally rejects producers without blocking when it is saturated.
fn submit(value: Value, tx: &Sender) -> Value {
    let (responder, rx) = mpsc::sync_channel(1);
    let id = json!({"id":value["id"]});
    let error = |e| response(&id, Err(e));
    match tx.try_send(Request {
        value,
        deadline: Instant::now() + TIMEOUT,
        responder,
    }) {
        Ok(()) => match rx.recv_timeout(TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => error(Fault::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => error(Fault::WindowClosed),
        },
        Err(mpsc::TrySendError::Full(_)) => error(Fault::QueueFull),
        Err(mpsc::TrySendError::Disconnected(_)) => error(Fault::WindowClosed),
    }
}
fn connection(
    input: impl Read,
    mut output: impl Write,
    mut token: Option<&str>,
    tx: &Sender,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut reader = BufReader::new(input);
    let mut bytes = Vec::new();
    while !stop.load(Ordering::Acquire) {
        bytes.clear();
        let n = reader
            .by_ref()
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut bytes)?;
        if n == 0 {
            return Ok(());
        }
        let oversized = n as u64 > MAX_FRAME;
        let reply = if oversized {
            response(&Value::Null, Err(Fault::InvalidRequest))
        } else {
            match serde_json::from_slice::<Value>(&bytes) {
                Err(_) => response(&Value::Null, Err(Fault::ParseError)),
                Ok(value) => {
                    if let Some(secret) = token {
                        let auth = authenticate(&value, secret);
                        if auth.is_ok() {
                            token = None
                        }
                        response(&value, auth)
                    } else {
                        submit(value, tx)
                    }
                }
            }
        };
        serde_json::to_writer(&mut output, &reply)?;
        output.write_all(b"\n")?;
        output.flush()?;
        if oversized || token.is_some() {
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unbound_and_missing_recipient_never_create_listener() {
        let count = std::cell::Cell::new(0);
        let options = AutomationOptions::new(AutomationTransport::Loopback { port: 0 });
        assert_eq!(count.get(), 0);
        let result = bind(options, |addr| {
            count.set(count.get() + 1);
            TcpListener::bind(addr)
        });
        assert!(matches!(result, Err(AutomationError::MissingRecipient)));
        assert_eq!(count.get(), 0);
    }
    #[test]
    fn backpressure_and_closed_receiver_return_rpc_errors() {
        let (tx, rx) = mpsc::sync_channel(0);
        let request = json!({"id":7});
        assert_eq!(submit(request.clone(), &tx)["error"]["code"], -32008);
        drop(rx);
        assert_eq!(submit(request, &tx)["error"]["code"], -32002);
    }
}
