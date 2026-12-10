//! One client connection: the handshake, then requests and events until either side
//! closes it.
//!
//! The connection reads requests one at a time and answers each before reading the
//! next, so a client's input reaches its panes in the order it was sent. Everything the
//! daemon sends goes through one bounded outbox to a writer task. Each pane the client
//! attached to has a task of its own that waits for the pane's screen to change and
//! then sends what changed since its last update: when the client reads slowly, that
//! task waits on the outbox while changes pile up in the pane as one update, so a slow
//! client gets the latest screen, never a backlog. A paced attachment also waits after
//! each round for the client to say it has shown it, so a client that draws gets one
//! update per frame however fast the pane changes.
//!
//! Each connection keeps its client's counters ([`ClientStats`]): an update that shows
//! new output carries the time that output was read through the outbox, and the writer
//! records how long it took once the update is on the socket.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use prost::Message;
use shoji_protocol::{
    self as wire, BUILD_ID, FrameError, FrameReader, MAX_FRAME_BYTES, PROTOCOL_VERSION,
    client_message, daemon_message, event, reply, request,
};
use shoji_vt::{Cursor, GridSize, History};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tracing::{debug, error, info};

use crate::account::Account;
use crate::sessions::{SessionId, Sessions};
use crate::stats::{ClientStats, Clients};
use crate::wire::{
    RequestError, grid_size, grid_size_or_default, key_event, session_name, wire_client_stats,
    wire_cursor, wire_exit_status, wire_pane_stats, wire_row, wire_rows, wire_session, wire_size,
};
use crate::{Pane, PaneId, PaneStatus, ScreenUpdate, ScreenVersion};

/// The most rows one `FetchRows` returns, so a reply stays well inside a frame for
/// ordinary rows; rarer heavy rows (many styles or graphemes) are trimmed to fit.
const MAX_FETCHED_ROWS: u32 = 500;

/// How long a client has to say hello after connecting.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a closing connection gets to send what's left in its outbox.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);

/// How many messages can wait to be written before senders wait in turn.
const OUTBOX: usize = 64;

/// How much is read from the socket at a time.
const READ_CHUNK: usize = 64 * 1024;

/// How many bytes of queued messages are gathered into one write.
const WRITE_BATCH: usize = 256 * 1024;

/// What the daemon shares with every connection.
#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) sessions: Sessions,
    pub(crate) account: Account,
    pub(crate) clients: Arc<Clients>,
}

