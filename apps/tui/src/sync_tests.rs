// SPDX-License-Identifier: MPL-2.0
use super::*;
use history::{Request, View};
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use tokio::net::UnixStream;
use tuxt_client::{Cursor, Method, read_request, write_response};

// One row per page exercises offsets even with a small, deterministic data set.
fn row(n: u32) -> Value {
    json!({
        "message_id":format!("00000000-0000-4000-8000-{n:012}"),
        "address":if n==2 {"other.invalid"}else{"direct.invalid"},
        "text":format!("Row{n}\ncontinued\nlast"),
        "ambiguous":false,"suspected_group":false,"read_only":false,
        "held":false,"status":"received"
    })
}

async fn snapshot(
    request: Request,
    revision: i64,
    sequence: i64,
    expire: bool,
) -> Result<View, Error> {
    let (local, mut peer) = UnixStream::pair().unwrap();
    let server = tokio::spawn(async move {
        let mut offsets = [0i64; 2];
        while let Ok(req) = read_request(&mut peer).await {
            let reply = match req.method {
                Method::Hello { version: 2 } => Ok(json!({"version":2})),
                Method::Status => Ok(
                    json!({"locked":false,"configured":true,"revision":revision,"sequence":sequence}),
                ),
                Method::History {
                    revision: r,
                    sequence: s,
                    address,
                    offset,
                } => {
                    assert_eq!((r, s), (revision, Some(sequence)));
                    let direct = address.is_some();
                    let next = &mut offsets[usize::from(direct)];
                    assert_eq!(offset, *next);
                    *next += 1;
                    if direct {
                        assert!(revision == 1 && address.as_deref() == Some("direct.invalid"));
                    }
                    let ids: &[u32] = match (sequence > 4, direct) {
                        (false, false) => &[2, 1],
                        (false, true) => &[1, 3, 4],
                        (true, false) => &[5, 2],
                        (true, true) => &[5, 1, 3, 4],
                    };
                    if expire && offset == 1 {
                        Err(Error::Expired)
                    } else {
                        let i = offset as usize;
                        Ok(
                            json!({"revision":revision,"sequence":sequence,"rows":[row(ids[i])],"truncated":i+1<ids.len()}),
                        )
                    }
                }
                _ => panic!("unexpected synthetic method"),
            };
            write_response(&mut peer, req.id, reply).await.unwrap();
        }
    });
    let mut client = Client::from_stream(local).await.unwrap();
    let result = history::load(&mut client, &request).await;
    drop(client);
    server.await.unwrap();
    result
}

fn screen(app: &mut ui::App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(30, 6)).unwrap();
    terminal.draw(|f| app.draw(f, None)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect()
}

async fn notification(cursor: Cursor, sequence: Option<i64>) -> Result<Option<View>, Error> {
    let (local, mut peer) = UnixStream::pair().unwrap();
    let server = tokio::spawn(async move {
        let hello = read_request(&mut peer).await.unwrap();
        write_response(&mut peer, hello.id, Ok(json!({"version":2})))
            .await
            .unwrap();
        let request = read_request(&mut peer).await.unwrap();
        assert!(matches!(
            request.method,
            Method::WatchScoped {
                revision: 1,
                after: 4
            }
        ));
        if let Some(sequence) = sequence {
            write_response(
                &mut peer,
                request.id,
                Ok(json!({"revision":1,"sequence":sequence,"message_id":row(5)["message_id"]})),
            )
            .await
            .unwrap();
        }
    });
    let result = watch(Client::from_stream(local).await.unwrap(), cursor).await;
    server.await.unwrap();
    result.map(|_| None)
}

async fn open() -> ui::App {
    let mut app = ui::App::default();
    app.update(snapshot(app.request(), 1, 4, false).await);
    let page = app.key(KeyCode::PageDown).unwrap();
    app.update(snapshot(page, 1, 4, false).await);
    app.key(KeyCode::Down);
    let open = app.key(KeyCode::Enter).unwrap();
    app.update(snapshot(open, 1, 4, false).await);
    let page = app.key(KeyCode::PageDown).unwrap();
    app.update(snapshot(page, 1, 4, false).await);
    for _ in 0..4 {
        app.key(KeyCode::Down);
    }
    assert!(screen(&mut app).contains("Row3"));
    app
}

#[tokio::test]
async fn concurrent_insert_reorders_list_and_displaces_anchor_to_next_page() {
    let mut app = open().await;
    let cursor = app.cursor().unwrap();
    let work = Work::Watch(cursor).next(&mut app, notification(cursor, Some(5)).await);
    let Work::Load(request) = work else {
        panic!("missing reload")
    };
    let updated = snapshot(request, 1, 5, false).await.map(Some);
    assert!(matches!(
        work_after(&mut app, updated),
        Work::Watch(Cursor {
            revision: 1,
            sequence: 5
        })
    ));
    assert!(screen(&mut app).contains("Row3"));
    for _ in 0..8 {
        app.key(KeyCode::Up);
    }
    assert!(screen(&mut app).contains("Row5"));
    app.key(KeyCode::Esc);
    app.key(KeyCode::Down);
    assert!(matches!(app.request().selected,Some(history::Key::Direct(a)) if a=="other.invalid"));
}

fn work_after(app: &mut ui::App, result: Result<Option<View>, Error>) -> Work {
    Work::Load(app.request()).next(app, result)
}

#[tokio::test]
async fn lost_watch_and_gap_hide_content_and_reconnect_from_offset_zero() {
    for event in [None, Some(8)] {
        let mut app = open().await;
        let cursor = app.cursor().unwrap();
        let next = Work::Watch(cursor).next(&mut app, notification(cursor, event).await);
        assert!(!screen(&mut app).contains("Row"));
        let next = if event.is_none() {
            assert!(matches!(next, Work::Reconnect));
            next.next(&mut app, Ok(None))
        } else {
            next
        };
        let Work::Load(request) = next else {
            panic!("missing fresh snapshot")
        };
        app.update(snapshot(request, 1, 8, false).await);
        assert!(screen(&mut app).contains("Row3"));
    }
}

#[tokio::test]
async fn concurrent_expiry_then_switch_cannot_reopen_same_address() {
    let mut app = open().await;
    let partial = snapshot(app.request(), 1, 4, true).await;
    assert!(matches!(partial, Err(Error::Expired)));
    app.update(partial);
    assert!(!screen(&mut app).contains("Row"));
    app.update(snapshot(app.request(), 2, 5, false).await);
    let current = app.request();
    assert!(!current.reading && current.anchor.is_none() && current.conversations == 1);
    assert!(!screen(&mut app).contains("Row"));
    app.update(Err(Error::Forbidden));
    assert!(app.request().selected.is_none());
}

#[tokio::test]
async fn wrapped_line_keeps_trailing_rows_when_anchor_moves_to_page_boundary() {
    let mut app = open().await;
    for _ in 0..3 {
        app.key(KeyCode::Up);
    }
    let before = screen(&mut app);
    assert!(before.contains("continued") && !before.contains("Row1"));
    let request = app.request();
    assert_eq!(request.below_anchor, 1);
    app.update(snapshot(request, 1, 5, false).await);
    let after = screen(&mut app);
    assert!(after.contains("continued") && !after.contains("Row1") && !after.contains("Row5"));
    assert_eq!(app.request().below_anchor, 1);
}
