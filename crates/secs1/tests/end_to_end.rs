//! Two lines talking to each other, host and equipment, over a pipe and over TCP/IP: both
//! ends send at once, so contention, multi-block messages and reply matching all happen
//! for real.

mod common;

use std::time::Duration;

use common::*;
use secs1::{Config, Event, Events, Link, Role, Secs1, State};
use secs2::{Item, Message};
use tokio::net::TcpListener;

/// Answers every primary with a W-bit: the reply carries the request's body back. Counts
/// the primaries answered. (Whether the last `reply` call sees its ACK depends on how soon
/// the test closes the line: the requester has the reply once it sends that ACK.)
fn echo(secs1: Secs1, mut events: Events) -> tokio::task::JoinHandle<usize> {
    tokio::spawn(async move {
        let mut answered = 0;
        while let Some(event) = events.recv().await {
            if let Event::Primary(incoming) = event {
                if incoming.message.w_bit() {
                    answered += 1;
                    let body = incoming.message.body().cloned();
                    let _ = secs1.reply(&incoming, body).await;
                }
            }
        }
        answered
    })
}

fn request(stream: u8, i: usize) -> Message {
    // Every third message spans several blocks.
    let size = if i % 3 == 0 { 700 + i } else { i };
    let body = Item::list([Item::u4(i as u32), Item::binary(vec![i as u8; size])]);
    Message::new(stream, 1, true, Some(body)).unwrap()
}

/// Both ends send `n` requests at the same time and check every reply.
async fn exchange(host: &Secs1, tool: &Secs1, n: usize) {
    let from_host = (0..n).map(|i| {
        let host = host.clone();
        tokio::spawn(async move {
            let m = request(1, i);
            let reply = host.send(m.clone()).await.expect("host transaction");
            assert_eq!(reply.unwrap().body(), m.body());
        })
    });
    let from_tool = (0..n).map(|i| {
        let tool = tool.clone();
        tokio::spawn(async move {
            let m = request(5, i);
            let reply = tool.send(m.clone()).await.expect("equipment transaction");
            assert_eq!(reply.unwrap().body(), m.body());
        })
    });
    let all: Vec<_> = from_host.chain(from_tool).collect();
    for task in all {
        tokio::time::timeout(Duration::from_secs(30), task)
            .await
            .expect("every transaction completes")
            .unwrap();
    }
}

fn generous(mut config: Config) -> Config {
    // Many queued messages wait for the line in turn: T3 must cover the queue.
    config.timeouts.t3 = Duration::from_secs(20);
    config
}

#[tokio::test]
async fn host_and_equipment_over_a_pipe() {
    init_tracing();
    let (a, b) = tokio::io::duplex(1024);
    let (host, host_events) = Secs1::attach(a, generous(config(Role::Host))).unwrap();
    let (tool, tool_events) = Secs1::attach(b, generous(config(Role::Equipment))).unwrap();
    let host_echo = echo(host.clone(), host_events);
    let tool_echo = echo(tool.clone(), tool_events);

    exchange(&host, &tool, 20).await;

    host.close().await;
    tool.close().await;
    assert_eq!(host_echo.await.unwrap(), 20);
    assert_eq!(tool_echo.await.unwrap(), 20);
}

#[tokio::test]
async fn host_and_equipment_over_tcp() {
    init_tracing();
    // The equipment's terminal server listens; the host connects to it.
    let mut tool_config = generous(config(Role::Equipment));
    tool_config.link = Link::TcpServer {
        local: "127.0.0.1:0".parse().unwrap(),
    };
    let (tool, tool_events) = Secs1::start(tool_config).await.unwrap();
    let mut host_config = generous(config(Role::Host));
    host_config.link = Link::TcpClient {
        remote: tool.local_addr().unwrap(),
    };
    let (host, host_events) = Secs1::start(host_config).await.unwrap();
    host.wait_connected().await.unwrap();
    tool.wait_connected().await.unwrap();
    let host_echo = echo(host.clone(), host_events);
    let tool_echo = echo(tool.clone(), tool_events);

    exchange(&host, &tool, 10).await;

    host.close().await;
    tool.close().await;
    assert_eq!(host_echo.await.unwrap(), 10);
    assert_eq!(tool_echo.await.unwrap(), 10);
}

