use codegg_protocol::core::{CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope};
use codegg_protocol::frames::{ClientHello, CoreFrame};
use dashmap::mapref::entry::Entry;
use dashmap::DashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{
    AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadHalf,
    WriteHalf,
};
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex, Notify, OwnedSemaphorePermit, Semaphore};

use crate::{ClientError, FrontendDescriptor};

const EVENT_CAPACITY: usize = 256;
/// The capacity of the dropped-event report channel.
///
/// A gap is rare and must not be lost, so the channel is generous relative to
/// its traffic. A consumer that still manages to fall behind it is told so
/// through the channel's own lag signal rather than silently losing the
/// report.
const GAP_CAPACITY: usize = 64;
const REQUEST_CAPACITY: usize = 1024;
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
trait LocalIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> LocalIo for T {}
type BoxLocalIo = Box<dyn LocalIo>;
type PendingRequest = (
    oneshot::Sender<Result<CoreResponse, ClientError>>,
    OwnedSemaphorePermit,
);

struct PendingRequestGuard {
    request_id: String,
    pending: Arc<DashMap<String, PendingRequest>>,
}

/// Loss-aware transport event for projection-primary session drivers.
///
/// A broadcast lag is delivered as [`ClientEvent::Lagged`] with the exact
/// daemon-reported drop count. Drivers must stop applying live events on
/// `Lagged` and resume/resync from their retained canonical cursor; the
/// transport never replays the dropped events itself.
#[derive(Debug, Clone)]
pub enum ClientEvent {
    /// One normally delivered daemon event envelope (boxed: envelopes
    /// are large and lag/close signals must stay small).
    Event(Box<EventEnvelope<CoreEvent>>),
    /// The subscriber lagged the shared broadcast by `dropped` events.
    Lagged { dropped: u64 },
    /// The daemon reported that it dropped `dropped` events from this
    /// connection's event stream.
    ///
    /// The daemon's event log is a bounded broadcast: a connection that falls
    /// behind it loses events, and the daemon says so rather than letting the
    /// consumer believe its stream was complete. A consumer that pairs a tool
    /// call with its completion must treat this as a reason to mark the
    /// affected span unmeasured.
    Gap { dropped: u64 },
    /// The transport closed; no further events will arrive.
    Closed,
}

impl Drop for PendingRequestGuard {
    fn drop(&mut self) {
        self.pending.remove(&self.request_id);
    }
}

/// Multiplexed local CoreFrame client. One reader owns the stream read half;
/// request waiters and event subscribers are bounded and connection-scoped.
#[derive(Clone)]
pub struct LocalSocketClient {
    endpoint: String,
    descriptor: FrontendDescriptor,
    writer: Arc<Mutex<Option<WriteHalf<BoxLocalIo>>>>,
    pending: Arc<DashMap<String, PendingRequest>>,
    request_slots: Arc<Semaphore>,
    events: broadcast::Sender<EventEnvelope<CoreEvent>>,
    /// Dropped-event reports the daemon sent on this connection.
    ///
    /// The daemon's event log is a bounded broadcast, so a connection that
    /// falls behind loses events. The daemon reports that loss on the same
    /// stream it carries events on; this channel is where the client picks
    /// it up, so a consumer can mark the affected span unmeasured instead of
    /// pairing a tool call with a completion it never saw.
    gaps: broadcast::Sender<u64>,
    client_id: Arc<Mutex<Option<String>>>,
    daemon_id: Arc<Mutex<Option<String>>>,
    handshake_error: Arc<Mutex<Option<String>>>,
    hello_notify: Arc<Notify>,
    closed: Arc<AtomicBool>,
    reader_task: Arc<StdMutex<Option<tokio::task::JoinHandle<()>>>>,
    connection_generation: Arc<AtomicU64>,
}

