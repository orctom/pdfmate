use std::panic::{catch_unwind, AssertUnwindSafe};
use std::thread;

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::engine::doc::PdfDoc;
use crate::task::protocol::{Command, WorkerEvent};

pub struct WorkerHandle {
    pub cmd_tx: Sender<Command>,
    pub event_rx: Receiver<WorkerEvent>,
    pub join: Option<thread::JoinHandle<()>>,
}

pub fn spawn_worker() -> WorkerHandle {
    let (cmd_tx, cmd_rx) = unbounded::<Command>();
    let (event_tx, event_rx) = unbounded::<WorkerEvent>();

    let join = thread::Builder::new()
        .name("pdfmate-worker".to_string())
        .spawn(move || worker_loop(cmd_rx, event_tx))
        .expect("failed to spawn worker thread");

    WorkerHandle {
        cmd_tx,
        event_rx,
        join: Some(join),
    }
}

fn worker_loop(cmd_rx: Receiver<Command>, event_tx: Sender<WorkerEvent>) {
    let mut doc: Option<PdfDoc> = None;

    while let Ok(cmd) = cmd_rx.recv() {
        let tx = event_tx.clone();
        let result = catch_unwind(AssertUnwindSafe(|| handle_command(cmd, &mut doc, &tx)));

        match result {
            Ok(LoopControl::Continue) => {}
            Ok(LoopControl::Stop) => break,
            Err(_) => {
                let _ = event_tx.send(WorkerEvent::Fatal("worker panicked".to_string()));
                break;
            }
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
) -> LoopControl {
    match cmd {
        Command::Open(path) => {
            match PdfDoc::open(&path) {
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
                                let size = ((bounds.2 - bounds.0).max(1.0), (bounds.3 - bounds.1).max(1.0));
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

            match doc.render_page(key.page_index, key.scale_bucket, pixels_per_point) {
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
        Command::SearchStart { search_id, .. } => {
            let _ = event_tx.send(WorkerEvent::SearchFinished {
                search_id,
                total_matches: 0,
                truncated: false,
            });
            LoopControl::Continue
        }
        Command::SearchCancel { search_id } => {
            let _ = event_tx.send(WorkerEvent::SearchCancelled { search_id });
            LoopControl::Continue
        }
        Command::Close => LoopControl::Stop,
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
            .send(Command::Open("tests/fixtures/small.pdf".into()))
            .unwrap();

        let msg = handle
            .event_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        match msg {
            WorkerEvent::Opened { page_count, toc, .. } => {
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
            .send(Command::Open("tests/fixtures/small.pdf".into()))
            .unwrap();
        let mut got_bounds = None;
        for _ in 0..200 {
            if let Ok(ev) = worker.event_rx.recv_timeout(Duration::from_millis(50)) {
                if let WorkerEvent::Opened { page_bounds_pt, .. } = ev {
                    got_bounds = Some(page_bounds_pt);
                    break;
                }
            }
        }
        let bounds = got_bounds.expect("opened bounds");
        assert_eq!(bounds.len(), 1);
        assert!(bounds[0].2 > bounds[0].0);
        assert!(bounds[0].3 > bounds[0].1);
        let _ = worker.cmd_tx.send(Command::Close);
    }
}
