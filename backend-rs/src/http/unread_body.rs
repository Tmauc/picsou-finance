//! Keeps the answer of a request refused before its body was read.
//!
//! hyper closes an HTTP/1 connection whose request body is dropped unread. The bytes the client
//! is still sending then meet a closed socket, the kernel answers with a reset, and the client
//! loses a response it had not read yet: a browser reports a network error instead of the 413.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{HeaderValue, Version, header};
use axum::middleware::Next;
use axum::response::Response;
use http_body::{Body as _, Frame, SizeHint};
use http_body_util::BodyExt;

/// How long the rest of a refused body is discarded before the connection is closed anyway: the
/// time an accepted archive upload gets (`setup_auth::archive`).
const DISCARD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// A client that stops sending has no more use for the connection: nginx's `lingering_timeout`.
const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// Discards in the background, without buffering, what a handler or a guard leaves of a request
/// body. The response does not wait for it. HTTP/2 ends a stream without closing the connection.
///
/// That response says `Connection: close`: once it is sent, hyper then counts the connection as
/// finished on a graceful shutdown, instead of waiting for a client that is still sending.
pub async fn discard(request: Request, next: Next) -> Response {
    if request.version() >= Version::HTTP_2 || request.body().is_end_stream() {
        return next.run(request).await;
    }
    // A client that sent `Expect: 100-continue` holds its body back until the server reads it:
    // reading it here would ask for the upload that was just refused.
    let unread = !request.headers().contains_key(header::EXPECT);
    let discarding = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&discarding);
    let request = request.map(|body| {
        Body::new(DiscardOnDrop {
            body,
            unread,
            discarding: flag,
        })
    });
    let mut response = next.run(request).await;
    if discarding.load(Ordering::Acquire) {
        response
            .headers_mut()
            .insert(header::CONNECTION, HeaderValue::from_static("close"));
    }
    response
}

struct DiscardOnDrop {
    body: Body,
    unread: bool,
    discarding: Arc<AtomicBool>,
}

impl http_body::Body for DiscardOnDrop {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let poll = Pin::new(&mut self.body).poll_frame(cx);
        self.unread = matches!(poll, Poll::Pending | Poll::Ready(Some(Ok(_))));
        poll
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

impl Drop for DiscardOnDrop {
    fn drop(&mut self) {
        if !self.unread || self.body.is_end_stream() {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        self.discarding.store(true, Ordering::Release);
        let mut body = std::mem::take(&mut self.body);
        runtime.spawn(tokio::time::timeout(DISCARD_TIMEOUT, async move {
            while let Ok(Some(Ok(_))) = tokio::time::timeout(IDLE_TIMEOUT, body.frame()).await {}
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::middleware::from_fn;
    use futures::StreamExt;
    use std::sync::atomic::AtomicUsize;
    use tower::ServiceExt;

    /// How many of the three chunks of a body are read when the handler ignores it.
    async fn chunks_read(expect: bool) -> usize {
        let read = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&read);
        let chunks = futures::stream::iter(0..3).map(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok::<_, std::io::Error>(Bytes::from_static(b"chunk"))
        });
        let mut request = Request::builder().uri("/");
        if expect {
            request = request.header(header::EXPECT, "100-continue");
        }
        let request = request.body(Body::from_stream(chunks)).expect("request");
        Router::new()
            .fallback(|| async { "refused" })
            .layer(from_fn(discard))
            .oneshot(request)
            .await
            .expect("the router answers");
        // The test runtime has one thread: the spawned task runs at the first yield.
        tokio::task::yield_now().await;
        read.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn an_ignored_body_is_read_to_its_end_unless_the_client_waits_for_100_continue() {
        assert_eq!(chunks_read(false).await, 3);
        assert_eq!(chunks_read(true).await, 0);
    }
}