impl LocalSocketClient {
    pub async fn connect(
        endpoint: impl Into<String>,
        descriptor: FrontendDescriptor,
    ) -> Result<Self, ClientError> {
        let endpoint = endpoint.into();
        let stream = open_local(&endpoint).await?;
        let (read, write) = tokio::io::split(stream);
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let (gaps, _) = broadcast::channel(GAP_CAPACITY);
        let pending = Arc::new(DashMap::<String, PendingRequest>::new());
        let client = Self {
            endpoint,
            descriptor,
            writer: Arc::new(Mutex::new(Some(write))),
            pending: Arc::clone(&pending),
            request_slots: Arc::new(Semaphore::new(REQUEST_CAPACITY)),
            events: events.clone(),
            gaps: gaps.clone(),
            client_id: Arc::new(Mutex::new(None)),
            daemon_id: Arc::new(Mutex::new(None)),
            handshake_error: Arc::new(Mutex::new(None)),
            hello_notify: Arc::new(Notify::new()),
            closed: Arc::new(AtomicBool::new(false)),
            reader_task: Arc::new(StdMutex::new(None)),
            connection_generation: Arc::new(AtomicU64::new(0)),
        };
        client.spawn_reader(BufReader::new(read), pending, events, gaps);
        client.send_hello().await?;
        client.daemon_id().await?;
        Ok(client)
    }

    pub async fn reconnect(&self) -> Result<(), ClientError> {
        self.abort_reader_task();
        self.fail_pending();
        self.closed.store(true, Ordering::Release);
        *self.writer.lock().await = None;
        let stream = open_local(&self.endpoint).await?;
        let (read, write) = tokio::io::split(stream);
        *self.writer.lock().await = Some(write);
        self.closed.store(false, Ordering::Release);
        *self.client_id.lock().await = None;
        *self.daemon_id.lock().await = None;
        *self.handshake_error.lock().await = None;
        self.spawn_reader(
            BufReader::new(read),
            Arc::clone(&self.pending),
            self.events.clone(),
            self.gaps.clone(),
        );
        self.send_hello().await?;
        self.daemon_id().await?;
        Ok(())
    }

    pub async fn daemon_id(&self) -> Result<String, ClientError> {
        loop {
            if let Some(id) = self.daemon_id.lock().await.clone() {
                return Ok(id);
            }
            if let Some(error) = self.handshake_error.lock().await.clone() {
                return Err(ClientError::Handshake(error));
            }
            if self.closed.load(Ordering::Acquire) {
                return Err(ClientError::PeerClosed);
            }
            let notified = self.hello_notify.notified();
            if let Some(id) = self.daemon_id.lock().await.clone() {
                return Ok(id);
            }
            tokio::time::timeout(Duration::from_secs(5), notified)
                .await
                .map_err(|_| ClientError::Handshake("ServerHello timed out".into()))?;
        }
    }

    pub async fn client_id(&self) -> Option<String> {
        self.client_id.lock().await.clone()
    }

    /// Generation of the currently installed event/request connection.
    /// A reconnect increments it before new events can be observed.
    pub fn connection_generation(&self) -> u64 {
        self.connection_generation.load(Ordering::Acquire)
    }

    /// `true` once the reader task has observed peer death, a protocol
    /// version mismatch, or an explicit reconnect teardown. Event
    /// subscribers must treat this as terminal: the shared broadcast
    /// stays open while any client clone lives, so closure is not
    /// otherwise observable from a subscribed receiver.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Close this shared connection even while cloned handles still exist.
    ///
    /// Dropping the last clone closes it automatically, but lifecycle owners
    /// need an explicit close boundary so a delayed command or subscriber
    /// clone cannot keep a frontend registered after disconnect.
    pub async fn close(&self) {
        self.closed.store(true, Ordering::Release);
        *self.writer.lock().await = None;
        self.fail_pending();
        self.hello_notify.notify_waiters();
        let reader = self
            .reader_task
            .lock()
            .ok()
            .and_then(|mut task| task.take());
        if let Some(reader) = reader {
            reader.abort();
            let _ = reader.await;
        }
    }

