use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::engine::doc::PdfDoc;
use crate::task::protocol::{Command, WorkerEvent};

pub struct WorkerHandle {
    pub cmd_tx: Sender<Command>,
    pub event_rx: Receiver<WorkerEvent>,
    pub join: Option<thread::JoinHandle<()>>,
    pub render_abort: Arc<Mutex<usize>>,
}

pub fn spawn_worker() -> WorkerHandle {
    let (cmd_tx, cmd_rx) = unbounded::<Command>();
    let (event_tx, event_rx) = unbounded::<WorkerEvent>();
    let render_abort = Arc::new(Mutex::new(0usize));
    let render_abort_thread = render_abort.clone();

    let join = thread::Builder::new()
        .name("pdfmate-worker".to_string())
        .spawn(move || worker_loop(cmd_rx, event_tx, render_abort_thread))
        .expect("failed to spawn worker thread");

    WorkerHandle {
        cmd_tx,
        event_rx,
        join: Some(join),
        render_abort,
    }
}

struct ActiveSearch {
    search_id: u64,
    query: String,
    next_page: usize,
    total_matches: usize,
    truncated: bool,
}

fn worker_loop(
    cmd_rx: Receiver<Command>,
    event_tx: Sender<WorkerEvent>,
    render_abort: Arc<Mutex<usize>>,
) {
    let mut doc: Option<PdfDoc> = None;
    let mut active_search: Option<ActiveSearch> = None;
    let mut latest_request_id: u64 = 0;
    loop {
        while let Ok(cmd) = cmd_rx.try_recv() {
            let tx = event_tx.clone();
            let abort = render_abort.clone();
            let result = catch_unwind(AssertUnwindSafe(|| {
                handle_command(
                    cmd,
                    &mut doc,
                    &tx,
                    &mut active_search,
                    &mut latest_request_id,
                    &abort,
                )
            }));
            match result {
                Ok(LoopControl::Continue) => {}
                Ok(LoopControl::Stop) => return,
                Err(_) => {
                    let _ = event_tx.send(WorkerEvent::Fatal("worker panicked".to_string()));
                    return;
                }
            }
        }

        if let Some(search) = active_search.as_mut() {
            let Some(pdf) = doc.as_ref() else {
                let _ = event_tx.send(WorkerEvent::SearchFailed {
                    search_id: search.search_id,
                    message: "no document open".to_string(),
                });
                active_search = None;
                continue;
            };
            let page_count = pdf.page_count();
            if search.next_page >= page_count || search.truncated {
                let _ = event_tx.send(WorkerEvent::SearchFinished {
                    search_id: search.search_id,
                    total_matches: search.total_matches,
                    truncated: search.truncated,
                });
                active_search = None;
                continue;
            }
            let page_index = search.next_page;
            search.next_page += 1;
            let remaining = 2000usize.saturating_sub(search.total_matches);
            let hit_max = remaining.min(u32::MAX as usize) as u32;
            match pdf.search_page(page_index, &search.query, hit_max) {
                Ok(mut matches) => {
                    if search.total_matches + matches.len() > 2000 {
                        matches.truncate(2000usize.saturating_sub(search.total_matches));
                        search.truncated = true;
                    }
                    search.total_matches += matches.len();
                    if !matches.is_empty() {
                        let _ = event_tx.send(WorkerEvent::SearchPageResult {
                            search_id: search.search_id,
                            page_index,
                            matches,
                        });
                    }
                    if search.truncated || search.next_page >= page_count {
                        let _ = event_tx.send(WorkerEvent::SearchFinished {
                            search_id: search.search_id,
                            total_matches: search.total_matches,
                            truncated: search.truncated,
                        });
                        active_search = None;
                    }
                }
                Err(e) => {
                    log::warn!("search failed on page {}: {e}", page_index);
                }
            }
            continue;
        }

        match cmd_rx.recv_timeout(Duration::from_millis(16)) {
            Ok(cmd) => {
                let tx = event_tx.clone();
                let abort = render_abort.clone();
                let result = catch_unwind(AssertUnwindSafe(|| {
                    handle_command(
                        cmd,
                        &mut doc,
                        &tx,
                        &mut active_search,
                        &mut latest_request_id,
                        &abort,
                    )
                }));
                match result {
                    Ok(LoopControl::Continue) => {}
                    Ok(LoopControl::Stop) => return,
                    Err(_) => {
                        let _ = event_tx.send(WorkerEvent::Fatal("worker panicked".to_string()));
                        return;
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
        }
    }
}

enum LoopControl {
    Continue,
    Stop,
}

fn handle_command(
    cmd: Command,
    doc: &mut Option<PdfDoc>,
    event_tx: &Sender<WorkerEvent>,
    active_search: &mut Option<ActiveSearch>,
    latest_request_id: &mut u64,
    render_abort: &Arc<Mutex<usize>>,
) -> LoopControl {
    match cmd {
        Command::Open { path, password } => {
            *active_search = None;
            match PdfDoc::open(&path, password.as_deref()) {
                Ok(opened) => {
                    let page_count = opened.page_count();
                    let mut page_sizes_pt = Vec::with_capacity(page_count);
                    let mut page_bounds_pt = Vec::with_capacity(page_count);
                    let mut failed_pages = Vec::new();
                    let mut fallback_size = (595.0_f32, 842.0_f32);
                    let mut fallback_bounds = (0.0_f32, 0.0_f32, 595.0_f32, 842.0_f32);
                    for i in 0..page_count {
                        match opened.page_bounds_pt(i) {
                            Ok(bounds) => {
                                let size = (
                                    (bounds.2 - bounds.0).max(1.0),
                                    (bounds.3 - bounds.1).max(1.0),
                                );
                                fallback_size = size;
                                fallback_bounds = bounds;
                                page_sizes_pt.push(size);
                                page_bounds_pt.push(bounds);
                            }
                            Err(_) => {
                                failed_pages.push(i);
                                page_sizes_pt.push(fallback_size);
                                page_bounds_pt.push(fallback_bounds);
                            }
                        }
                    }
                    let toc = opened.toc();
                    *doc = Some(opened);
                    let _ = event_tx.send(WorkerEvent::Opened {
                        page_count,
                        page_sizes_pt,
                        page_bounds_pt,
                        failed_pages,
                        toc,
                    });
                }
                Err(crate::engine::error::EngineError::PasswordRequired) => {
                    let _ = event_tx.send(WorkerEvent::PasswordRequired {
                        path,
                        was_wrong: false,
                    });
                }
                Err(crate::engine::error::EngineError::PasswordIncorrect) => {
                    let _ = event_tx.send(WorkerEvent::PasswordRequired {
                        path,
                        was_wrong: true,
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(WorkerEvent::Fatal(e.to_string()));
                }
            }
            LoopControl::Continue
        }
        Command::Render {
            key,
            request_id,
            pixels_per_point,
        } => {
            if request_id < *latest_request_id {
                return LoopControl::Continue;
            }
            if request_id > *latest_request_id {
                *latest_request_id = request_id;
            }
            let Some(doc) = doc.as_ref() else {
                let _ = event_tx.send(WorkerEvent::PageFailed {
                    key,
                    request_id,
                    error: crate::engine::error::EngineError::RenderFailed {
                        page: key.page_index,
                        message: "no document open".to_string(),
                    },
                });
                return LoopControl::Continue;
            };

            match doc.render_page(
                key.page_index,
                key.scale_bucket,
                pixels_per_point,
                key.rotation_degrees,
                Some(render_abort.as_ref()),
            ) {
                Ok(page) => {
                    let _ = event_tx.send(WorkerEvent::PageReady { page, request_id });
                }
                Err(error) => {
                    let _ = event_tx.send(WorkerEvent::PageFailed {
                        key,
                        request_id,
                        error,
                    });
                }
            }
            LoopControl::Continue
        }
        Command::SearchStart { search_id, query } => {
            if query.trim().is_empty() {
                *active_search = None;
                let _ = event_tx.send(WorkerEvent::SearchFinished {
                    search_id,
                    total_matches: 0,
                    truncated: false,
                });
                return LoopControl::Continue;
            }
            let Some(pdf) = doc.as_ref() else {
                *active_search = None;
                let _ = event_tx.send(WorkerEvent::SearchFailed {
                    search_id,
                    message: "no document open".to_string(),
                });
                return LoopControl::Continue;
            };
            *active_search = Some(ActiveSearch {
                search_id,
                query: query.clone(),
                next_page: 0,
                total_matches: 0,
                truncated: false,
            });
            let _ = event_tx.send(WorkerEvent::SearchStarted {
                search_id,
                query,
                page_count: pdf.page_count(),
            });
            LoopControl::Continue
        }
        Command::SearchCancel { search_id } => {
            if let Some(active) = active_search.as_ref() {
                if active.search_id == search_id {
                    let _ = event_tx.send(WorkerEvent::SearchCancelled { search_id });
                    *active_search = None;
                }
            }
            LoopControl::Continue
        }
        Command::GetPageText {
            page_index,
            request_id,
        } => {
            let Some(doc) = doc.as_ref() else {
                let _ = event_tx.send(WorkerEvent::PageTextFailed {
                    request_id,
                    page_index,
                    message: "no document open".to_string(),
                });
                return LoopControl::Continue;
            };
            match doc.extract_page_text(page_index) {
                Ok(text) => {
                    let _ = event_tx.send(WorkerEvent::PageTextReady { request_id, text });
                }
                Err(e) => {
                    let _ = event_tx.send(WorkerEvent::PageTextFailed {
                        request_id,
                        page_index,
                        message: e.to_string(),
                    });
                }
            }
            LoopControl::Continue
        }
        Command::GetPageLinks {
            page_index,
            request_id,
        } => {
            let Some(doc) = doc.as_ref() else {
                let _ = event_tx.send(WorkerEvent::PageLinksFailed {
                    request_id,
                    page_index,
                    message: "no document open".to_string(),
                });
                return LoopControl::Continue;
            };
            match doc.extract_page_links(page_index) {
                Ok(links) => {
                    let _ = event_tx.send(WorkerEvent::PageLinksReady {
                        request_id,
                        page_index,
                        links,
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(WorkerEvent::PageLinksFailed {
                        request_id,
                        page_index,
                        message: e.to_string(),
                    });
                }
            }
            LoopControl::Continue
        }
        Command::GetPageStamps {
            page_index,
            request_id,
        } => {
            let Some(doc) = doc.as_ref() else {
                let _ = event_tx.send(WorkerEvent::PageStampsFailed {
                    request_id,
                    page_index,
                    message: "no document open".to_string(),
                });
                return LoopControl::Continue;
            };
            match doc.extract_page_stamps(page_index) {
                Ok(stamps) => {
                    let _ = event_tx.send(WorkerEvent::PageStampsReady {
                        request_id,
                        page_index,
                        stamps,
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(WorkerEvent::PageStampsFailed {
                        request_id,
                        page_index,
                        message: e.to_string(),
                    });
                }
            }
            LoopControl::Continue
        }
        Command::GetDocumentProperties { request_id } => {
            let Some(doc) = doc.as_ref() else {
                let _ = event_tx.send(WorkerEvent::DocumentPropertiesFailed {
                    request_id,
                    message: "no document open".to_string(),
                });
                return LoopControl::Continue;
            };
            match doc.extract_document_properties() {
                Ok(props) => {
                    let _ =
                        event_tx.send(WorkerEvent::DocumentPropertiesReady { request_id, props });
                }
                Err(e) => {
                    let _ = event_tx.send(WorkerEvent::DocumentPropertiesFailed {
                        request_id,
                        message: e.to_string(),
                    });
                }
            }
            LoopControl::Continue
        }
        Command::Close => {
            *active_search = None;
            LoopControl::Stop
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::protocol::{Command, RenderKey};
    use std::time::Duration;

    #[test]
    fn worker_opens_and_renders_page() {
        let handle = spawn_worker();
        handle
            .cmd_tx
            .send(Command::Open {
                path: "tests/fixtures/small.pdf".into(),
                password: None,
            })
            .unwrap();

        let msg = handle
            .event_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        match msg {
            WorkerEvent::Opened {
                page_count, toc, ..
            } => {
                assert!(page_count >= 1);
                assert!(toc.is_empty());
            }
            other => panic!("expected Opened, got {other:?}"),
        }

        handle
            .cmd_tx
            .send(Command::Render {
                key: RenderKey {
                    page_index: 0,
                    scale_bucket: 100,
                    rotation_degrees: 0,
                    dpr_bucket: 100,
                },
                request_id: 1,
                pixels_per_point: 1.0,
            })
            .unwrap();

        let msg = handle
            .event_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        match msg {
            WorkerEvent::PageReady { page, request_id } => {
                assert_eq!(request_id, 1);
                assert!(page.width > 0);
                assert!(page.height > 0);
                assert_eq!(page.rgba.len(), (page.width * page.height * 4) as usize);
            }
            other => panic!("expected PageReady, got {other:?}"),
        }

        let _ = handle.cmd_tx.send(Command::Close);
    }

    #[test]
    fn worker_disconnects_when_command_channel_closed() {
        let mut handle = spawn_worker();
        drop(handle.cmd_tx);
        if let Some(join) = handle.join.take() {
            let _ = join.join();
        }
        match handle.event_rx.recv_timeout(Duration::from_secs(2)) {
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {}
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                panic!("expected disconnected, got timeout")
            }
            Ok(msg) => panic!("expected disconnected, got {msg:?}"),
        }
    }

    #[test]
    fn worker_opened_includes_page_bounds() {
        let worker = spawn_worker();
        worker
            .cmd_tx
            .send(Command::Open {
                path: "tests/fixtures/small.pdf".into(),
                password: None,
            })
            .unwrap();
        let mut got_bounds = None;
        for _ in 0..200 {
            if let Ok(WorkerEvent::Opened { page_bounds_pt, .. }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                got_bounds = Some(page_bounds_pt);
                break;
            }
        }
        let bounds = got_bounds.expect("opened bounds");
        assert_eq!(bounds.len(), 1);
        assert!(bounds[0].2 > bounds[0].0);
        assert!(bounds[0].3 > bounds[0].1);
        let _ = worker.cmd_tx.send(Command::Close);
    }

    #[test]
    fn worker_search_finds_text_and_finishes() {
        let worker = spawn_worker();
        worker
            .cmd_tx
            .send(Command::Open {
                path: "tests/fixtures/search_text.pdf".into(),
                password: None,
            })
            .unwrap();
        for _ in 0..200 {
            if let Ok(WorkerEvent::Opened { .. }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                break;
            }
        }
        worker
            .cmd_tx
            .send(Command::SearchStart {
                search_id: 1,
                query: "Search".into(),
            })
            .unwrap();
        let mut started = false;
        let mut finished = false;
        let mut total = 0usize;
        for _ in 0..400 {
            if let Ok(ev) = worker.event_rx.recv_timeout(Duration::from_millis(50)) {
                match ev {
                    WorkerEvent::SearchStarted { search_id: 1, .. } => started = true,
                    WorkerEvent::SearchFinished {
                        search_id: 1,
                        total_matches,
                        ..
                    } => {
                        finished = true;
                        total = total_matches;
                        break;
                    }
                    _ => {}
                }
            }
        }
        assert!(started);
        assert!(finished);
        assert!(total >= 1);
        let _ = worker.cmd_tx.send(Command::Close);
    }

    #[test]
    fn worker_render_completes_while_search_running() {
        let worker = spawn_worker();
        worker
            .cmd_tx
            .send(Command::Open {
                path: "tests/fixtures/search_text.pdf".into(),
                password: None,
            })
            .unwrap();
        for _ in 0..200 {
            if let Ok(WorkerEvent::Opened { .. }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                break;
            }
        }
        worker
            .cmd_tx
            .send(Command::SearchStart {
                search_id: 1,
                query: "e".into(),
            })
            .unwrap();
        worker
            .cmd_tx
            .send(Command::Render {
                key: RenderKey {
                    page_index: 0,
                    scale_bucket: 100,
                    rotation_degrees: 0,
                    dpr_bucket: 100,
                },
                request_id: 99,
                pixels_per_point: 1.0,
            })
            .unwrap();
        let mut got_render = false;
        for _ in 0..400 {
            if let Ok(WorkerEvent::PageReady { request_id: 99, .. }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                got_render = true;
                break;
            }
        }
        assert!(got_render);
        let _ = worker.cmd_tx.send(Command::Close);
    }

    #[test]
    fn worker_get_page_text_returns_text() {
        let worker = spawn_worker();
        worker
            .cmd_tx
            .send(Command::Open {
                path: "tests/fixtures/search_text.pdf".into(),
                password: None,
            })
            .unwrap();
        for _ in 0..200 {
            if let Ok(WorkerEvent::Opened { .. }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                break;
            }
        }
        worker
            .cmd_tx
            .send(Command::GetPageText {
                page_index: 0,
                request_id: 7,
            })
            .unwrap();
        let mut got = None;
        for _ in 0..200 {
            if let Ok(WorkerEvent::PageTextReady { request_id, text }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                if request_id == 7 {
                    got = Some(text);
                    break;
                }
            }
        }
        let text = got.expect("page text");
        assert_eq!(text.page_index, 0);
        assert!(!text.blocks.is_empty());
        let all: String = text
            .blocks
            .iter()
            .flat_map(|b| b.lines.iter())
            .flat_map(|l| l.chars.iter())
            .map(|c| c.ch.as_str())
            .collect();
        assert!(all.contains("Search"));
        let _ = worker.cmd_tx.send(Command::Close);
    }

    #[test]
    fn worker_get_page_links_returns_ready() {
        let worker = spawn_worker();
        worker
            .cmd_tx
            .send(Command::Open {
                path: "tests/fixtures/search_text.pdf".into(),
                password: None,
            })
            .unwrap();
        for _ in 0..200 {
            if let Ok(WorkerEvent::Opened { .. }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                break;
            }
        }
        worker
            .cmd_tx
            .send(Command::GetPageLinks {
                page_index: 0,
                request_id: 11,
            })
            .unwrap();
        let mut got = false;
        for _ in 0..200 {
            if let Ok(WorkerEvent::PageLinksReady {
                request_id,
                page_index,
                links: _,
            }) = worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                if request_id == 11 && page_index == 0 {
                    got = true;
                    break;
                }
            }
        }
        assert!(got, "page links ready");
        let _ = worker.cmd_tx.send(Command::Close);
    }

    #[test]
    fn worker_get_document_properties_returns_ready() {
        let worker = spawn_worker();
        worker
            .cmd_tx
            .send(Command::Open {
                path: "tests/fixtures/search_text.pdf".into(),
                password: None,
            })
            .unwrap();
        for _ in 0..200 {
            if let Ok(WorkerEvent::Opened { .. }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                break;
            }
        }
        worker
            .cmd_tx
            .send(Command::GetDocumentProperties { request_id: 21 })
            .unwrap();
        let mut got = None;
        for _ in 0..200 {
            if let Ok(WorkerEvent::DocumentPropertiesReady { request_id, props }) =
                worker.event_rx.recv_timeout(Duration::from_millis(50))
            {
                if request_id == 21 {
                    got = Some(props);
                    break;
                }
            }
        }
        let props = got.expect("document properties");
        assert!(!props.format.is_empty());
        let _ = worker.cmd_tx.send(Command::Close);
    }
}
