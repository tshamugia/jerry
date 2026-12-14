//! The asset protocol: the file in a window's preview, for the preview's viewers (`<img>`,
//! `<video>`, `<audio>`, `fetch`; Tech PRD «Preview», #69). In WebView2 its URLs are
//! `http://asset.localhost/<token>`, with the token `preview_open` gave the window for its
//! preview (`preview.rs`); the query string is ignored.
//!
//! Jerry's own handler on the `asset` scheme, not Tauri's asset protocol: Tauri's scope only ever
//! grows and takes file paths from the page, while this one serves a window only the one file it
//! previews now, and the path never leaves Rust (CLAUDE.md, architecture rule 4).
//!
//! - A token that isn't the window's preview now, or a file that went away: `404`. A file
//!   Windows refuses to open: `403`; one another program holds: `423`.
//! - A cloud-only file is never read, which would download it: `403`. Checked on every request,
//!   since a file can go online-only while it is in preview.
//! - One `Range: bytes=…` (a `<video>` seeking, pdf.js): `206` with at most [`MAX_PART`] bytes,
//!   `416` past the end. Without one, the whole file up to [`MAX_WHOLE`]; a larger one is `413`
//!   and must be asked for in ranges (a response is a whole buffer, never a stream).
//! - Nothing is kept by WebView2 (`no-store`); `nosniff` and a sandboxing CSP, so a file's content
//!   never runs as a page.
//!
//! The handler runs on the main thread: the file is read on a background thread and answered
//! from there.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use jerry_core::job::run_job;
use jerry_core::{ErrorCode, JerryError};
use tauri::http::{HeaderValue, Method, Request, Response, StatusCode, header};
use tauri::{Manager, Runtime, UriSchemeContext, UriSchemeResponder};

use crate::icons::status;
use crate::preview::Previews;

/// The protocol's scheme.
pub const SCHEME: &str = "asset";

/// Most bytes one range answer carries: a player asks again for the rest.
pub const MAX_PART: u64 = 4 << 20;

/// The largest file served whole, without a range.
pub const MAX_WHOLE: u64 = 64 << 20;

/// What a request asks of a file `len` bytes long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    Whole,
    /// Bytes `start` to `end`, both included.
    Part {
        start: u64,
        end: u64,
    },
    Unsatisfiable,
}

/// Answers one `asset://` request (registered in `lib.rs`).
pub fn protocol<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let origin = request.headers().get(header::ORIGIN).cloned();
    if request.method() == Method::OPTIONS {
        responder.respond(with_cors(status(StatusCode::NO_CONTENT), origin.as_ref()));
        return;
    }
    let Some(token) = parse(request.uri().path()) else {
        responder.respond(with_cors(status(StatusCode::BAD_REQUEST), origin.as_ref()));
        return;
    };
    let previews = context.app_handle().state::<Previews>();
    let Some(path) = previews.file(context.webview_label(), token) else {
        responder.respond(with_cors(status(StatusCode::NOT_FOUND), origin.as_ref()));
        return;
    };
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|range| range.to_str().ok())
        .map(str::to_owned);
    let head = request.method() == Method::HEAD;
    tauri::async_runtime::spawn_blocking(move || {
        let response = run_job("asset", || Ok(serve(&path, range.as_deref(), head)))
            .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR));
        responder.respond(with_cors(response, origin.as_ref()));
    });
}

/// The token in the path of an `asset://` URL.
fn parse(path: &str) -> Option<u32> {
    let token: u32 = path.strip_prefix('/')?.parse().ok()?;
    (token > 0).then_some(token)
}