    pub async fn request(
        &self,
        request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, ClientError> {
        let request_id = request.request_id.clone();
        let frame = CoreFrame::Request(request);
        let payload = serde_json::to_vec(&frame)?;
        let (tx, rx) = oneshot::channel();
        let permit = Arc::clone(&self.request_slots)
            .acquire_owned()
            .await
            .map_err(|_| ClientError::RequestCapacityClosed)?;
        match self.pending.entry(request_id.clone()) {
            Entry::Occupied(_) => return Err(ClientError::RequestConflict),
            Entry::Vacant(entry) => {
                entry.insert((tx, permit));
            }
        }
        let _pending_guard = PendingRequestGuard {
            request_id: request_id.clone(),
            pending: Arc::clone(&self.pending),
        };
        self.write_line(&payload).await?;
        rx.await.map_err(|_| ClientError::WaiterCancelled)?
    }

    pub fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
        let (tx, rx) = mpsc::channel(EVENT_CAPACITY);
        let mut events = self.events.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => {
                        if tx.send(event).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                    Err(broadcast::error::RecvError::Lagged(dropped)) => {
                        tracing::warn!(dropped, "native client event subscriber lagged");
                    }
                }
            }
        });
        rx
    }

    /// Loss-aware event subscription for projection-primary drivers.
    ///
    /// Unlike [`Self::subscribe`], broadcast lag is surfaced as a typed
    /// [`ClientEvent::Lagged`] condition and terminal closure as
    /// [`ClientEvent::Closed`] instead of being silently skipped. A
    /// projection driver must treat `Lagged` as authoritative
    /// resume/resync — never as lossless delivery.
    ///
    /// The daemon's own dropped-event report arrives as
    /// [`ClientEvent::Gap`]. The two conditions are different facts and both
    /// are carried: `Lagged` is this consumer's read side falling behind the
    /// shared broadcast, `Gap` is the daemon telling us it dropped events
    /// from the stream it sends us.
    pub fn subscribe_events(&self) -> mpsc::Receiver<ClientEvent> {
        let (tx, rx) = mpsc::channel(EVENT_CAPACITY);
        let mut events = self.events.subscribe();
        let mut gaps = self.gaps.subscribe();
        tokio::spawn(async move {
            loop {
                enum Next {
                    // The envelope is boxed: it is an order of magnitude
                    // larger than the other arms, and an unboxed variant
                    // would make every step of the loop carry its size.
                    Event(Box<EventEnvelope<CoreEvent>>),
                    Closed,
                    Lagged(u64),
                    Gap(u64),
                    /// The daemon's gap-report channel closed. The event
                    /// stream is still authoritative for the events it
                    /// carries, so the subscription continues on it.
                    GapChannelClosed,
                }
                let next = tokio::select! {
                    received = events.recv() => match received {
                        Ok(event) => Next::Event(Box::new(event)),
                        Err(broadcast::error::RecvError::Closed) => Next::Closed,
                        Err(broadcast::error::RecvError::Lagged(dropped)) => Next::Lagged(dropped),
                    },
                    received = gaps.recv() => match received {
                        Ok(dropped) => Next::Gap(dropped),
                        Err(broadcast::error::RecvError::Closed) => Next::GapChannelClosed,
                        Err(broadcast::error::RecvError::Lagged(dropped)) => Next::Gap(dropped),
                    },
                };
                match next {
                    Next::Event(event) => {
                        if tx.send(ClientEvent::Event(event)).await.is_err() {
                            break;
                        }
                    }
                    Next::Closed => {
                        let _ = tx.send(ClientEvent::Closed).await;
                        break;
                    }
                    Next::Lagged(dropped) => {
                        tracing::warn!(dropped, "native client event subscriber lagged");
                        if tx.send(ClientEvent::Lagged { dropped }).await.is_err() {
                            break;
                        }
                    }
                    Next::Gap(dropped) => {
                        if tx.send(ClientEvent::Gap { dropped }).await.is_err() {
                            break;
                        }
                    }
                    Next::GapChannelClosed => {}
                }
            }
        });
        rx
    }

    pub async fn subscribe_session_events(
        &self,
        session_id: String,
        from_event_seq: Option<u64>,
    ) -> Result<(), ClientError> {
        let client_id = self
            .client_id()
            .await
            .ok_or_else(|| ClientError::Handshake("ServerHello not received".into()))?;
        let frame = CoreFrame::Subscribe {
            client_id,
            session_id: Some(session_id),
            from_event_seq,
        };
        let payload = serde_json::to_vec(&frame)?;
        self.write_line(&payload).await
    }

    async fn send_hello(&self) -> Result<(), ClientError> {
        let frame = CoreFrame::ClientHello(ClientHello {
            client_name: self.descriptor.client_name.clone(),
            client_kind: self.descriptor.client_kind.clone(),
            protocol_version: self.descriptor.protocol_version,
            capabilities: self.descriptor.capabilities.clone(),
        });
        self.write_line(&serde_json::to_vec(&frame)?).await
    }

    async fn write_line(&self, bytes: &[u8]) -> Result<(), ClientError> {
        let mut guard = self.writer.lock().await;
        let writer = guard.as_mut().ok_or(ClientError::PeerClosed)?;
        writer
            .write_all(bytes)
            .await
            .map_err(ClientError::Transport)?;
        writer
            .write_all(b"\n")
            .await
            .map_err(ClientError::Transport)?;
        writer.flush().await.map_err(ClientError::Transport)
    }

    fn spawn_reader(
        &self,
        mut reader: BufReader<ReadHalf<BoxLocalIo>>,
        pending: Arc<DashMap<String, PendingRequest>>,
        events: broadcast::Sender<EventEnvelope<CoreEvent>>,
        gaps: broadcast::Sender<u64>,
    ) {
        let writer = Arc::clone(&self.writer);
        let client_id = Arc::clone(&self.client_id);
        let daemon_id = Arc::clone(&self.daemon_id);
        let handshake_error = Arc::clone(&self.handshake_error);
        let hello_notify = Arc::clone(&self.hello_notify);
        let closed = Arc::clone(&self.closed);
        let connection_generation = Arc::clone(&self.connection_generation);
        let generation = connection_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let task = tokio::spawn(async move {
            let mut line = Vec::new();
            loop {
                match read_bounded_line(&mut reader, &mut line).await {
                    Ok(0) => break,
                    Ok(_) if line.iter().all(|byte| byte.is_ascii_whitespace()) => continue,
                    Ok(_) => match serde_json::from_slice::<CoreFrame>(&line) {
                        Ok(CoreFrame::Response {
                            request_id,
                            response,
                        }) => {
                            if let Some((_, (waiter, _permit))) = pending.remove(&request_id) {
                                let _ = waiter.send(Ok(*response));
                            }
                        }
                        Ok(CoreFrame::Event(event)) => {
                            let _ = events.send(event);
                        }
                        Ok(CoreFrame::Error { code, message, .. })
                            if code == codegg_protocol::frames::EVENT_STREAM_GAP_CODE =>
                        {
                            // The daemon dropped events from this connection's
                            // stream. The count is the fact a consumer needs;
                            // a message that carries no count is still a gap,
                            // and is reported as one rather than as zero.
                            let dropped =
                                codegg_protocol::frames::event_stream_gap_dropped(&message)
                                    .unwrap_or(0);
                            let _ = gaps.send(dropped);
                        }
                        Ok(CoreFrame::ServerHello(hello)) => {
                            if hello.protocol_version != codegg_protocol::core::PROTOCOL_VERSION {
                                let error = format!(
                                    "protocol version mismatch (daemon {}, client {})",
                                    hello.protocol_version,
                                    codegg_protocol::core::PROTOCOL_VERSION
                                );
                                tracing::warn!(%error, "native client protocol version mismatch");
                                *handshake_error.lock().await = Some(error);
                                break;
                            }
                            *daemon_id.lock().await = Some(hello.daemon_id);
                            *client_id.lock().await = Some(hello.client_id.clone());
                            hello_notify.notify_waiters();
                            let subscribe = CoreFrame::Subscribe {
                                client_id: hello.client_id,
                                session_id: None,
                                from_event_seq: Some(0),
                            };
                            let Ok(bytes) = serde_json::to_vec(&subscribe) else {
                                break;
                            };
                            let mut guard = writer.lock().await;
                            let Some(writer) = guard.as_mut() else { break };
                            if writer.write_all(&bytes).await.is_err()
                                || writer.write_all(b"\n").await.is_err()
                                || writer.flush().await.is_err()
                            {
                                break;
                            }
                        }
                        Ok(CoreFrame::Ping) => {
                            let Ok(bytes) = serde_json::to_vec(&CoreFrame::Pong) else {
                                break;
                            };
                            let mut guard = writer.lock().await;
                            if let Some(writer) = guard.as_mut() {
                                let _ = writer.write_all(&bytes).await;
                                let _ = writer.write_all(b"\n").await;
                                let _ = writer.flush().await;
                            }
                        }
                        Ok(_) => {}
                        Err(error) => tracing::warn!(%error, "invalid native protocol frame"),
                    },
                    Err(error) => {
                        tracing::warn!(%error, "native client reader failed");
                        break;
                    }
                }
            }
            if connection_generation.load(Ordering::Acquire) == generation {
                closed.store(true, Ordering::Release);
                *writer.lock().await = None;
                fail_pending_waiters(&pending);
                hello_notify.notify_waiters();
            }
        });
        if let Ok(mut slot) = self.reader_task.lock() {
            if let Some(previous) = slot.replace(task) {
                previous.abort();
            }
        }
    }

    fn abort_reader_task(&self) {
        if let Ok(mut task) = self.reader_task.lock() {
            if let Some(task) = task.take() {
                task.abort();
            }
        }
    }

    fn fail_pending(&self) {
        fail_pending_waiters(&self.pending);
    }
}

