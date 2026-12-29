// SPDX-License-Identifier: GPL-3.0-only

//! Runs file operations on their own thread, which has the completion-based runtime
//! they are written for.

use std::{future::Future, pin::Pin, sync::Arc};

use cosmic_files::operation::{
    Controller, Operation, OperationError, OperationSelection, ReplaceRequest,
};
use futures::{
    StreamExt,
    channel::mpsc::{self, UnboundedReceiver, UnboundedSender},
};

pub enum Event {
    /// A file is in the way and the operation waits for the answer.
    Replace(ReplaceRequest),
    Finished(Result<OperationSelection, OperationError>),
}

type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Dropping this stops the thread and whatever it is still doing.
pub struct Runner {
    jobs: UnboundedSender<Job>,
}

impl Runner {
    pub fn new() -> std::io::Result<Self> {
        // Parts of the operations use tokio's blocking pool.
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let (jobs, mut queue) = mpsc::unbounded::<Job>();
        std::thread::Builder::new()
            .name("file-operations".into())
            .spawn(move || {
                let _tokio = tokio.enter();
                let runtime = match compio::runtime::RuntimeBuilder::new().build() {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        // Dropping the queue makes every later operation report it.
                        log::error!("cannot run file operations: {error}");
                        return;
                    }
                };
                runtime.block_on(async move {
                    while let Some(job) = queue.next().await {
                        compio::runtime::spawn(job).detach();
                    }
                });
            })?;
        Ok(Self { jobs })
    }

    /// Starts `operation`. The events end with [`Event::Finished`]; a stream that ends
    /// without it means the operation thread is gone.
    pub fn run(&self, operation: Operation, controller: Controller) -> UnboundedReceiver<Event> {
        let (events, receiver) = mpsc::unbounded();
        let job = Box::pin(async move {
            let (replace, mut requests) = futures::channel::mpsc::channel(1);
            let perform = async move {
                let replace = Arc::new(tokio::sync::Mutex::new(replace));
                operation.perform(&replace, controller).await
            };
            let forward = async {
                while let Some(request) = requests.next().await {
                    // If the window has gone, dropping the request cancels.
                    let _ = events.unbounded_send(Event::Replace(request));
                }
            };
            let (result, ()) = futures::join!(perform, forward);
            let _ = events.unbounded_send(Event::Finished(result));
        });
        if self.jobs.unbounded_send(job).is_err() {
            log::error!("the file operation thread has stopped");
        }
        receiver
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic_files::operation::ReplaceResult;

    #[test]
    fn a_copy_asks_about_a_file_in_the_way_and_does_as_told() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        std::fs::write(from.join("a.txt"), "new").unwrap();
        std::fs::write(to.join("a.txt"), "old").unwrap();

        let runner = Runner::new().unwrap();
        let mut events = runner.run(
            Operation::Copy {
                paths: vec![from.join("a.txt")],
                to: to.clone(),
            },
            Controller::default(),
        );
        let mut asked = 0;
        let result = futures::executor::block_on(async {
            while let Some(event) = events.next().await {
                match event {
                    Event::Replace(request) => {
                        asked += 1;
                        request.tx.try_send(ReplaceResult::KeepBoth).unwrap();
                    }
                    Event::Finished(result) => return Some(result),
                }
            }
            None
        });

        let selection = result.expect("finished").expect("copied");
        assert_eq!(asked, 1);
        assert_eq!(std::fs::read_to_string(to.join("a.txt")).unwrap(), "old");
        let [copy] = selection.selected.as_slice() else {
            panic!("one new file, not {:?}", selection.selected);
        };
        assert_eq!(std::fs::read_to_string(copy).unwrap(), "new");
    }
}
