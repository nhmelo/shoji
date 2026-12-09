//! Talking to the daemon: connecting to its socket, starting it when nothing answers,
//! the handshake, and requests with their replies.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use shoji_protocol::{
    Channel, ClientHello, ClientMessage, DaemonMessage, DaemonPaths, FrameReader, PROTOCOL_VERSION,
    Reply, Request, client_message, daemon_message, reply, request, write_frame,
};
use tracing::debug;

use crate::error::Error;

/// How long a started daemon has to answer on its socket.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// How long to keep trying after the daemon we started has exited. If it lost a race
/// with another client's daemon, that one is about to answer; otherwise it failed.
const AFTER_EXIT_TIMEOUT: Duration = Duration::from_secs(1);

/// How long to wait between attempts to connect to a starting daemon.
const CONNECT_INTERVAL: Duration = Duration::from_millis(10);

/// How long the daemon has to answer a request. Every request the CLI sends is quick,
/// so a daemon that takes longer is stuck.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// The daemon's executable, which sits beside the CLI's: in `Contents/Helpers/` in the
/// app bundle, and in Cargo's target directory during development.
const DAEMON_EXECUTABLE: &str = "shojid";

/// A connection to the daemon, past the handshake, ready for requests.
pub(crate) struct Connection {
    stream: UnixStream,
    frames: FrameReader,
    next_request_id: u64,
}

impl Connection {
    /// Connects to `channel`'s daemon, starting it first if none is running, and says
    /// hello.
    ///
    /// Several clients may start a daemon at once: the daemons settle who runs with
    /// their lock, and every client connects to the one that does.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Daemon`] if the daemon refuses the connection, as one speaking
    /// another protocol version does; otherwise an error saying why no daemon could be
    /// reached.
    pub(crate) fn open(channel: Channel) -> Result<Self, Error> {
        let paths = DaemonPaths::for_channel(channel)?;
        let stream = match connect(&paths)? {
            Some(stream) => stream,
            None => start_daemon(channel, &paths)?,
        };
        stream
            .set_read_timeout(Some(ANSWER_TIMEOUT))
            .map_err(Error::Io)?;
        let mut connection = Self {
            stream,
            frames: FrameReader::new(),
            next_request_id: 1,
        };
        connection.handshake()?;
        Ok(connection)
    }

    /// Sends one request and waits for its result.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Daemon`] if the daemon answers with an error, or another error
    /// if the connection fails.
    pub(crate) fn request(&mut self, body: request::Body) -> Result<reply::Result, Error> {
        let id = self.next_request_id;
        self.next_request_id += 1;
        self.send(client_message::Message::Request(Request {
            id,
            body: Some(body),
        }))?;
        match self.receive()? {
            daemon_message::Message::Reply(Reply {
                request_id,
                result: Some(result),
            }) if request_id == id => match result {
                reply::Result::Error(error) => Err(Error::Daemon(error)),
                result => Ok(result),
            },
            other => Err(Error::Protocol(format!(
                "expected the reply to request {id}, got {other:?}"
            ))),
        }
    }

    fn handshake(&mut self) -> Result<(), Error> {
        self.send(client_message::Message::Hello(ClientHello {
            version: Some(PROTOCOL_VERSION),
            build_id: env!("CARGO_PKG_VERSION").to_owned(),
            client_name: "shoji".to_owned(),
        }))?;
        match self.receive()? {
            daemon_message::Message::Hello(hello) => match hello.refusal {
                Some(refusal) => Err(Error::Daemon(refusal)),
                None => Ok(()),
            },
            other => Err(Error::Protocol(format!("expected a hello, got {other:?}"))),
        }
    }

    fn send(&mut self, message: client_message::Message) -> Result<(), Error> {
        let mut frame = Vec::new();
        write_frame(
            &ClientMessage {
                message: Some(message),
            },
            &mut frame,
        )
        // Requests carry at most what the user typed or piped in.
        .map_err(|error| Error::Io(io::Error::new(io::ErrorKind::InvalidInput, error)))?;
        self.stream.write_all(&frame).map_err(Error::Io)
    }

    /// Reads the next message from the daemon.
    fn receive(&mut self) -> Result<daemon_message::Message, Error> {
        let mut buffer = [0; 16 * 1024];
        loop {
            match self.frames.next_message::<DaemonMessage>() {
                Ok(Some(DaemonMessage {
                    message: Some(message),
                })) => return Ok(message),
                Ok(Some(DaemonMessage { message: None })) => {
                    return Err(Error::Protocol("an empty message".to_owned()));
                }
                Ok(None) => {}
                Err(error) => return Err(Error::Protocol(error.to_string())),
            }
            match self.stream.read(&mut buffer) {
                Ok(0) => return Err(Error::Disconnected),
                Ok(len) => self.frames.push(&buffer[..len]),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Err(Error::NoAnswer(ANSWER_TIMEOUT));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(Error::Io(error)),
            }
        }
    }
}

/// Connects to the daemon's socket, or returns `None` if no daemon is listening.
fn connect(paths: &DaemonPaths) -> Result<Option<UnixStream>, Error> {
    match UnixStream::connect(paths.socket()) {
        Ok(stream) => Ok(Some(stream)),
        // No socket, or one a stopped daemon left behind.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(source) => Err(Error::Connect {
            socket: paths.socket().to_owned(),
            source,
        }),
    }
}

/// Starts `channel`'s daemon and connects to it once it listens.
fn start_daemon(channel: Channel, paths: &DaemonPaths) -> Result<UnixStream, Error> {
    let executable = daemon_executable()?;
    debug!(executable = %executable.display(), %channel, "no daemon answered; starting one");
    let mut daemon = Command::new(&executable)
        .arg("--channel")
        .arg(channel.as_str())
        // Its own process group, so Ctrl-C in this terminal never reaches it. No
        // terminal descriptors: it outlives this terminal. Standard error explains an
        // early failure; once it runs, the daemon writes to its log instead.
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| Error::Spawn {
            path: executable.clone(),
            source,
        })?;
    let mut deadline = Instant::now() + START_TIMEOUT;
    let mut exited = false;
    loop {
        if let Some(stream) = connect(paths)? {
            return Ok(stream);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(not_started(&mut daemon, paths));
        }
        if !exited && matches!(daemon.try_wait(), Ok(Some(_))) {
            exited = true;
            deadline = deadline.min(now + AFTER_EXIT_TIMEOUT);
        }
        thread::sleep(CONNECT_INTERVAL);
    }
}

/// The error for a daemon that never answered, with what it wrote to standard error.
/// A daemon still running by then is stuck, so it's killed: it would hold the lock and
/// keep every later daemon from starting.
fn not_started(daemon: &mut Child, paths: &DaemonPaths) -> Error {
    if matches!(daemon.try_wait(), Ok(None)) {
        let _ = daemon.kill();
        let _ = daemon.wait();
    }
    let mut stderr = String::new();
    if let Some(mut pipe) = daemon.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    Error::NotStarted {
        stderr,
        log_dir: paths.log_dir().to_owned(),
    }
}

/// The daemon executable beside this one, following symbolic links to this one, so a
/// `shoji` linked into `PATH` still finds the daemon in its bundle.
fn daemon_executable() -> Result<PathBuf, Error> {
    let spawn_error = |source| Error::Spawn {
        path: PathBuf::from(DAEMON_EXECUTABLE),
        source,
    };
    let cli = std::env::current_exe().map_err(spawn_error)?;
    let cli = fs::canonicalize(cli).map_err(spawn_error)?;
    Ok(cli.with_file_name(DAEMON_EXECUTABLE))
}