impl Drop for LocalSocketClient {
    fn drop(&mut self) {
        if Arc::strong_count(&self.reader_task) != 1 {
            return;
        }
        self.abort_reader_task();
        self.fail_pending();
    }
}

fn fail_pending_waiters(pending: &DashMap<String, PendingRequest>) {
    let pending_ids: Vec<_> = pending.iter().map(|entry| entry.key().clone()).collect();
    for id in pending_ids {
        if let Some((_, (waiter, _permit))) = pending.remove(&id) {
            let _ = waiter.send(Err(ClientError::PeerClosed));
        }
    }
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut Vec<u8>,
) -> Result<usize, ClientError> {
    line.clear();
    loop {
        let (bytes_read, has_newline) = {
            let available = reader.fill_buf().await.map_err(ClientError::Transport)?;
            if available.is_empty() {
                return Ok(line.len());
            }
            let newline = available.iter().position(|byte| *byte == b'\n');
            let bytes_read = newline.map_or(available.len(), |index| index + 1);
            let frame_bytes = line.len().saturating_add(if newline.is_some() {
                bytes_read - 1
            } else {
                bytes_read
            });
            if frame_bytes > MAX_FRAME_BYTES {
                return Err(ClientError::Transport(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("native protocol frame exceeds {MAX_FRAME_BYTES} bytes"),
                )));
            }
            line.extend_from_slice(&available[..bytes_read]);
            (bytes_read, newline.is_some())
        };
        reader.consume(bytes_read);
        if has_newline {
            return Ok(line.len());
        }
    }
}

