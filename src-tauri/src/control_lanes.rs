//! Serves one control connection without letting a slow request hold up others.
//!
//! Reads run side by side. Interface actions keep their order among themselves,
//! and so do writes, because "open, then scroll" and "write, then refresh" mean
//! something in that order. Answers carry the request's id and leave as soon as
//! they are ready.

use std::future::Future;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt, Lines};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Read,
    Interface,
    Write,
}

/// Returns once the client is gone and every request it sent has finished.
/// `parse` answers a line it cannot read by itself.
pub async fn serve<R, W, Q, P, L, H, F>(
    mut lines: Lines<R>,
    writer: W,
    parse: P,
    lane_of: L,
    handle: H,
) where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
    Q: Send + 'static,
    P: Fn(&str) -> Result<Q, Value>,
    L: Fn(&Q) -> Lane,
    H: Fn(Q) -> F + Clone + Send + 'static,
    F: Future<Output = Value> + Send + 'static,
{
    let (answers, outgoing) = mpsc::channel(64);
    let mut tasks = JoinSet::new();
    tasks.spawn(write_answers(writer, outgoing));
    let mut ordered_lane = || {
        let (sender, receiver) = mpsc::unbounded_channel();
        tasks.spawn(run_in_order(receiver, handle.clone(), answers.clone()));
        sender
    };
    let interface = ordered_lane();
    let writes = ordered_lane();

    while let Ok(Some(line)) = lines.next_line().await {
        if answers.is_closed() {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        match parse(&line) {
            Err(answer) => {
                let _ = answers.send(answer).await;
            }
            Ok(request) => match lane_of(&request) {
                Lane::Interface => drop(interface.send(request)),
                Lane::Write => drop(writes.send(request)),
                Lane::Read => {
                    let (answers, work) = (answers.clone(), handle(request));
                    tasks.spawn(async move {
                        let _ = answers.send(work.await).await;
                    });
                }
            },
        }
        // Finished reads leave the set, so a long connection does not grow it.
        while tasks.try_join_next().is_some() {}
    }
    drop((interface, writes, answers));
    while tasks.join_next().await.is_some() {}
}

async fn run_in_order<Q, H, F>(
    mut requests: mpsc::UnboundedReceiver<Q>,
    handle: H,
    answers: mpsc::Sender<Value>,
) where
    H: Fn(Q) -> F,
    F: Future<Output = Value>,
{
    while let Some(request) = requests.recv().await {
        // Nobody is left to hear the answer: do not start what was only queued.
        if answers.is_closed() || answers.send(handle(request).await).await.is_err() {
            break;
        }
    }
}

async fn write_answers<W: AsyncWrite + Unpin>(mut writer: W, mut answers: mpsc::Receiver<Value>) {
    while let Some(answer) = answers.recv().await {
        if write_line(&mut writer, &answer).await.is_err() {
            break;
        }
    }
}

pub async fn write_line<W: AsyncWrite + Unpin>(writer: &mut W, payload: &Value) -> Result<(), ()> {
    let mut line = payload.to_string();
    line.push('\n');
    writer.write_all(line.as_bytes()).await.map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, BufReader};

    /// Requests are `<lane> <name> <milliseconds>`; returns the answers in the
    /// order they arrive and the names in the order they started.
    async fn exchange(input: &str) -> (Vec<String>, Vec<String>) {
        let (client, server) = tokio::io::duplex(4096);
        let (reader, writer) = tokio::io::split(server);
        let started = Arc::new(Mutex::new(Vec::new()));
        let log = started.clone();
        let serving = tokio::spawn(serve(
            BufReader::new(reader).lines(),
            writer,
            |line| {
                let parts = line.split(' ').map(String::from).collect::<Vec<_>>();
                (parts.len() == 3).then_some(parts).ok_or_else(|| json!("bad"))
            },
            |parts| match parts[0].as_str() {
                "ui" => Lane::Interface,
                "write" => Lane::Write,
                _ => Lane::Read,
            },
            move |parts: Vec<String>| {
                let log = log.clone();
                async move {
                    log.lock().unwrap().push(parts[1].clone());
                    tokio::time::sleep(Duration::from_millis(parts[2].parse().unwrap())).await;
                    json!(parts[1])
                }
            },
        ));
        let (reader, mut writer) = tokio::io::split(client);
        writer.write_all(input.as_bytes()).await.unwrap();
        writer.shutdown().await.unwrap();
        let mut answers = Vec::new();
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            answers.push(serde_json::from_str::<String>(&line).unwrap());
            if answers.len() == input.lines().count() {
                break;
            }
        }
        serving.await.unwrap();
        let started = started.lock().unwrap().clone();
        (answers, started)
    }

    #[tokio::test]
    async fn a_slow_read_holds_up_neither_reads_nor_writes_nor_the_interface() {
        let (answers, _) =
            exchange("read slow 400\nread quick 1\nui open 60\nwrite save 120\n").await;
        assert_eq!(answers, ["quick", "open", "save", "slow"]);
    }

    #[tokio::test]
    async fn writes_and_interface_actions_each_keep_their_order() {
        let (answers, started) =
            exchange("write w1 80\nwrite w2 1\nui u1 40\nui u2 1\nnonsense\n").await;
        let only = |names: &[String], lane: char| {
            names.iter().filter(|name| name.starts_with(lane)).cloned().collect::<Vec<_>>()
        };
        for names in [&answers, &started] {
            assert_eq!(only(names, 'w'), ["w1", "w2"]);
            assert_eq!(only(names, 'u'), ["u1", "u2"]);
        }
        assert!(answers.contains(&"bad".to_string()));
    }
}
