//! The daemon as its clients see it: a socket speaking the shoji protocol.
//!
//! Each test starts a daemon in a temporary directory and talks to it the way the app,
//! the CLI or an agent would. Programs are `/bin/sh -c '…'` with an environment of only
//! `PATH`. Every wait has a timeout, so a broken daemon fails a test instead of hanging
//! it.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

use shoji_daemon::{Daemon, DaemonLock};
use shoji_protocol::DaemonPaths;
use shoji_protocol::{
    self as wire, ClientMessage, DaemonMessage, ErrorCode, FrameReader, PROTOCOL_VERSION,
    ProtocolVersion, client_message, daemon_message, event, reply, request, send_input,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// How long any one condition may take before the test fails.
const TIMEOUT: Duration = Duration::from_secs(10);

/// A daemon serving in a temporary directory, stopped when dropped.
struct TestDaemon {
    paths: DaemonPaths,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    _lock: DaemonLock,
    _temp: tempfile::TempDir,
}

impl TestDaemon {
    fn start() -> Self {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let paths = DaemonPaths::new(temp.path().join("state"), temp.path().join("logs"))
            .expect("temporary paths are short");
        let lock = DaemonLock::acquire(&paths).expect("takes the lock");
        let daemon = Daemon::bind(&paths).expect("binds the socket");
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(daemon.run(async {
            let _ = stopped.await;
        }));
        Self {
            paths,
            stop: Some(stop),
            task: Some(task),
            _lock: lock,
            _temp: temp,
        }
    }

    async fn connect(&self) -> Client {
        let mut client = Client::open(self.socket()).await;
        let hello = client.hello(PROTOCOL_VERSION).await;
        assert_eq!(hello.refusal, None, "the daemon accepts the client");
        client
    }

    fn socket(&self) -> &Path {
        self.paths.socket()
    }

    /// Stops the daemon and waits until it has ended its sessions.
    async fn stop(mut self) {
        let _ = self.stop.take().expect("not stopped yet").send(());
        timeout(TIMEOUT, self.task.take().expect("not stopped yet"))
            .await
            .expect("the daemon stops in time")
            .expect("the daemon doesn't panic");
    }
}

/// A client connection, keeping events that arrive while it waits for a reply.
struct Client {
    stream: UnixStream,
    frames: FrameReader,
    buffer: Box<[u8]>,
    next_id: u64,
    events: VecDeque<event::Event>,
}

impl Client {
    async fn open(socket: &Path) -> Self {
        Self {
            stream: UnixStream::connect(socket).await.expect("connects"),
            frames: FrameReader::new(),
            buffer: vec![0; 64 * 1024].into_boxed_slice(),
            next_id: 0,
            events: VecDeque::new(),
        }
    }

    async fn send(&mut self, message: client_message::Message) {
        let mut frame = Vec::new();
        shoji_protocol::write_frame(
            &ClientMessage {
                message: Some(message),
            },
            &mut frame,
        )
        .expect("fits a frame");
        self.stream.write_all(&frame).await.expect("writes");
    }

    /// The next message, or `None` if the daemon closed the connection.
    async fn receive(&mut self) -> Option<daemon_message::Message> {
        let read = async {
            loop {
                if let Some(message) = self
                    .frames
                    .next_message::<DaemonMessage>()
                    .expect("the daemon sends valid frames")
                {
                    return Some(message.message.expect("set"));
                }
                match self.stream.read(&mut self.buffer).await {
                    Ok(0) | Err(_) => return None,
                    Ok(len) => self.frames.push(&self.buffer[..len]),
                }
            }
        };
        timeout(TIMEOUT, read)
            .await
            .expect("a message arrives in time")
    }

    async fn hello(&mut self, version: ProtocolVersion) -> wire::DaemonHello {
        self.send(client_message::Message::Hello(wire::ClientHello {
            version: Some(version),
            build_id: "test".into(),
            client_name: "shoji-daemon-tests".into(),
        }))
        .await;
        match self.receive().await {
            Some(daemon_message::Message::Hello(hello)) => hello,
            other => panic!("expected the daemon's hello, got {other:?}"),
        }
    }

    /// Sends a request and returns its reply, keeping the events that come first.
    async fn request(&mut self, body: request::Body) -> reply::Result {
        self.next_id += 1;
        let id = self.next_id;
        self.send(client_message::Message::Request(wire::Request {
            id,
            body: Some(body),
        }))
        .await;
        loop {
            match self.receive().await {
                Some(daemon_message::Message::Reply(reply)) => {
                    assert_eq!(reply.request_id, id, "replies come in order");
                    return reply.result.expect("set");
                }
                Some(daemon_message::Message::Event(event)) => {
                    self.events.push_back(event.event.expect("set"));
                }
                other => panic!("expected a reply, got {other:?}"),
            }
        }
    }

    async fn ok(&mut self, body: request::Body) {
        let result = self.request(body).await;
        assert_eq!(result, reply::Result::Done(wire::Done {}));
    }

    async fn error(&mut self, body: request::Body) -> wire::Error {
        match self.request(body).await {
            reply::Result::Error(error) => error,
            other => panic!("expected an error, got {other:?}"),
        }
    }

    async fn next_event(&mut self) -> event::Event {
        if let Some(event) = self.events.pop_front() {
            return event;
        }
        match self.receive().await {
            Some(daemon_message::Message::Event(event)) => event.event.expect("set"),
            other => panic!("expected an event, got {other:?}"),
        }
    }

    /// Creates a session running `/bin/sh -c script` and returns it.
    async fn create(&mut self, name: &str, script: &str) -> wire::Session {
        self.create_with(wire::CreateSession {
            name: name.into(),
            pane: Some(wire::PaneSpec {
                command: vec!["/bin/sh".into(), "-c".into(), script.into()],
                working_directory: "/".into(),
                environment: [("PATH".into(), "/bin:/usr/bin".into())].into(),
            }),
            size: None,
        })
        .await
    }

    async fn create_with(&mut self, create: wire::CreateSession) -> wire::Session {
        match self.request(request::Body::CreateSession(create)).await {
            reply::Result::Session(session) => session,
            other => panic!("expected the new session, got {other:?}"),
        }
    }

    async fn sessions(&mut self) -> Vec<wire::Session> {
        match self
            .request(request::Body::ListSessions(wire::ListSessions {}))
            .await
        {
            reply::Result::Sessions(list) => list.sessions,
            other => panic!("expected sessions, got {other:?}"),
        }
    }

    async fn attach(&mut self, pane: u64) {
        self.ok(request::Body::Attach(wire::Attach {
            pane_id: pane,
            paced: false,
        }))
        .await;
    }

    async fn type_text(&mut self, pane: u64, text: &str) {
        self.ok(input(pane, send_input::Input::Text(text.into())))
            .await;
    }

    async fn capture(&mut self, pane: u64, scrollback_lines: u32) -> String {
        match self
            .request(request::Body::CapturePane(wire::CapturePane {
                pane_id: pane,
                scrollback_lines,
            }))
            .await
        {
            reply::Result::CapturedText(captured) => captured.text,
            other => panic!("expected text, got {other:?}"),
        }
    }

    /// Waits until the pane's screen shows `text`, asking for it rather than attaching,
    /// so attached panes' events are left alone.
    async fn wait_for_capture(&mut self, pane: u64, text: &str) {
        let shown = async {
            while !self.capture(pane, 0).await.contains(text) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(TIMEOUT, shown)
            .await
            .unwrap_or_else(|_| panic!("the screen shows {text:?} in time"));
    }
}

fn input(pane: u64, input: send_input::Input) -> request::Body {
    request::Body::SendInput(wire::SendInput {
        pane_id: pane,
        input: Some(input),
    })
}

fn pane_of(session: &wire::Session) -> u64 {
    session.panes.first().expect("a session has a pane").id
}

fn code(error: &wire::Error) -> ErrorCode {
    ErrorCode::try_from(error.code).expect("a known code")
}

/// A client's copy of an attached pane's screen, built from its events.
#[derive(Default)]
struct Mirror {
    rows: Vec<String>,
    size: Option<wire::GridSize>,
    title: Option<String>,
    exit: Option<wire::ExitStatus>,
    /// The history generation, oldest row and top row.
    history: (u64, u64, u64),
}

impl Mirror {
    fn apply(&mut self, event: event::Event) {
        match event {
            event::Event::ScreenUpdate(update) => {
                let size = update.size.expect("set");
                self.rows.resize(size.rows as usize, String::new());
                self.size = Some(size);
                self.history = (update.history_generation, update.oldest_row, update.top_row);
                for row in update.rows {
                    self.rows[row.index as usize] = row.row.expect("set").text;
                }
            }
            event::Event::TitleChanged(changed) => self.title = Some(changed.title),
            event::Event::PaneExited(exited) => self.exit = exited.status,
            event::Event::PaneClosed(closed) => panic!("the mirrored pane closed: {closed:?}"),
        }
    }

    fn contains(&self, text: &str) -> bool {
        self.rows.iter().any(|row| row.contains(text))
    }

    /// Applies `client`'s events until `done` holds.
    async fn wait_until(&mut self, client: &mut Client, done: impl Fn(&Self) -> bool) {
        while !done(self) {
            let event = client.next_event().await;
            self.apply(event);
        }
    }

    async fn wait_for_text(&mut self, client: &mut Client, text: &str) {
        self.wait_until(client, |mirror| mirror.contains(text))
            .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handshake_tells_the_client_the_daemons_version() {
    let daemon = TestDaemon::start();
    let mut client = Client::open(daemon.socket()).await;
    let hello = client.hello(PROTOCOL_VERSION).await;
    assert_eq!(hello.version, Some(PROTOCOL_VERSION));
    assert_ne!(hello.build_id, "");
    assert_eq!(hello.refusal, None);
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_of_another_major_version_is_refused() {
    let daemon = TestDaemon::start();
    let mut client = Client::open(daemon.socket()).await;
    let next = ProtocolVersion {
        major: PROTOCOL_VERSION.major + 1,
        minor: 0,
    };
    let refusal = client.hello(next).await.refusal.expect("refused");
    assert_eq!(code(&refusal), ErrorCode::VersionMismatch);
    assert_eq!(client.receive().await, None, "the daemon hangs up");
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_before_hello_is_refused() {
    let daemon = TestDaemon::start();
    let mut client = Client::open(daemon.socket()).await;
    client
        .send(client_message::Message::Request(wire::Request {
            id: 1,
            body: Some(request::Body::ListSessions(wire::ListSessions {})),
        }))
        .await;
    match client.receive().await {
        Some(daemon_message::Message::Hello(hello)) => {
            assert_eq!(
                code(&hello.refusal.expect("refused")),
                ErrorCode::InvalidRequest
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(client.receive().await, None, "the daemon hangs up");
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attached_client_sees_output_and_drives_input() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let session = client
        .create(
            "work",
            "printf 'ready\\n'; read line; echo \"got:$line\"; sleep 1000",
        )
        .await;
    assert_eq!(session.name, "work");
    let pane = pane_of(&session);
    client.attach(pane).await;

    let mut screen = Mirror::default();
    screen.wait_for_text(&mut client, "ready").await;
    assert_eq!(
        screen.size,
        Some(wire::GridSize {
            rows: 24,
            columns: 80
        }),
        "the first update lists every row of the default size"
    );
    client.type_text(pane, "hello").await;
    let enter = wire::KeyEvent {
        code: "Enter".into(),
        ..wire::KeyEvent::default()
    };
    client.ok(input(pane, send_input::Input::Key(enter))).await;
    screen.wait_for_text(&mut client, "got:hello").await;
    assert!(client.capture(pane, 0).await.contains("got:hello"));
    daemon.stop().await;
}

impl Client {
    async fn stats(&mut self) -> wire::Stats {
        match self
            .request(request::Body::GetStats(wire::GetStats {}))
            .await
        {
            reply::Result::Stats(stats) => stats,
            other => panic!("expected stats, got {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stats_count_each_panes_bytes_and_each_clients_updates() {
    let daemon = TestDaemon::start();
    let mut watcher = daemon.connect().await;
    let session = watcher
        .create(
            "work",
            "printf ready; read line; echo \"got:$line\"; sleep 1000",
        )
        .await;
    let pane = pane_of(&session);
    watcher.attach(pane).await;
    let mut screen = Mirror::default();
    screen.wait_for_text(&mut watcher, "ready").await;
    watcher.type_text(pane, "hi\r").await;
    screen.wait_for_text(&mut watcher, "got:hi").await;

    let mut asker = daemon.connect().await;
    // The writer records an update's latency just after sending it, so the last may
    // not be counted yet.
    let stats = timeout(TIMEOUT, async {
        loop {
            let stats = asker.stats().await;
            if stats.clients[0]
                .output_latency
                .is_some_and(|latency| latency.count > 0)
            {
                return stats;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the watcher's updates are timed");

    let [pane_stats] = stats.panes.as_slice() else {
        panic!("one pane: {stats:?}");
    };
    assert_eq!(pane_stats.pane_id, pane);
    assert_eq!(pane_stats.input_bytes, 3, "{pane_stats:?}");
    assert!(
        pane_stats.output_bytes >= "readygot:hi".len() as u64,
        "{pane_stats:?}"
    );
    let input = pane_stats.input_latency.expect("set");
    assert_eq!(input.count, 1, "{input:?}");
    assert!(
        input.p50_nanos > 0 && input.p50_nanos <= input.max_nanos,
        "{input:?}"
    );

    let [watching, asking] = stats.clients.as_slice() else {
        panic!("two clients: {stats:?}");
    };
    assert!(watching.connection < asking.connection);
    assert_eq!(watching.client_name, "shoji-daemon-tests");
    assert!(watching.screen_updates >= 2, "{watching:?}");
    let output = watching.output_latency.expect("set");
    assert!(
        output.count >= 1 && output.count < watching.screen_updates,
        "the first update, of the whole screen, isn't timed: {watching:?}"
    );
    assert!(output.p99_nanos <= output.max_nanos, "{output:?}");
    assert_eq!(asking.screen_updates, 0);
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paced_client_gets_more_only_once_it_has_shown_the_last() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let session = client
        .create("work", "read line; echo \"got:$line\"; sleep 1000")
        .await;
    let pane = pane_of(&session);
    client
        .ok(request::Body::Attach(wire::Attach {
            pane_id: pane,
            paced: true,
        }))
        .await;
    let mut screen = Mirror::default();
    screen.apply(client.next_event().await);

    client.type_text(pane, "hi\r").await;
    client.wait_for_capture(pane, "got:hi").await;
    assert!(
        client.events.is_empty(),
        "nothing more until the client has shown the first update: {:?}",
        client.events
    );

    let shown = || request::Body::ScreenShown(wire::ScreenShown { pane_id: pane });
    client.ok(shown()).await;
    client.ok(shown()).await;
    screen.wait_for_text(&mut client, "got:hi").await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saying_a_screen_was_shown_twice_lets_through_only_one_round() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let session = client
        .create(
            "work",
            "read a; echo \"first:$a\"; read b; echo \"second:$b\"; sleep 1000",
        )
        .await;
    let pane = pane_of(&session);
    client
        .ok(request::Body::Attach(wire::Attach {
            pane_id: pane,
            paced: true,
        }))
        .await;
    let mut screen = Mirror::default();
    screen.apply(client.next_event().await);
    let shown = || request::Body::ScreenShown(wire::ScreenShown { pane_id: pane });
    client.ok(shown()).await;
    // The second says nothing new: no round has been sent since the first.
    client.ok(shown()).await;

    client.type_text(pane, "one\r").await;
    screen.apply(client.next_event().await);
    client.type_text(pane, "two\r").await;
    client.wait_for_capture(pane, "second:two").await;
    assert!(
        client.events.is_empty(),
        "nothing more until the client has shown the last round: {:?}",
        client.events
    );

    client.ok(shown()).await;
    screen.wait_for_text(&mut client, "second:two").await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_attached_client_hears_that_a_pane_was_killed() {
    let daemon = TestDaemon::start();
    let mut killer = daemon.connect().await;
    let mut watcher = daemon.connect().await;
    let session = killer.create("work", "sleep 1000").await;
    let pane = pane_of(&session);
    killer.attach(pane).await;
    // Paced and never saying it has shown anything, so it's stuck after its first round.
    watcher
        .ok(request::Body::Attach(wire::Attach {
            pane_id: pane,
            paced: true,
        }))
        .await;

    killer
        .ok(request::Body::KillPane(wire::KillPane { pane_id: pane }))
        .await;
    for client in [&mut killer, &mut watcher] {
        let closed = timeout(TIMEOUT, async {
            loop {
                if let event::Event::PaneClosed(closed) = client.next_event().await {
                    return closed;
                }
            }
        })
        .await
        .expect("the client hears that the pane closed");
        assert_eq!(
            closed,
            wire::PaneClosed {
                pane_id: pane,
                failed: false
            }
        );
    }
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attaching_again_starts_over_with_every_row() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let session = client.create("work", "echo ready; sleep 1000").await;
    let pane = pane_of(&session);
    let attach = || {
        request::Body::Attach(wire::Attach {
            pane_id: pane,
            paced: true,
        })
    };
    client.wait_for_capture(pane, "ready").await;
    client.ok(attach()).await;
    let event::Event::ScreenUpdate(first) = client.next_event().await else {
        panic!("expected a screen update");
    };
    assert_eq!(first.rows.len(), 24, "the first update lists every row");

    // Never having said the first was shown, the client attaches again and gets the whole
    // screen anew.
    client.ok(attach()).await;
    let event::Event::ScreenUpdate(update) = client.next_event().await else {
        panic!("expected a screen update");
    };
    assert_eq!(update.rows.len(), 24, "every row of the screen");
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sessions_survive_their_client_disconnecting() {
    let daemon = TestDaemon::start();
    let mut first = daemon.connect().await;
    let session = first
        .create("", "read line; echo \"kept:$line\"; sleep 1000")
        .await;
    let pane = pane_of(&session);
    assert_eq!(
        session.name,
        session.id.to_string(),
        "an unnamed session takes its id"
    );
    first.type_text(pane, "this\r").await;
    drop(first);

    let mut second = daemon.connect().await;
    let sessions = second.sessions().await;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, session.id);
    second.attach(pane).await;
    Mirror::default()
        .wait_for_text(&mut second, "kept:this")
        .await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_gets_a_clean_environment_with_its_id() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let session = client
        .create_with(wire::CreateSession {
            name: String::new(),
            pane: Some(wire::PaneSpec {
                command: vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "echo \"[$SHOJI_PANE|$TERM|$FROM_CLIENT|$PWD]\"; env | wc -l; sleep 1000"
                        .into(),
                ],
                working_directory: "/usr".into(),
                environment: [("FROM_CLIENT".into(), "yes".into())].into(),
            }),
            size: Some(wire::GridSize {
                rows: 10,
                columns: 60,
            }),
        })
        .await;
    let pane = pane_of(&session);
    client.attach(pane).await;
    let mut screen = Mirror::default();
    let expected = format!("[{pane}|xterm-256color|yes|/usr]");
    screen.wait_for_text(&mut client, &expected).await;
    assert_eq!(screen.rows.len(), 10);
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exited_program_is_reported_and_refuses_input() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let pane = pane_of(&client.create("", "echo bye; exit 3").await);
    client.attach(pane).await;
    let mut screen = Mirror::default();
    screen
        .wait_until(&mut client, |mirror| mirror.exit.is_some())
        .await;
    assert_eq!(
        screen.exit,
        Some(wire::ExitStatus {
            status: Some(wire::exit_status::Status::Code(3))
        })
    );
    assert!(screen.contains("bye"), "the last screen is kept");

    let error = client
        .error(input(pane, send_input::Input::Text("x".into())))
        .await;
    assert_eq!(code(&error), ErrorCode::PaneExited);
    let listed = client.sessions().await;
    assert!(listed[0].panes[0].exit_status.is_some());
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killing_is_idempotent_and_ends_the_session_with_its_last_pane() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let kept = client.create("kept", "sleep 1000").await;
    let killed = client.create("killed", "sleep 1000").await;
    let pane = pane_of(&killed);

    let kill_pane = || request::Body::KillPane(wire::KillPane { pane_id: pane });
    client.ok(kill_pane()).await;
    client.ok(kill_pane()).await;
    let names: Vec<String> = client
        .sessions()
        .await
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["kept"]);

    let error = client
        .error(input(pane, send_input::Input::Text("x".into())))
        .await;
    assert_eq!(code(&error), ErrorCode::PaneExited, "{error:?}");
    let error = client
        .error(request::Body::Attach(wire::Attach {
            pane_id: 999,
            ..wire::Attach::default()
        }))
        .await;
    assert_eq!(code(&error), ErrorCode::PaneNotFound);
    assert_eq!(error.details.get("pane").map(String::as_str), Some("999"));

    let kill_session = |id| request::Body::KillSession(wire::KillSession { session_id: id });
    client.ok(kill_session(kept.id)).await;
    client.ok(kill_session(kept.id)).await;
    let error = client.error(kill_session(999)).await;
    assert_eq!(code(&error), ErrorCode::SessionNotFound);
    assert_eq!(client.sessions().await, []);
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_names_are_unique_until_their_session_ends() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let first = client.create("work", "sleep 1000").await;

    let create = |name: &str| {
        request::Body::CreateSession(wire::CreateSession {
            name: name.into(),
            ..wire::CreateSession::default()
        })
    };
    let error = client.error(create("work")).await;
    assert_eq!(code(&error), ErrorCode::NameTaken, "{error:?}");
    assert_eq!(error.details.get("name").map(String::as_str), Some("work"));
    let error = client.error(create("7")).await;
    assert_eq!(code(&error), ErrorCode::InvalidRequest, "{error:?}");
    for bad in ["a\nb".to_owned(), "x".repeat(257)] {
        let error = client.error(create(&bad)).await;
        assert_eq!(code(&error), ErrorCode::InvalidRequest, "{error:?}");
    }
    assert_eq!(
        client
            .create(&"x".repeat(256), "sleep 1000")
            .await
            .name
            .len(),
        256
    );

    let unnamed = client.create("", "sleep 1000").await;
    let also_unnamed = client.create("", "sleep 1000").await;
    assert_eq!(unnamed.name, unnamed.id.to_string());
    assert_eq!(also_unnamed.name, also_unnamed.id.to_string());

    client
        .ok(request::Body::KillSession(wire::KillSession {
            session_id: first.id,
        }))
        .await;
    assert_eq!(client.create("work", "sleep 1000").await.name, "work");
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resize_reaches_the_program_and_bad_sizes_are_refused() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let pane = pane_of(&client.create("", "read line; stty size; sleep 1000").await);
    client.attach(pane).await;
    let resize = |rows, columns| {
        request::Body::ResizePane(wire::ResizePane {
            pane_id: pane,
            size: Some(wire::GridSize { rows, columns }),
        })
    };
    client.ok(resize(30, 100)).await;
    client.type_text(pane, "\r").await;
    let mut screen = Mirror::default();
    screen.wait_for_text(&mut client, "30 100").await;
    assert_eq!(screen.rows.len(), 30);

    for (rows, columns) in [(0, 80), (24, 0), (5000, 80)] {
        let error = client.error(resize(rows, columns)).await;
        assert_eq!(code(&error), ErrorCode::InvalidRequest);
    }
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn title_changes_are_events() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let pane = pane_of(
        &client
            .create(
                "",
                "read line; printf '\\033]0;%s\\007' \"$line\"; sleep 1000",
            )
            .await,
    );
    client.attach(pane).await;
    client.type_text(pane, "building\r").await;
    let mut screen = Mirror::default();
    screen
        .wait_until(&mut client, |mirror| mirror.title.is_some())
        .await;
    assert_eq!(screen.title.as_deref(), Some("building"));
    assert_eq!(client.sessions().await[0].panes[0].title, "building");
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn capture_includes_the_scrollback_asked_for() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let pane = pane_of(
        &client
            .create_with(wire::CreateSession {
                name: String::new(),
                pane: Some(wire::PaneSpec {
                    command: vec![
                        "/bin/sh".into(),
                        "-c".into(),
                        "for i in 1 2 3 4 5 6; do echo line$i; done; read line".into(),
                    ],
                    working_directory: "/".into(),
                    environment: HashMap::new(),
                }),
                size: Some(wire::GridSize {
                    rows: 3,
                    columns: 20,
                }),
            })
            .await,
    );
    client.attach(pane).await;
    Mirror::default().wait_for_text(&mut client, "line6").await;
    assert_eq!(client.capture(pane, 0).await, "line5\nline6");
    assert_eq!(client.capture(pane, 2).await, "line3\nline4\nline5\nline6");
    assert!(client.capture(pane, 1000).await.starts_with("line1\n"));
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scrollback_rows_are_fetched_by_row_number() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    let pane = pane_of(
        &client
            .create_with(wire::CreateSession {
                name: String::new(),
                pane: Some(wire::PaneSpec {
                    command: vec![
                        "/bin/sh".into(),
                        "-c".into(),
                        "for i in 0 1 2 3 4 5; do echo line$i; done; read line".into(),
                    ],
                    working_directory: "/".into(),
                    environment: HashMap::new(),
                }),
                size: Some(wire::GridSize {
                    rows: 3,
                    columns: 20,
                }),
            })
            .await,
    );
    client.attach(pane).await;
    let mut mirror = Mirror::default();
    mirror.wait_for_text(&mut client, "line5").await;
    // Six lines and the line the cursor waits on; the screen shows the last three.
    let (generation, oldest_row, top_row) = mirror.history;
    assert_ne!(generation, 0);
    assert_eq!((oldest_row, top_row), (0, 4));

    let fetch = |pane_id, history_generation, first_row, count| {
        request::Body::FetchRows(wire::FetchRows {
            pane_id,
            history_generation,
            first_row,
            count,
        })
    };
    let reply::Result::Rows(rows) = client.request(fetch(pane, generation, 1, 100)).await else {
        panic!("expected rows");
    };
    assert_eq!((rows.history_generation, rows.first_row), (generation, 1));
    let texts: Vec<&str> = rows.rows.iter().map(|row| row.text.trim_end()).collect();
    assert_eq!(texts, ["line1", "line2", "line3", "line4", "line5", ""]);

    let error = client.error(fetch(pane, generation + 1, 0, 1)).await;
    assert_eq!(code(&error), ErrorCode::HistoryChanged);
    assert_eq!(error.details["history_generation"], generation.to_string());
    let error = client.error(fetch(pane + 100, generation, 0, 1)).await;
    assert_eq!(code(&error), ErrorCode::PaneNotFound);
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_this_daemon_cannot_serve_are_errors_not_disconnects() {
    let daemon = TestDaemon::start();
    let mut client = daemon.connect().await;
    client.next_id += 1;
    client
        .send(client_message::Message::Request(wire::Request {
            id: client.next_id,
            body: None,
        }))
        .await;
    match client.receive().await {
        Some(daemon_message::Message::Reply(reply)) => match reply.result {
            Some(reply::Result::Error(error)) => {
                assert_eq!(code(&error), ErrorCode::Unsupported);
            }
            other => panic!("expected an error, got {other:?}"),
        },
        other => panic!("expected a reply, got {other:?}"),
    }

    let error = client
        .error(request::Body::CreateSession(wire::CreateSession {
            name: "tab\there".into(),
            ..wire::CreateSession::default()
        }))
        .await;
    assert_eq!(code(&error), ErrorCode::InvalidRequest);
    let error = client
        .error(request::Body::CreateSession(wire::CreateSession {
            pane: Some(wire::PaneSpec {
                command: vec!["/no/such/program".into()],
                working_directory: "/".into(),
                environment: HashMap::new(),
            }),
            ..wire::CreateSession::default()
        }))
        .await;
    assert_eq!(code(&error), ErrorCode::SpawnFailed);
    assert!(
        client.sessions().await.is_empty(),
        "nothing half-made is left"
    );
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn garbled_client_is_disconnected_without_affecting_others() {
    let daemon = TestDaemon::start();
    let mut good = daemon.connect().await;
    let pane = pane_of(
        &good
            .create("", "read line; echo \"ok:$line\"; sleep 1000")
            .await,
    );

    let mut bad = daemon.connect().await;
    bad.stream
        .write_all(&[0, 0, 0, 3, 0xff, 0xff, 0xff])
        .await
        .expect("writes");
    assert_eq!(bad.receive().await, None, "the daemon hangs up on garbage");

    good.attach(pane).await;
    good.type_text(pane, "still\r").await;
    Mirror::default().wait_for_text(&mut good, "ok:still").await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn client_that_stops_reading_slows_no_one_and_gets_the_latest_screen() {
    let daemon = TestDaemon::start();
    let mut stalled = daemon.connect().await;
    let flood = pane_of(&stalled.create("", "yes flood").await);
    stalled.attach(flood).await;
    // The stalled client reads nothing from here on, while the pane floods.

    let mut active = daemon.connect().await;
    let echo = pane_of(&active.create("", "cat").await);
    active.attach(echo).await;
    let mut screen = Mirror::default();
    let mut slowest = Duration::ZERO;
    for round in 0..20 {
        let marker = format!("round{round}");
        let started = Instant::now();
        active.type_text(echo, &format!("{marker}\r")).await;
        screen.wait_for_text(&mut active, &marker).await;
        slowest = slowest.max(started.elapsed());
    }
    assert!(
        slowest < Duration::from_millis(500),
        "echo took up to {slowest:?} beside a stalled client"
    );

    // Catching up delivers the current screen, not every screen the flood produced.
    stalled
        .ok(input(flood, send_input::Input::Text("\x03".into())))
        .await;
    let mut caught_up = Mirror::default();
    caught_up
        .wait_until(&mut stalled, |mirror| mirror.contains("flood"))
        .await;
    daemon.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_the_daemon_ends_its_sessions_and_removes_the_socket() {
    let daemon = TestDaemon::start();
    let socket = daemon.socket().to_owned();
    let mut client = daemon.connect().await;
    client.create("", "sleep 1000").await;
    daemon.stop().await;
    assert!(!socket.exists());
    assert_eq!(client.receive().await, None, "clients are disconnected");
}