/// Reads the part of the file at `path` that `range` asks for. Runs on a background thread.
fn serve(path: &Path, range: Option<&str>, head: bool) -> Response<Vec<u8>> {
    if jerry_win::icons::is_cloud_only(path) {
        return status(StatusCode::FORBIDDEN);
    }
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) => return status(failed(error)),
    };
    let len = match file.metadata() {
        Ok(metadata) => metadata.len(),
        Err(error) => return status(failed(error)),
    };
    let (code, start, count) = match plan(range, len) {
        Plan::Whole if len > MAX_WHOLE => return status(StatusCode::PAYLOAD_TOO_LARGE),
        Plan::Whole => (StatusCode::OK, 0, len),
        Plan::Part { start, end } => (StatusCode::PARTIAL_CONTENT, start, end - start + 1),
        Plan::Unsatisfiable => {
            let mut response = status(StatusCode::RANGE_NOT_SATISFIABLE);
            insert(
                &mut response,
                header::CONTENT_RANGE,
                &format!("bytes */{len}"),
            );
            return response;
        }
    };
    let mut body = Vec::new();
    if !head {
        let read = file
            .seek(SeekFrom::Start(start))
            .and_then(|_| (&mut file).take(count).read_to_end(&mut body));
        if let Err(error) = read {
            return status(failed(error));
        }
        if body.len() as u64 != count {
            // The file got shorter while it was read: ask again.
            return status(StatusCode::CONFLICT);
        }
    }
    let mut response = Response::new(body);
    *response.status_mut() = code;
    insert(&mut response, header::CONTENT_TYPE, content_type(path));
    insert(&mut response, header::CONTENT_LENGTH, &count.to_string());
    insert(&mut response, header::ACCEPT_RANGES, "bytes");
    if code == StatusCode::PARTIAL_CONTENT {
        let end = start + count - 1;
        insert(
            &mut response,
            header::CONTENT_RANGE,
            &format!("bytes {start}-{end}/{len}"),
        );
    }
    insert(&mut response, header::CACHE_CONTROL, "no-store");
    insert(&mut response, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    insert(
        &mut response,
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; sandbox",
    );
    response
}

/// What `Range` (one range of bytes) asks of a file `len` bytes long. A header that isn't one
/// Jerry understands is ignored, as HTTP says: the whole file.
fn plan(range: Option<&str>, len: u64) -> Plan {
    let Some(spec) = range.and_then(|range| range.trim().strip_prefix("bytes=")) else {
        return Plan::Whole;
    };
    // Several ranges: only the first, as one part.
    let first = spec.split(',').next().unwrap_or_default().trim();
    let Some((from, to)) = first.split_once('-') else {
        return Plan::Whole;
    };
    let (from, to) = (from.trim(), to.trim());
    let (start, end) = if from.is_empty() {
        // The last `to` bytes.
        let Ok(suffix) = to.parse::<u64>() else {
            return Plan::Whole;
        };
        if suffix == 0 || len == 0 {
            return Plan::Unsatisfiable;
        }
        (len.saturating_sub(suffix), len - 1)
    } else {
        let Ok(start) = from.parse::<u64>() else {
            return Plan::Whole;
        };
        let end = if to.is_empty() {
            u64::MAX
        } else {
            match to.parse::<u64>() {
                Ok(end) if end >= start => end,
                _ => return Plan::Whole,
            }
        };
        if start >= len {
            return Plan::Unsatisfiable;
        }
        (start, end.min(len - 1))
    };
    Plan::Part {
        start,
        end: end.min(start.saturating_add(MAX_PART - 1)),
    }
}

/// The status for a file that couldn't be read; the viewers say why in words
/// (`src/features/preview/viewers/failure.ts`).
fn failed(error: io::Error) -> StatusCode {
    match JerryError::from(error).code {
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::AccessDenied => StatusCode::FORBIDDEN,
        ErrorCode::InUse { .. } => StatusCode::LOCKED,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// The type a viewer needs, by the file's extension; anything else is plain bytes.
fn content_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "pdf" => "application/pdf",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

/// Lets the page `fetch` the file (pdf.js, text): the asset protocol is another origin than the
/// page's. Only Jerry's own pages run in its WebView2, so the asking origin is Jerry's.
fn with_cors(mut response: Response<Vec<u8>>, origin: Option<&HeaderValue>) -> Response<Vec<u8>> {
    if let Some(origin) = origin {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Range"),
        );
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("Accept-Ranges, Content-Length, Content-Range"),
        );
    }
    response
}