async fn open_local(endpoint: &str) -> Result<BoxLocalIo, ClientError> {
    let endpoint = crate::LocalEndpoint::parse(endpoint).map_err(ClientError::InvalidEndpoint)?;
    #[cfg(unix)]
    {
        let crate::LocalEndpoint::Unix(path) = endpoint;
        UnixStream::connect(path)
            .await
            .map(|stream| Box::new(stream) as BoxLocalIo)
            .map_err(ClientError::Connect)
    }
    #[cfg(windows)]
    {
        let crate::LocalEndpoint::WindowsPipe(name) = endpoint;
        let path = format!(r"\\.\pipe\{name}");
        let pipe = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(path)
            .map_err(ClientError::Connect)?;
        Ok(Box::new(pipe))
    }
    #[cfg(not(any(unix, windows)))]
    Err(ClientError::InvalidEndpoint(format!("{endpoint:?}")))
}

#[cfg(test)]
mod tests {
    use super::{open_local, read_bounded_line, MAX_FRAME_BYTES};
    use tokio::io::BufReader;

    #[tokio::test]
    async fn rejects_nonlocal_endpoint_schemes() {
        #[cfg(unix)]
        let endpoint = "tcp://127.0.0.1:80";
        #[cfg(windows)]
        let endpoint = "unix:///tmp/codegg.sock";
        assert!(matches!(
            open_local(endpoint).await,
            Err(crate::ClientError::InvalidEndpoint(_))
        ));
    }

    #[tokio::test]
    async fn rejects_unterminated_frame_over_limit() {
        let payload = vec![b'x'; MAX_FRAME_BYTES + 1];
        let mut reader = BufReader::new(payload.as_slice());
        let mut line = Vec::new();
        let error = read_bounded_line(&mut reader, &mut line)
            .await
            .expect_err("an over-cap frame must be rejected before its newline");
        assert!(matches!(
            error,
            crate::ClientError::Transport(ref source)
                if source.kind() == std::io::ErrorKind::InvalidData
        ));
        assert!(line.len() <= MAX_FRAME_BYTES);
    }
}