#[tokio::test]
async fn a_tcp_client_reconnects() {
    init_tracing();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = config(Role::Host);
    config.link = Link::TcpClient {
        remote: listener.local_addr().unwrap(),
    };
    config.reconnect = Duration::from_millis(100);
    let (host, mut events) = Secs1::start(config).await.unwrap();

    let (first, _) = listener.accept().await.unwrap();
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;
    drop(first);
    expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await;
    assert_ne!(host.state(), State::Closed);

    let (second, _) = tokio::time::timeout(PROMPT, listener.accept())
        .await
        .expect("the host reconnects")
        .unwrap();
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;

    // The new connection carries messages.
    let mut peer = Peer {
        io: second,
        r_bit: true,
    };
    let call = tokio::spawn({
        let host = host.clone();
        async move { host.send(Message::new(1, 1, false, None).unwrap()).await }
    });
    peer.recv_block().await;
    within(call).await.unwrap().unwrap();
    host.close().await;
    assert_eq!(host.state(), State::Closed);
}

#[tokio::test]
async fn a_tcp_server_takes_one_connection_at_a_time() {
    init_tracing();
    let mut config = config(Role::Host);
    config.link = Link::TcpServer {
        local: "127.0.0.1:0".parse().unwrap(),
    };
    let (host, mut events) = Secs1::start(config).await.unwrap();
    let addr = host.local_addr().unwrap();

    let first = tokio::net::TcpStream::connect(addr).await.unwrap();
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;
    let mut second = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut buf = [0u8; 1];
    let read = tokio::time::timeout(PROMPT, tokio::io::AsyncReadExt::read(&mut second, &mut buf))
        .await
        .expect("the second connection is closed");
    assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");

    // When the first goes, another may come.
    drop(first);
    expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await;
    let _third = tokio::net::TcpStream::connect(addr).await.unwrap();
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;
    host.close().await;
}

#[tokio::test]
async fn sending_without_a_line_fails_at_once() {
    init_tracing();
    let mut config = config(Role::Host);
    // Nothing listens here.
    config.link = Link::TcpClient {
        remote: "127.0.0.1:9".parse().unwrap(),
    };
    let (host, _events) = Secs1::start(config).await.unwrap();
    let result = host.send(Message::new(1, 1, true, None).unwrap()).await;
    assert!(
        matches!(result, Err(secs1::Error::NotConnected)),
        "{result:?}"
    );
    host.close().await;
}

#[tokio::test]
async fn a_reply_mask_sends_replies_that_match_nothing() {
    init_tracing();
    let (a, b) = tokio::io::duplex(1024);
    let (host, mut host_events) = Secs1::attach(a, generous(config(Role::Host))).unwrap();
    let (tool, tool_events) = Secs1::attach(b, generous(config(Role::Equipment))).unwrap();
    // Flip the lowest system byte of every reply the tool sends.
    tool.set_reply_mask([0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01]);
    let tool_echo = echo(tool.clone(), tool_events);

    let send = tokio::spawn({
        let host = host.clone();
        async move { host.send(Message::new(1, 1, true, None).unwrap()).await }
    });
    let reply = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(Event::UnexpectedReply(r)) = host_events.recv().await {
                return r;
            }
        }
    })
    .await
    .expect("the masked reply, unmatched");
    assert_eq!((reply.message.stream(), reply.message.function()), (1, 2));
    send.abort();
    host.close().await;
    tool.close().await;
    assert_eq!(tool_echo.await.unwrap(), 1);
}
