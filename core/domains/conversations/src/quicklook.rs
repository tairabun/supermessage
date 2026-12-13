//! QuickLook Thumbnailing through `objc2-quick-look-thumbnailing`: the only `unsafe` code in this
//! crate, each block one Objective-C call.

use std::{fs, path::Path, time::Duration};

use block2::RcBlock;
use crossbeam_channel::bounded;
use objc2::AnyThread;
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSError, NSURL};
use objc2_quick_look_thumbnailing::{
    QLThumbnailError, QLThumbnailErrorDomain, QLThumbnailGenerationRequest,
    QLThumbnailGenerationRequestRepresentationTypes, QLThumbnailGenerator,
};
use objc2_uniform_type_identifiers::UTTypePNG;

use crate::service::{Render, Renderer};

/// QuickLook calls its completion handler when generation ends; this bounds a stuck generator so
/// the worker can still stop. A request that times out is cancelled.
const TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) struct QuickLook;

impl Renderer for QuickLook {
    #[allow(unsafe_code)]
    fn render(&self, source: &Path, pixels: u32, destination: &Path) -> Render {
        let path = destination.to_owned();
        let (Some(source), Some(destination)) = (
            NSURL::from_file_path(source),
            NSURL::from_file_path(destination),
        ) else {
            return Render::Failed;
        };
        let side = f64::from(pixels);
        // SAFETY: initializes a fresh allocation with a file URL, a positive size, scale 1 (so the
        // size is in pixels), and the full-thumbnail representation only, so a type QuickLook can
        // only show as an icon fails instead.
        let request = unsafe {
            QLThumbnailGenerationRequest::initWithFileAtURL_size_scale_representationTypes(
                QLThumbnailGenerationRequest::alloc(),
                &source,
                CGSize::new(side, side),
                1.0,
                QLThumbnailGenerationRequestRepresentationTypes::Thumbnail,
            )
        };
        let (sender, done) = bounded(1);
        let block = RcBlock::new(move |error: *mut NSError| {
            // SAFETY: QuickLook passes a valid `NSError` or null; `QLThumbnailErrorDomain` is a
            // framework constant.
            let outcome = match unsafe { error.as_ref() } {
                None => Render::Rendered,
                Some(error)
                    if unsafe { QLThumbnailErrorDomain } == Some(&*error.domain())
                        && error.code() == QLThumbnailError::GenerationFailed.0 =>
                {
                    Render::Unsupported
                }
                Some(_) => Render::Failed,
            };
            // After a timeout nobody waits: output that arrives late is removed.
            if sender.send(outcome).is_err() {
                let _ = fs::remove_file(&path);
            }
        });
        // SAFETY: a class method with no preconditions; the generator is thread safe.
        let generator = unsafe { QLThumbnailGenerator::sharedGenerator() };
        // SAFETY: `UTTypePNG` is a framework constant; the completion handler may run on any
        // queue and only sends on a channel or removes its own output file.
        unsafe {
            generator.saveBestRepresentationForRequest_toFileAtURL_asContentType_completionHandler(
                &request,
                &destination,
                UTTypePNG,
                &block,
            );
        }
        done.recv_timeout(TIMEOUT).unwrap_or_else(|_| {
            // SAFETY: cancels the request this call made; the generator is thread safe.
            unsafe { generator.cancelRequest(&request) };
            Render::Failed
        })
    }
}