fn insert(response: &mut Response<Vec<u8>>, name: header::HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response.headers_mut().insert(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tokens() {
        assert_eq!(parse("/7"), Some(7));
        assert_eq!(parse("/0"), None);
        assert_eq!(parse("/"), None);
        assert_eq!(parse(r"/C:\secret.txt"), None, "never a path");
        assert_eq!(parse("/7/8"), None);
    }

    #[test]
    fn plans_ranges() {
        let part = |start, end| Plan::Part { start, end };
        assert_eq!(plan(None, 100), Plan::Whole);
        assert_eq!(plan(Some("bytes=0-"), 100), part(0, 99));
        assert_eq!(plan(Some("bytes=10-19"), 100), part(10, 19));
        assert_eq!(plan(Some("bytes=90-500"), 100), part(90, 99));
        assert_eq!(plan(Some("bytes=-10"), 100), part(90, 99));
        assert_eq!(plan(Some("bytes=-500"), 100), part(0, 99));
        assert_eq!(plan(Some("bytes=5-9, 20-29"), 100), part(5, 9), "the first");
        assert_eq!(plan(Some("bytes=100-"), 100), Plan::Unsatisfiable);
        assert_eq!(plan(Some("bytes=-0"), 100), Plan::Unsatisfiable);
        assert_eq!(plan(Some("bytes=0-"), 0), Plan::Unsatisfiable);
        // What isn't a range of bytes is ignored.
        assert_eq!(plan(Some("items=0-5"), 100), Plan::Whole);
        assert_eq!(plan(Some("bytes=9-5"), 100), Plan::Whole);
        assert_eq!(plan(Some("bytes=x-5"), 100), Plan::Whole);
        // A long range is answered a part at a time.
        assert_eq!(plan(Some("bytes=0-"), 1 << 40), part(0, MAX_PART - 1));
    }

    fn header(response: &Response<Vec<u8>>, name: header::HeaderName) -> &str {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }

    #[test]
    fn serves_a_file_whole_or_in_parts() {
        let dir = tempfile::tempdir().expect("temp folder");
        let file = dir.path().join("ფოტო.JPG");
        let bytes: Vec<u8> = (0..=255).collect();
        std::fs::write(&file, &bytes).expect("written");

        let whole = serve(&file, None, false);
        assert_eq!(whole.status(), StatusCode::OK);
        assert_eq!(whole.body(), &bytes);
        assert_eq!(header(&whole, header::CONTENT_TYPE), "image/jpeg");
        assert_eq!(header(&whole, header::CONTENT_LENGTH), "256");
        assert_eq!(header(&whole, header::ACCEPT_RANGES), "bytes");
        assert_eq!(header(&whole, header::CACHE_CONTROL), "no-store");

        let part = serve(&file, Some("bytes=16-31"), false);
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.body(), &bytes[16..32]);
        assert_eq!(header(&part, header::CONTENT_RANGE), "bytes 16-31/256");

        let head = serve(&file, None, true);
        assert_eq!(head.status(), StatusCode::OK);
        assert!(head.body().is_empty());
        assert_eq!(header(&head, header::CONTENT_LENGTH), "256");

        let past = serve(&file, Some("bytes=300-"), false);
        assert_eq!(past.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(header(&past, header::CONTENT_RANGE), "bytes */256");

        let gone = serve(&dir.path().join("gone.pdf"), None, false);
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn a_file_another_program_holds_is_locked() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().expect("temp folder");
        let file = dir.path().join("გეგმა.pdf");
        std::fs::write(&file, b"%PDF-1.7").expect("written");
        let held = File::options()
            .read(true)
            .share_mode(0)
            .open(&file)
            .expect("held");
        assert_eq!(serve(&file, None, false).status(), StatusCode::LOCKED);
        assert_eq!(serve(&file, None, true).status(), StatusCode::LOCKED);
        drop(held);
        assert_eq!(serve(&file, None, false).status(), StatusCode::OK);
    }

    /// An SVG can carry scripts. The viewers show it only in an `<img>`, which runs none; should
    /// one ever open as a page, its own policy still lets nothing in it run or load.
    #[test]
    fn an_svg_never_runs_as_a_page() {
        let dir = tempfile::tempdir().expect("temp folder");
        let file = dir.path().join("logo.svg");
        std::fs::write(&file, b"<svg onload=\"alert(1)\"/>").expect("written");
        let response = serve(&file, None, false);
        assert_eq!(header(&response, header::CONTENT_TYPE), "image/svg+xml");
        assert_eq!(
            header(&response, header::CONTENT_SECURITY_POLICY),
            "default-src 'none'; sandbox"
        );
        assert_eq!(header(&response, header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    }

    #[test]
    fn types_go_by_extension() {
        assert_eq!(
            content_type(Path::new(r"C:\a\ნახაზი.PDF")),
            "application/pdf"
        );
        assert_eq!(content_type(Path::new("clip.mp4")), "video/mp4");
        assert_eq!(content_type(Path::new("logo.svg")), "image/svg+xml");
        assert_eq!(
            content_type(Path::new("drawing.dwg")),
            "application/octet-stream"
        );
        assert_eq!(
            content_type(Path::new("README")),
            "application/octet-stream"
        );
    }

    #[test]
    fn the_page_may_fetch_it() {
        let origin = HeaderValue::from_static("http://tauri.localhost");
        let response = with_cors(status(StatusCode::OK), Some(&origin));
        assert_eq!(
            header(&response, header::ACCESS_CONTROL_ALLOW_ORIGIN),
            "http://tauri.localhost"
        );
        assert_eq!(
            header(&response, header::ACCESS_CONTROL_ALLOW_HEADERS),
            "Range"
        );
        let plain = with_cors(status(StatusCode::OK), None);
        assert!(
            plain
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none()
        );
    }
}
