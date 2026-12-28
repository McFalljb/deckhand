//! Drive yamux even when nobody is opening streams: a stopped reader must not hold up control.
use super::quic::{Raw, STREAMS, bad};
use futures_io::{AsyncRead as Read, AsyncWrite as Write};
use std::{
    future::poll_fn,
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, ready},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::{Mutex, OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    task::JoinHandle,
};

pub(super) struct Mux {
    open: mpsc::Sender<oneshot::Sender<io::Result<Stream>>>,
    incoming: Mutex<mpsc::Receiver<Stream>>,
    closed: Arc<AtomicBool>,
    driver: JoinHandle<()>,
}
impl Drop for Mux {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.driver.abort();
    }
}
impl Mux {
    pub(super) fn new(tls: Raw, mode: yamux::Mode) -> Self {
        let mut config = yamux::Config::default();
        // Keep a full data stream to one window and give control a turn every 8 KiB.
        // yamux closes the entire connection on TooManyStreams. Reserve a slot before
        // opening in either direction. Dropped pipes can still be retiring inside yamux.
        let slots = Arc::new(Semaphore::new(STREAMS));
        config.set_max_num_streams(2 * STREAMS).set_max_connection_receive_window(Some(2 * STREAMS * 256 * 1024)).set_split_send_size(8192).set_read_after_close(false);
        let mut conn = yamux::Connection::new(Compat(tls), config, mode);
        let (open, mut requests) = mpsc::channel::<oneshot::Sender<io::Result<Stream>>>(1);
        let (send, incoming) = mpsc::channel(STREAMS);
        let closed = Arc::new(AtomicBool::new(false));
        let mark_closed = closed.clone();
        let driver = tokio::spawn(async move {
            struct OnExit(Arc<AtomicBool>);
            impl Drop for OnExit {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Release);
                }
            }
            let _exit = OnExit(mark_closed);
            let mut pending = None;
            while let Some(Ok(stream)) = poll_fn(|cx| {
                if pending.is_none()
                    && let Poll::Ready(reply) = requests.poll_recv(cx)
                {
                    pending = reply;
                }
                if let Some(reply) = pending.take() {
                    if let Ok(slot) = slots.clone().try_acquire_owned() {
                        match conn.poll_new_outbound(cx) {
                            Poll::Ready(Ok(stream)) => {
                                let _ = reply.send(Ok(Stream { stream, _slot: slot }));
                            }
                            Poll::Ready(Err(_)) => return Poll::Ready(None), // yamux has entered cleanup
                            Poll::Pending => pending = Some(reply),
                        }
                    } else {
                        let _ = reply.send(Err(io::ErrorKind::WouldBlock.into()));
                    }
                    if pending.is_none() {
                        cx.waker().wake_by_ref();
                    }
                }
                conn.poll_next_inbound(cx)
            })
            .await
            {
                if let Ok(slot) = slots.clone().try_acquire_owned() {
                    let _ = send.try_send(Stream { stream, _slot: slot });
                }
            }
        });
        Self { open, incoming: Mutex::new(incoming), closed, driver }
    }
    pub(super) async fn wait_closed(&mut self) {
        let _ = (&mut self.driver).await;
    }
    pub(super) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }
    pub(super) async fn open(&self) -> io::Result<Raw> {
        let (tx, rx) = oneshot::channel();
        self.open.send(tx).await.map_err(|_| bad())?;
        Ok(Box::new(rx.await.map_err(|_| bad())??))
    }
    pub(super) async fn accept(&self) -> io::Result<Raw> {
        Ok(Box::new(self.incoming.lock().await.recv().await.ok_or_else(bad)?))
    }
}

// yamux uses futures-io on both sides. Adapt at the boundary, without a second buffer or task.
struct Compat<T>(T);
impl Read for Compat<Raw> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &mut [u8]) -> Poll<io::Result<usize>> {
        let mut buf = ReadBuf::new(bytes);
        ready!(Pin::new(&mut self.0).poll_read(cx, &mut buf))?;
        Poll::Ready(Ok(buf.filled().len()))
    }
}
impl Write for Compat<Raw> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, b)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}
struct Stream {
    stream: yamux::Stream,
    _slot: OwnedSemaphorePermit,
}
impl AsyncRead for Stream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let n = ready!(Pin::new(&mut self.stream).poll_read(cx, buf.initialize_unfilled()))?;
        buf.advance(n);
        Poll::Ready(Ok(()))
    }
}
impl AsyncWrite for Stream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, b)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_close(cx)
    }
}
