//! Reconocimiento de texto (OCR) con el framework Vision de Apple.
//! Funciona sin conexión y no necesita permisos adicionales.

use anyhow::{Context, Result};
use image::RgbaImage;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_foundation::{NSArray, NSDictionary};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

use crate::cgimage;

/// Devuelve el texto reconocido, una línea por bloque detectado, en orden de lectura.
pub fn recognize_text(image: &RgbaImage) -> Result<String> {
    let cg = cgimage::from_rgba(image)?;

    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(true);
    request.setAutomaticallyDetectsLanguage(true);

    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            &cg,
            &NSDictionary::new(),
        )
    };
    let as_request: Retained<VNRequest> = Retained::into_super(Retained::into_super(request.clone()));
    handler
        .performRequests_error(&NSArray::from_retained_slice(&[as_request]))
        .map_err(|e| anyhow::anyhow!("{}", e.localizedDescription()))
        .context("Vision no pudo analizar la imagen")?;

    let Some(results) = request.results() else { return Ok(String::new()) };
    // Vision usa coordenadas normalizadas con origen abajo a la izquierda.
    let mut lines: Vec<(f64, f64, String)> = results
        .iter()
        .filter_map(|obs| {
            let text = obs.topCandidates(1).firstObject()?.string().to_string();
            let bbox = unsafe { obs.boundingBox() };
            let top = bbox.origin.y + bbox.size.height;
            Some((top, bbox.origin.x, text))
        })
        .collect();
    // De arriba hacia abajo; en la misma "fila" (±1% de alto), de izquierda a derecha.
    lines.sort_by(|a, b| {
        if (a.0 - b.0).abs() < 0.01 {
            a.1.total_cmp(&b.1)
        } else {
            b.0.total_cmp(&a.0)
        }
    });
    Ok(lines.into_iter().map(|l| l.2).collect::<Vec<_>>().join("\n"))
}
