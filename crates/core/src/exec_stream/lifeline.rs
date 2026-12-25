//! The connection that keeps a debug container alive ([`crate::debug_container`]): attached to
//! its main program, it sends a line every [`BEAT`]. Dropped, it closes, the program sees the
//! end of its input, and the container ends with all that runs in it.
//!
//! `GET /api/v1/namespaces/<ns>/pods/<pod>/attach?container=<c>&stdin=true&stdout=true`, a
//! WebSocket as for an exec. The program has no terminal: no size is ever sent, nothing would
//! read it. The API server checks `get` on `pods/attach`, and `create` too since Kubernetes
//! 1.35.

use std::time::Duration;

use kd_api::pod_shell::ShellEnd;
use tokio::sync::{mpsc, oneshot};
use tokio::time::MissedTickBehavior;

use super::{ExecStream, Input, encode};
use crate::live::ApiTransport;

/// Time between two signs of the app.
pub const BEAT: Duration = Duration::from_secs(15);

/// A sign: an empty line.
const SIGN: &[u8] = b"\n";

/// The connection. It closes when this is dropped.
#[derive(Debug)]
pub struct Lifeline {
    /// Its task ends when this goes.
    _held: oneshot::Sender<()>,
}

impl Lifeline {
    /// Attaches to the main program of `container`, and sends it a first sign.
    pub async fn open(
        transport: &dyn ApiTransport,
        namespace: &str,
        pod: &str,
        container: &str,
    ) -> Result<Lifeline, ShellEnd> {
        let path = format!(
            "/api/v1/namespaces/{}/pods/{}/attach?container={}&stdin=true&stdout=true",
            encode(namespace),
            encode(pod),
            encode(container),
        );
        let stream = ExecStream::open_path(transport, &path).await?;
        let (held, released) = oneshot::channel();
        tokio::spawn(beat(stream, released));
        Ok(Lifeline { _held: held })
    }
}

/// Sends a sign now, then every [`BEAT`], until the lifeline is `released` or the program ends.
async fn beat(stream: ExecStream, mut released: oneshot::Receiver<()>) {
    let (signs, mut input) = mpsc::unbounded_channel();
    let carried = stream.carry(None, &mut input, |_| {});
    let beating = async move {
        let mut beats = tokio::time::interval(BEAT);
        beats.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                // Only ever dropped: nothing is sent.
                _ = &mut released => return,
                _ = beats.tick() => {
                    if signs.send(Input::Bytes(SIGN.to_vec())).is_err() {
                        return;
                    }
                }
            }
        }
        // `signs` goes with it: the stream says goodbye and closes.
    };
    tokio::pin!(carried);
    tokio::select! {
        _ = &mut carried => {}
        () = beating => {
            carried.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::super::fake::{FakeContainer, FakeProgram, FromApp};
    use super::*;
    use crate::live::fake::{FakeApiServer, FakeResponse, RouteMatch};

    const PATH: &str = "/api/v1/namespaces/payments/pods/api-0/attach";

    /// What a container heard: its signs, and whether the app let go.
    #[derive(Default)]
    struct Heard {
        signs: usize,
        sizes: usize,
        closed: bool,
    }

    /// A main program that counts what it hears.
    fn listening() -> (FakeResponse, Arc<Mutex<Heard>>) {
        let heard = Arc::new(Mutex::new(Heard::default()));
        let told = Arc::clone(&heard);
        let program = FakeProgram::new(move |mut container: FakeContainer| {
            let told = Arc::clone(&told);
            async move {
                while let Some(said) = container.next().await {
                    let mut heard = told.lock().expect("the count");
                    match said {
                        FromApp::Bytes(bytes) => {
                            assert_eq!(bytes, b"\n");
                            heard.signs += 1;
                        }
                        FromApp::Resize(_) => heard.sizes += 1,
                    }
                }
                told.lock().expect("the count").closed = true;
            }
        });
        (FakeResponse::exec(program), heard)
    }

    async fn open(server: &FakeApiServer) -> Result<Lifeline, ShellEnd> {
        Lifeline::open(server, "payments", "api-0", "debugger-ab12c").await
    }

    #[tokio::test(start_paused = true)]
    async fn it_gives_a_sign_at_once_then_regularly_and_says_goodbye() {
        let (program, heard) = listening();
        let server = FakeApiServer::new();
        server.on(RouteMatch::get(PATH), program);
        let lifeline = open(&server).await.expect("attached");
        let request = &server.requests()[0];
        assert_eq!(
            request.query_pairs(),
            [
                ("container".to_string(), "debugger-ab12c".to_string()),
                ("stdin".to_string(), "true".to_string()),
                ("stdout".to_string(), "true".to_string()),
            ]
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(heard.lock().expect("the count").signs, 1);
        tokio::time::sleep(BEAT * 4).await;
        {
            let heard = heard.lock().expect("the count");
            assert_eq!((heard.signs, heard.sizes, heard.closed), (5, 0, false));
        }
        drop(lifeline);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(heard.lock().expect("the count").closed);
    }

    #[tokio::test]
    async fn a_refusal_is_the_one_of_a_shell() {
        let server = FakeApiServer::new();
        let message = "pods \"api-0\" is forbidden: User \"jane\" cannot get resource \
                       \"pods/attach\"";
        server.on(
            RouteMatch::get(PATH),
            FakeResponse::kube_status(403, "Forbidden", message),
        );
        let end = open(&server).await.expect_err("refused");
        assert_eq!(
            end,
            ShellEnd::Forbidden {
                message: message.to_string()
            }
        );
    }
}
