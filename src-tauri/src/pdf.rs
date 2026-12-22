//! Writes the page prepared for printing to a PDF file, with the browser engine that shows it.

use std::path::Path;

/// Adds `.pdf` to a name that lacks it. Refuses a changed name that is already taken, because the
/// save dialog only asked about the original one.
pub fn resolve_pdf_path(path: &str) -> Result<String, String> {
    let has_extension = Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if has_extension {
        return Ok(path.to_string());
    }
    let resolved = format!("{path}.pdf");
    if Path::new(&resolved).exists() {
        return Err(format!("{resolved} already exists, so nothing was exported"));
    }
    Ok(resolved)
}

/// Prints the window's print view to `path`, on paper of the given size in points. Blocks until
/// the file is written, so it must not run on the main thread.
#[cfg(windows)]
pub fn write_pdf(
    window: &tauri::WebviewWindow,
    path: &str,
    (width, height): (f32, f32),
) -> Result<(), String> {
    use std::sync::mpsc;
    use std::time::Duration;

    let (done, result) = mpsc::channel();
    let target = path.to_string();
    window
        .with_webview(move |webview| {
            let failed = done.clone();
            if let Err(e) = start_printing(&webview, &target, (width, height), done) {
                let _ = failed.send(Err(e.message()));
            }
        })
        .map_err(|e| e.to_string())?;
    result
        .recv_timeout(Duration::from_secs(120))
        .unwrap_or_else(|_| Err("it took too long".to_string()))
        .map_err(|e| format!("Could not export the PDF: {e}"))
}

#[cfg(windows)]
fn start_printing(
    webview: &tauri::webview::PlatformWebview,
    path: &str,
    (width, height): (f32, f32),
    done: std::sync::mpsc::Sender<Result<(), String>>,
) -> windows_core::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Environment6, ICoreWebView2_7,
    };
    use webview2_com::PrintToPdfCompletedHandler;
    use windows_core::{Interface, HSTRING};

    const POINTS_PER_INCH: f64 = 72.0;
    // SAFETY: COM calls on live objects, made on the thread that owns the webview.
    unsafe {
        let settings = webview
            .environment()
            .cast::<ICoreWebView2Environment6>()?
            .CreatePrintSettings()?;
        settings.SetPageWidth(f64::from(width) / POINTS_PER_INCH)?;
        settings.SetPageHeight(f64::from(height) / POINTS_PER_INCH)?;
        // The pages bring their own margins.
        settings.SetMarginTop(0.0)?;
        settings.SetMarginBottom(0.0)?;
        settings.SetMarginLeft(0.0)?;
        settings.SetMarginRight(0.0)?;
        settings.SetShouldPrintHeaderAndFooter(false)?;

        let handler = PrintToPdfCompletedHandler::create(Box::new(move |status, written| {
            let outcome = match status {
                Err(e) => Err(e.message()),
                Ok(()) if !written => {
                    Err("the file may be open in another program or in a protected folder".into())
                }
                Ok(()) => Ok(()),
            };
            let _ = done.send(outcome);
            Ok(())
        }));
        webview
            .controller()
            .CoreWebView2()?
            .cast::<ICoreWebView2_7>()?
            .PrintToPdf(&HSTRING::from(path), &settings, &handler)
    }
}

#[cfg(not(windows))]
pub fn write_pdf(_: &tauri::WebviewWindow, _: &str, _: (f32, f32)) -> Result<(), String> {
    Err("PDF export needs Windows. Use Print and choose to save as PDF there".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_get_the_pdf_extension_without_replacing_files() {
        assert_eq!(resolve_pdf_path("a/Song.PDF").unwrap(), "a/Song.PDF");
        let dir = std::env::temp_dir().join(format!("kc-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let typed = dir.join("Op. 5").to_string_lossy().into_owned();
        let resolved = resolve_pdf_path(&typed).unwrap();
        assert_eq!(resolved, format!("{typed}.pdf"));
        std::fs::write(&resolved, "existing").unwrap();
        assert!(resolve_pdf_path(&typed).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
