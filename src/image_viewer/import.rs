use super::model::ViewerState;
use eframe::egui;

#[derive(Clone, Copy)]
pub(super) enum ImportKind {
    Files,
    Folder,
}

impl ViewerState {
    pub(super) fn request_import(&mut self, kind: ImportKind, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        self.import_picker.request(kind, ctx);
        #[cfg(target_arch = "wasm32")]
        match kind {
            ImportKind::Files => {
                super::utils::pick_files_web(self.pending_dropped.clone(), ctx.clone())
            }
            ImportKind::Folder => {
                super::utils::pick_directory_web(self.pending_dropped.clone(), ctx.clone())
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) mod native {
    use super::{ImportKind, egui};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    struct Repaint(egui::Context);

    impl Wake for Repaint {
        fn wake(self: Arc<Self>) {
            self.0.request_repaint();
        }
    }

    #[derive(Default)]
    pub(in crate::image_viewer) enum ImportPicker {
        #[default]
        Idle,
        Requested(ImportKind),
        Open {
            selection: Pin<Box<dyn Future<Output = Vec<egui::DroppedFile>>>>,
            waker: Waker,
        },
    }

    impl ImportPicker {
        pub(super) fn request(&mut self, kind: ImportKind, ctx: &egui::Context) {
            if matches!(self, Self::Idle) {
                *self = Self::Requested(kind);
                ctx.request_repaint();
            }
        }

        pub(in crate::image_viewer) fn update(
            &mut self,
            frame: &eframe::Frame,
            ctx: &egui::Context,
        ) -> Vec<egui::DroppedFile> {
            if let Self::Requested(kind) = *self {
                let dialog = rfd::AsyncFileDialog::new().set_parent(frame);
                let selection = Box::pin(async move {
                    let handles = match kind {
                        ImportKind::Files => dialog.pick_files().await.unwrap_or_default(),
                        ImportKind::Folder => dialog.pick_folder().await.into_iter().collect(),
                    };
                    handles
                        .into_iter()
                        .map(|file| egui::DroppedFile {
                            path: Some(file.path().to_owned()),
                            ..Default::default()
                        })
                        .collect()
                });
                *self = Self::Open {
                    selection,
                    waker: Waker::from(Arc::new(Repaint(ctx.clone()))),
                };
            }
            if let Self::Open { selection, waker } = self
                && let Poll::Ready(files) = selection.as_mut().poll(&mut Context::from_waker(waker))
            {
                *self = Self::Idle;
                return files;
            }
            Vec::new()
        }
    }
}