/// Why a connection ended other than by the client closing it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ConnectionError {
    #[error("reading from the client failed")]
    Read(#[source] io::Error),
    #[error("writing to the client failed")]
    Write(#[source] io::Error),
    #[error("the client sent a bad frame")]
    Frame(#[from] FrameError),
    #[error("the client didn't say hello in time")]
    HandshakeTimeout,
    #[error("the client was refused: {0}")]
    Refused(String),
    #[error("the client sent a message that isn't a request")]
    NotARequest,
}

/// Serves one client, the daemon's `connection`th, until it disconnects or breaks the
/// protocol.
pub(crate) async fn serve(
    stream: UnixStream,
    shared: Arc<Shared>,
    connection: u64,
) -> Result<(), ConnectionError> {
    let stats = Arc::new(ClientStats::new(connection));
    let _listed = shared.clients.register(Arc::clone(&stats));
    let (read, write) = stream.into_split();
    let (outbox, outbox_rx) = mpsc::channel(OUTBOX);
    let mut writer = tokio::spawn(write_messages(write, outbox_rx, Arc::clone(&stats)));
    let mut connection = Connection {
        reader: MessageReader::new(read),
        outbox,
        shared,
        stats,
        attachments: HashMap::new(),
    };
    let result = tokio::select! {
        result = connection.run() => result,
        written = &mut writer => return match written {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(ConnectionError::Write(error)),
            Err(_) => Err(ConnectionError::Write(io::Error::other("the writer task failed"))),
        },
    };
    // Dropping the connection stops its attachments and closes the outbox, so the writer
    // finishes once it has sent what's queued, such as a refusal.
    drop(connection);
    if timeout(FLUSH_TIMEOUT, &mut writer).await.is_err() {
        writer.abort();
    }
    result
}

struct Connection {
    reader: MessageReader,
    outbox: mpsc::Sender<Outgoing>,
    shared: Arc<Shared>,
    stats: Arc<ClientStats>,
    attachments: HashMap<PaneId, Attachment>,
}

/// A message on its way to the client.
struct Outgoing {
    message: wire::DaemonMessage,
    /// For the last message of an update that shows new output: when the oldest of that
    /// output was read.
    shows_output_read_at: Option<Instant>,
}

impl From<wire::DaemonMessage> for Outgoing {
    fn from(message: wire::DaemonMessage) -> Self {
        Self {
            message,
            shows_output_read_at: None,
        }
    }
}

impl Connection {
    async fn run(&mut self) -> Result<(), ConnectionError> {
        let hello = match timeout(HANDSHAKE_TIMEOUT, self.reader.next()).await {
            Ok(Ok(Some(hello))) => hello,
            Ok(Ok(None)) => return Ok(()),
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(ConnectionError::HandshakeTimeout),
        };
        self.handshake(hello).await?;
        while let Some(message) = self.reader.next().await? {
            match message.message {
                Some(client_message::Message::Request(request)) => self.handle(request).await,
                Some(client_message::Message::Hello(_)) | None => {
                    return Err(ConnectionError::NotARequest);
                }
            }
        }
        Ok(())
    }

    /// Answers the client's hello, or refuses it.
    async fn handshake(&mut self, hello: wire::ClientMessage) -> Result<(), ConnectionError> {
        let refusal = match hello.message {
            Some(client_message::Message::Hello(hello)) => {
                let version = hello.version.unwrap_or_default();
                let _ = self.stats.name.set(hello.client_name.clone());
                info!(
                    client = ?loggable(&hello.client_name),
                    build = ?loggable(&hello.build_id),
                    version = %format_args!("{}.{}", version.major, version.minor),
                    "client said hello"
                );
                (!version.is_compatible_with(PROTOCOL_VERSION)).then(|| {
                    RequestError::new(
                        wire::ErrorCode::VersionMismatch,
                        format!(
                            "the client speaks protocol {}.{}, the daemon {}.{}",
                            version.major,
                            version.minor,
                            PROTOCOL_VERSION.major,
                            PROTOCOL_VERSION.minor
                        ),
                    )
                })
            }
            _ => Some(RequestError::invalid(
                "the first message on a connection must be a ClientHello",
            )),
        };
        let message = refusal.as_ref().map(ToString::to_string);
        self.send(daemon_message::Message::Hello(wire::DaemonHello {
            version: Some(PROTOCOL_VERSION),
            build_id: BUILD_ID.to_owned(),
            refusal: refusal.map(RequestError::into_wire),
        }))
        .await;
        match message {
            Some(message) => Err(ConnectionError::Refused(message)),
            None => Ok(()),
        }
    }

    /// Carries out one request and sends its reply.
    async fn handle(&mut self, request: wire::Request) {
        let mut attach = None;
        let result = match request.body {
            Some(body) => {
                debug!(request = request.id, access = ?body.access(), "request");
                self.carry_out(body, &mut attach).await
            }
            None => Err(RequestError::new(
                wire::ErrorCode::Unsupported,
                "this daemon doesn't know the request's kind",
            )),
        };
        let result = match result {
            Ok(result) => result,
            Err(error) => reply::Result::Error(error.into_wire()),
        };
        let mut reply = wire::DaemonMessage {
            message: Some(daemon_message::Message::Reply(wire::Reply {
                request_id: request.id,
                result: Some(result),
            })),
        };
        if reply.encoded_len() > MAX_FRAME_BYTES {
            let error = RequestError::invalid(format!(
                "the reply would be {} bytes, over the {MAX_FRAME_BYTES}-byte limit; ask for less",
                reply.encoded_len()
            ));
            reply.message = Some(daemon_message::Message::Reply(wire::Reply {
                request_id: request.id,
                result: Some(reply::Result::Error(error.into_wire())),
            }));
        }
        // The attachment starts after the reply is queued, so the client hears that it's
        // attached before the pane's first update.
        let _ = self.outbox.send(reply.into()).await;
        if let Some((pane, paced)) = attach {
            let id = pane.id();
            let shown = Arc::new(Notify::new());
            let task = tokio::spawn(forward(
                pane,
                self.outbox.clone(),
                paced.then(|| Arc::clone(&shown)),
                Arc::clone(&self.stats),
            ));
            self.attachments.insert(id, Attachment { task, shown });
        }
    }

    async fn carry_out(
        &mut self,
        body: request::Body,
        attach: &mut Option<(Arc<Pane>, bool)>,
    ) -> Result<reply::Result, RequestError> {
        use request::Body;

        let sessions = &self.shared.sessions;
        let done = Ok(reply::Result::Done(wire::Done {}));
        match body {
            Body::ListSessions(wire::ListSessions {}) => {
                let sessions = sessions.list().await;
                Ok(reply::Result::Sessions(wire::SessionList {
                    sessions: sessions.into_iter().map(wire_session).collect(),
                }))
            }
            Body::CreateSession(create) => {
                let name = session_name(create.name)?;
                let pane = create.pane.unwrap_or_default();
                let spec = self
                    .shared
                    .account
                    .pane_spec(&pane.command, &pane.working_directory, pane.environment)
                    .map_err(|error| RequestError::invalid(error.to_string()))?;
                let size = grid_size_or_default(create.size)?;
                let session = sessions.create(name, &spec, size)?;
                Ok(reply::Result::Session(wire_session(session)))
            }
            Body::KillSession(kill) => {
                sessions.kill_session(SessionId(kill.session_id)).await?;
                done
            }
            Body::KillPane(kill) => {
                let id = PaneId(kill.pane_id);
                self.attachments.remove(&id);
                sessions.kill_pane(id).await?;
                done
            }
            Body::ResizePane(resize) => {
                let id = PaneId(resize.pane_id);
                let size = grid_size(resize.size)?;
                let pane = running_pane(sessions, id)?;
                pane.resize(size)
                    .await
                    .map_err(|error| RequestError::from_pane(id, &error))?;
                done
            }
            Body::Attach(wire::Attach { pane_id, paced }) => {
                let id = PaneId(pane_id);
                let pane = sessions.pane(id)?;
                let attached = self
                    .attachments
                    .get(&id)
                    .is_some_and(|attachment| !attachment.task.is_finished());
                if !attached {
                    *attach = Some((pane, paced));
                }
                done
            }
            Body::Detach(wire::Detach { pane_id }) => {
                self.attachments.remove(&PaneId(pane_id));
                done
            }
            Body::ScreenShown(wire::ScreenShown { pane_id }) => {
                if let Some(attachment) = self.attachments.get(&PaneId(pane_id)) {
                    attachment.shown.notify_one();
                }
                done
            }
            Body::SendInput(send) => {
                self.send_input(send).await?;
                done
            }
            Body::CapturePane(capture) => {
                let id = PaneId(capture.pane_id);
                let pane = sessions.pane(id)?;
                let text = pane
                    .capture_text(capture.scrollback_lines.try_into().unwrap_or(usize::MAX))
                    .await
                    .map_err(|error| RequestError::from_pane(id, &error))?;
                Ok(reply::Result::CapturedText(wire::CapturedText { text }))
            }
            Body::FetchRows(fetch) => {
                let id = PaneId(fetch.pane_id);
                let pane = sessions.pane(id)?;
                let count = fetch.count.min(MAX_FETCHED_ROWS);
                let rows = fetch.first_row..fetch.first_row.saturating_add(count.into());
                let read = pane
                    .read_rows(fetch.history_generation, rows)
                    .await
                    .map_err(|error| RequestError::from_pane(id, &error))?;
                Ok(reply::Result::Rows(wire_rows(
                    fetch.history_generation,
                    &read,
                )))
            }
            Body::GetStats(wire::GetStats {}) => Ok(reply::Result::Stats(self.stats())),
        }
    }

    async fn send_input(&self, send: wire::SendInput) -> Result<(), RequestError> {
        let id = PaneId(send.pane_id);
        let pane = running_pane(&self.shared.sessions, id)?;
        let result = match send.input {
            Some(wire::send_input::Input::Key(key)) => pane.send_key(key_event(key)?).await,
            Some(wire::send_input::Input::Text(text)) => pane.write(text.into_bytes()).await,
            Some(wire::send_input::Input::Paste(text)) => pane.paste(text).await,
            None => return Err(RequestError::invalid("the input is missing")),
        };
        result.map_err(|error| RequestError::from_pane(id, &error))
    }

    /// Every pane's and connected client's counters.
    fn stats(&self) -> wire::Stats {
        let panes = self.shared.sessions.panes();
        let clients = self.shared.clients.list();
        wire::Stats {
            panes: panes.iter().map(|pane| wire_pane_stats(pane)).collect(),
            clients: clients
                .iter()
                .map(|client| wire_client_stats(client))
                .collect(),
        }
    }

    async fn send(&self, message: daemon_message::Message) {
        // A closed outbox means the writer stopped, which ends the connection anyway.
        let _ = self
            .outbox
            .send(
                wire::DaemonMessage {
                    message: Some(message),
                }
                .into(),
            )
            .await;
    }
}

/// A string a client sent, cut to a length fit for a log line. Logging it with `?`
/// escapes control characters.
fn loggable(text: &str) -> &str {
    const MAX_CHARS: usize = 64;
    text.char_indices()
        .nth(MAX_CHARS)
        .map_or(text, |(end, _)| &text[..end])
}

/// The pane with this id, if its program is still running.
fn running_pane(sessions: &Sessions, id: PaneId) -> Result<Arc<Pane>, RequestError> {
    let pane = sessions.pane(id)?;
    match pane.status() {
        PaneStatus::Exited(_) => Err(RequestError::pane_exited(id)),
        PaneStatus::Running | PaneStatus::Failed => Ok(pane),
    }
}

/// One attached pane: the task sending its events to the client, which stops when this
/// is dropped.
struct Attachment {
    task: JoinHandle<()>,
    /// Told when the client has shown the pane's latest events. Only a paced
    /// attachment's task waits for it.
    shown: Arc<Notify>,
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Sends `pane`'s events to `outbox` until the pane closes or the client goes away,
/// counting screen updates in `client`'s stats. With `shown`, the attachment is paced:
/// after each round of events it waits to be told the client has shown them.
///
/// Output latency runs from the later of reading the output and the client being ready
/// for it, so it measures the daemon, not the client's pace.
async fn forward(
    pane: Arc<Pane>,
    outbox: mpsc::Sender<Outgoing>,
    shown: Option<Arc<Notify>>,
    client: Arc<ClientStats>,
) {
    let id = pane.id();
    let mut changes = pane.subscribe();
    let mut version = ScreenVersion::default();
    let mut on_screen: Option<(GridSize, Cursor, History)> = None;
    let mut exit_sent = false;
    let mut ready_at = Instant::now();
    loop {
        // Marking the change seen before reading the screen means a change made while
        // reading wakes the next round rather than being missed.
        let status = *changes.borrow_and_update();
        let Ok(update) = pane.screen_update(version).await else {
            return;
        };
        version = update.version;
        let mut messages = Vec::new();
        let state = (update.size, update.cursor, update.history);
        if !update.rows.is_empty() || on_screen != Some(state) {
            on_screen = Some(state);
            screen_updates(id, &update, &mut messages);
            client.screen_updates.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(title) = update.title {
            messages.push(event::Event::TitleChanged(wire::TitleChanged {
                pane_id: id.0,
                title,
            }));
        }
        if let (PaneStatus::Exited(status), false) = (status, exit_sent) {
            exit_sent = true;
            messages.push(event::Event::PaneExited(wire::PaneExited {
                pane_id: id.0,
                status: Some(wire_exit_status(status)),
            }));
        }
        let sent_any = !messages.is_empty();
        let last = messages.len().saturating_sub(1);
        let output_read_at = update.output_read_at.map(|read_at| read_at.max(ready_at));
        for (index, message) in messages.into_iter().enumerate() {
            let message = Outgoing {
                message: wire::DaemonMessage {
                    message: Some(daemon_message::Message::Event(wire::Event {
                        event: Some(message),
                    })),
                },
                shows_output_read_at: output_read_at.filter(|_| index == last),
            };
            if outbox.send(message).await.is_err() {
                return;
            }
        }
        // If the pane closes meanwhile, the client's next `ScreenShown` or detaching
        // ends the wait.
        if let (Some(shown), true) = (&shown, sent_any) {
            shown.notified().await;
            ready_at = Instant::now();
        }
        if changes.changed().await.is_err() {
            return;
        }
    }
}

/// Adds the events for `update` to `out`: one screen update, or, if that wouldn't fit
/// in a frame, several, each with some of the rows.
fn screen_updates(id: PaneId, update: &ScreenUpdate, out: &mut Vec<event::Event>) {
    let rows: Vec<wire::ScreenRow> = update
        .rows
        .iter()
        .map(|(index, row)| wire::ScreenRow {
            index: (*index).into(),
            row: Some(wire_row(row)),
        })
        .collect();
    let message = |rows: Vec<wire::ScreenRow>| {
        event::Event::ScreenUpdate(wire::ScreenUpdate {
            pane_id: id.0,
            size: Some(wire_size(update.size)),
            rows,
            cursor: Some(wire_cursor(update.cursor)),
            top_row: update.history.top_row,
            oldest_row: update.history.oldest_row,
            history_generation: update.history.generation,
        })
    };
    split_to_fit(rows, &message, out);
}

/// Adds `make(rows)` to `out` if it fits in a frame, or else splits `rows` in halves
/// that do. A single row too large for a frame is sent anyway, and the writer drops it.
fn split_to_fit(
    mut rows: Vec<wire::ScreenRow>,
    make: &impl Fn(Vec<wire::ScreenRow>) -> event::Event,
    out: &mut Vec<event::Event>,
) {
    // The envelope around an event adds a few bytes; leave room for it.
    const LIMIT: usize = MAX_FRAME_BYTES - 64;
    let event = make(rows.clone());
    if rows.len() <= 1 || event_len(&event) <= LIMIT {
        out.push(event);
        return;
    }
    let second = rows.split_off(rows.len() / 2);
    split_to_fit(rows, make, out);
    split_to_fit(second, make, out);
}

fn event_len(event: &event::Event) -> usize {
    wire::Event {
        event: Some(event.clone()),
    }
    .encoded_len()
}

/// Reads client messages from the socket.
struct MessageReader {
    read: OwnedReadHalf,
    frames: FrameReader,
    buffer: Box<[u8]>,
}

impl MessageReader {
    fn new(read: OwnedReadHalf) -> Self {
        Self {
            read,
            frames: FrameReader::new(),
            buffer: vec![0; READ_CHUNK].into_boxed_slice(),
        }
    }

    /// The next message, or `None` once the client has closed its end.
    ///
    /// A frame that doesn't hold a message fails the connection: without its request id
    /// there's no way to say which request was wrong.
    async fn next(&mut self) -> Result<Option<wire::ClientMessage>, ConnectionError> {
        loop {
            if let Some(message) = self.frames.next_message()? {
                return Ok(Some(message));
            }
            let len = self
                .read
                .read(&mut self.buffer)
                .await
                .map_err(ConnectionError::Read)?;
            if len == 0 {
                return Ok(None);
            }
            self.frames.push(&self.buffer[..len]);
        }
    }
}

/// Writes the outbox's messages to the socket, several per write when they queue up,
/// until the outbox closes. Records in `stats` how long the output each message shows
/// took to reach the socket.
async fn write_messages(
    mut write: OwnedWriteHalf,
    mut outbox: mpsc::Receiver<Outgoing>,
    stats: Arc<ClientStats>,
) -> io::Result<()> {
    let mut buffer = Vec::new();
    let mut output_read_at = Vec::new();
    while let Some(message) = outbox.recv().await {
        buffer.clear();
        output_read_at.clear();
        frame(&message, &mut buffer, &mut output_read_at);
        while buffer.len() < WRITE_BATCH {
            let Ok(message) = outbox.try_recv() else {
                break;
            };
            frame(&message, &mut buffer, &mut output_read_at);
        }
        write.write_all(&buffer).await?;
        for read_at in &output_read_at {
            stats.output_latency.record(read_at.elapsed());
        }
    }
    write.shutdown().await
}

/// Adds `outgoing`'s frame to `buffer`, and when the output it shows was read to
/// `output_read_at`.
fn frame(outgoing: &Outgoing, buffer: &mut Vec<u8>, output_read_at: &mut Vec<Instant>) {
    output_read_at.extend(outgoing.shows_output_read_at);
    if let Err(error) = shoji_protocol::write_frame(&outgoing.message, buffer) {
        // Senders keep messages within a frame; only a single enormous row gets here.
        error!(%error, "dropped a message too large for a frame");
    }
}
