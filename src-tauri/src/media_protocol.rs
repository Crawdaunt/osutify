use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, RwLock};
use tauri::http::{header, Request, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

static MEDIA_SERVER_PORT: AtomicU16 = AtomicU16::new(0);

pub fn set_media_server_port(port: u16) {
    MEDIA_SERVER_PORT.store(port, Ordering::SeqCst);
}

pub fn media_server_port() -> u16 {
    MEDIA_SERVER_PORT.load(Ordering::Relaxed)
}

/// Starts a true loopback HTTP/1.1 streaming media server (`http://127.0.0.1:<port>/f/<b64>/media.<ext>`).
/// Unlike WebView2's `WebResourceRequested` COM interception (which stalls `<audio>` element pipelines
/// across rapid track transitions), Chromium's native HTTP media engine handles concurrent connections,
/// byte-range seeking, connection aborting, and image caching natively at full OS speed!
pub fn start_local_media_server(allowlist: MediaAllowlist) -> Result<u16, String> {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    std_listener
        .set_nonblocking(true)
        .map_err(|e| e.to_string())?;
    let port = std_listener.local_addr().map_err(|e| e.to_string())?.port();
    set_media_server_port(port);

    tauri::async_runtime::spawn(async move {
        let Ok(listener) = TcpListener::from_std(std_listener) else {
            return;
        };
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let _ = stream.set_nodelay(true);
            let allow = allowlist.clone();
            tauri::async_runtime::spawn(async move {
                let _ = serve_http_connection(stream, allow).await;
            });
        }
    });

    Ok(port)
}

async fn serve_http_connection(mut stream: TcpStream, allowlist: MediaAllowlist) -> std::io::Result<()> {
    let mut req_buf = Vec::with_capacity(4096);
    let mut temp = [0u8; 4096];

    // Keep-alive loop so Chromium can reuse TCP sockets across thumbnails & Range chunks!
    loop {
        req_buf.clear();
        let header_end = loop {
            let read_res =
                tokio::time::timeout(std::time::Duration::from_secs(15), stream.read(&mut temp))
                    .await;
            let Ok(Ok(n)) = read_res else {
                return Ok(());
            };
            if n == 0 {
                return Ok(());
            }
            req_buf.extend_from_slice(&temp[..n]);
            if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            if req_buf.len() > 32 * 1024 {
                return Ok(());
            }
        };

        let header_text = String::from_utf8_lossy(&req_buf[..header_end]);
        let mut lines = header_text.lines();
        let Some(req_line) = lines.next() else {
            return Ok(());
        };
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let raw_target = parts.next().unwrap_or("");

        if method == "OPTIONS" {
            let resp = concat!(
                "HTTP/1.1 204 No Content\r\n",
                "Access-Control-Allow-Origin: *\r\n",
                "Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\n",
                "Access-Control-Allow-Headers: Range\r\n",
                "Content-Length: 0\r\n",
                "Connection: keep-alive\r\n\r\n"
            );
            stream.write_all(resp.as_bytes()).await?;
            continue;
        }

        if method != "GET" && method != "HEAD" {
            let _ = write_empty_http(&mut stream, "405 Method Not Allowed", false).await;
            return Ok(());
        }

        let is_head = method == "HEAD";
        let mut range_header: Option<String> = None;
        let mut close_conn = false;

        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let k_trim = k.trim();
                let v_trim = v.trim();
                if k_trim.eq_ignore_ascii_case("range") {
                    range_header = Some(v_trim.to_string());
                } else if k_trim.eq_ignore_ascii_case("connection")
                    && v_trim.eq_ignore_ascii_case("close")
                {
                    close_conn = true;
                }
            }
        }

        let path_part = raw_target.split('?').next().unwrap_or(raw_target);
        let decoded_path = path_part
            .strip_prefix("/f/")
            .and_then(|rest| rest.split('/').next())
            .and_then(|tok| URL_SAFE_NO_PAD.decode(tok).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .map(PathBuf::from);

        let Some(file_path) = decoded_path else {
            write_empty_http(&mut stream, "400 Bad Request", close_conn).await?;
            if close_conn {
                return Ok(());
            }
            continue;
        };

        if !allowlist.is_allowed(&file_path) {
            write_empty_http(&mut stream, "403 Forbidden", close_conn).await?;
            if close_conn {
                return Ok(());
            }
            continue;
        }

        let Ok(mut file) = tokio::fs::File::open(&file_path).await else {
            write_empty_http(&mut stream, "404 Not Found", close_conn).await?;
            if close_conn {
                return Ok(());
            }
            continue;
        };
        let Ok(meta) = file.metadata().await else {
            write_empty_http(&mut stream, "404 Not Found", close_conn).await?;
            if close_conn {
                return Ok(());
            }
            continue;
        };
        let total = meta.len();

        // Sniff first 16 bytes for exact MIME
        let mut head_bytes = [0u8; 16];
        let n_head = file.read(&mut head_bytes).await.unwrap_or(0);
        let _ = file.seek(SeekFrom::Start(0)).await;
        let mime = resolve_mime_from_slice(&file_path, path_part, &head_bytes[..n_head]);
        let conn_hdr = if close_conn { "close" } else { "keep-alive" };

        if let Some(ref r_hdr) = range_header {
            if let Some((start, end)) = parse_range(r_hdr, total) {
                let len = end - start + 1;
                if file.seek(SeekFrom::Start(start)).await.is_err() {
                    write_empty_http(&mut stream, "500 Internal Server Error", true).await?;
                    return Ok(());
                }
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\nContent-Range: bytes {start}-{end}/{total}\r\nCache-Control: public, max-age=86400\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Expose-Headers: Content-Length, Content-Range, Accept-Ranges\r\nConnection: {conn_hdr}\r\n\r\n"
                );
                stream.write_all(hdr.as_bytes()).await?;
                if !is_head {
                    let mut limited = file.take(len);
                    if tokio::io::copy(&mut limited, &mut stream).await.is_err() {
                        // Client aborted mid-stream (e.g., user skipped to next track!) — exit cleanly!
                        return Ok(());
                    }
                }
            } else {
                let hdr = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nConnection: {conn_hdr}\r\n\r\n"
                );
                stream.write_all(hdr.as_bytes()).await?;
            }
        } else {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nCache-Control: public, max-age=86400\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Expose-Headers: Content-Length, Content-Range, Accept-Ranges\r\nConnection: {conn_hdr}\r\n\r\n"
            );
            stream.write_all(hdr.as_bytes()).await?;
            if !is_head {
                if tokio::io::copy(&mut file, &mut stream).await.is_err() {
                    return Ok(());
                }
            }
        }

        if close_conn {
            return Ok(());
        }
    }
}

async fn write_empty_http(
    stream: &mut TcpStream,
    status: &str,
    close: bool,
) -> std::io::Result<()> {
    let conn = if close { "close" } else { "keep-alive" };
    let msg = format!(
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nConnection: {conn}\r\n\r\n"
    );
    stream.write_all(msg.as_bytes()).await
}

#[derive(Default)]
struct AllowState {
    roots: Vec<PathBuf>,
    files: HashSet<PathBuf>,
}

#[derive(Clone, Default)]
pub struct MediaAllowlist {
    inner: Arc<RwLock<AllowState>>,
}

impl MediaAllowlist {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_roots(&self, roots: &[PathBuf]) {
        let normalized: Vec<PathBuf> = roots.iter().map(|p| normalize_path(p)).collect();
        if let Ok(mut guard) = self.inner.write() {
            guard.roots = normalized;
        }
    }

    pub fn add_root(&self, root: &Path) {
        let norm = normalize_path(root);
        if let Ok(mut guard) = self.inner.write() {
            if !guard.roots.contains(&norm) {
                guard.roots.push(norm);
            }
        }
    }

    pub fn allow_file(&self, file: &Path) {
        let norm = normalize_path(file);
        if let Ok(mut guard) = self.inner.write() {
            guard.files.insert(norm);
        }
    }

    pub fn is_allowed(&self, candidate: &Path) -> bool {
        let meta = match std::fs::symlink_metadata(candidate) {
            Ok(m) if m.file_type().is_file() => m,
            _ => return false,
        };
        let _ = meta;
        // Fast lexical check first (avoids expensive Win32 canonicalize syscall on every cover/chunk!)
        let fast_norm = normalize_path_fast(candidate);
        if let Ok(guard) = self.inner.read() {
            if guard.files.contains(&fast_norm)
                || guard.roots.iter().any(|root| fast_norm.starts_with(root))
            {
                return true;
            }
        }
        // Fallback to full canonicalize for 8.3 short paths or symlinks
        let norm = normalize_path(candidate);
        let Ok(guard) = self.inner.read() else {
            return false;
        };
        if guard.files.contains(&norm) {
            return true;
        }
        guard.roots.iter().any(|root| norm.starts_with(root))
    }
}

pub fn normalize_path_fast(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    let raw = normalized.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    PathBuf::from(stripped.to_ascii_lowercase())
}

pub fn normalize_path(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = resolved.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    PathBuf::from(stripped.to_ascii_lowercase())
}

pub fn path_to_media_url(path: &Path) -> String {
    path_to_media_url_with_hint(path, None)
}

pub fn path_to_media_url_with_hint(path: &Path, ext_hint: Option<&str>) -> String {
    let clean = path.to_string_lossy();
    let stripped = clean.strip_prefix(r"\\?\").unwrap_or(&clean);
    let encoded = URL_SAFE_NO_PAD.encode(stripped.as_bytes());
    let ext = ext_hint
        .and_then(|h| {
            Path::new(h)
                .extension()
                .and_then(|e| e.to_str())
                .or(Some(h.trim_start_matches('.')))
        })
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .or_else(|| {
            path.extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
        })
        .unwrap_or("bin")
        .to_ascii_lowercase();
    let port = media_server_port();
    if port > 0 {
        format!("http://127.0.0.1:{port}/f/{encoded}/media.{ext}")
    } else {
        format!("http://wmedia.localhost/f/{encoded}/media.{ext}")
    }
}

pub fn media_url_to_path(url: &str) -> Option<PathBuf> {
    if let Some(after_loopback) = url.strip_prefix("http://127.0.0.1:") {
        if let Some((_, path_rest)) = after_loopback.split_once("/f/") {
            let token = path_rest.split('/').next()?;
            let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
            let text = String::from_utf8(bytes).ok()?;
            return Some(PathBuf::from(text));
        }
    }
    if let Some(rest) = url
        .strip_prefix("http://wmedia.localhost/f/")
        .or_else(|| url.strip_prefix("https://wmedia.localhost/f/"))
        .or_else(|| url.strip_prefix("wmedia://localhost/f/"))
        .or_else(|| url.strip_prefix("wmedia://f/"))
    {
        let token = rest.split('/').next()?;
        let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        return Some(PathBuf::from(text));
    }
    if url.starts_with("file://") {
        if let Ok(parsed) = url::Url::parse(url) {
            if let Ok(p) = parsed.to_file_path() {
                return Some(p);
            }
        }
    }
    None
}

fn mime_for_ext(ext_lower: &str) -> Option<&'static str> {
    match ext_lower {
        "mp3" => Some("audio/mpeg"),
        "ogg" | "oga" => Some("audio/ogg"),
        "opus" => Some("audio/opus"),
        "wav" => Some("audio/wav"),
        "flac" => Some("audio/flac"),
        "m4a" | "aac" => Some("audio/mp4"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "avi" => Some("video/x-msvideo"),
        "mkv" => Some("video/x-matroska"),
        "mov" => Some("video/quicktime"),
        "mpg" | "mpeg" => Some("video/mpeg"),
        "wmv" => Some("video/x-ms-wmv"),
        "osu" | "osb" => Some("text/plain; charset=utf-8"),
        _ => None,
    }
}

/// Magic-byte MIME sniffer for extensionless `osu!lazer` SHA256 files (`files/<h0>/<h01>/<sha256>`)
/// and misnamed beatmap backgrounds (e.g. a PNG saved with a `.jpg` filename).
pub fn sniff_mime_from_header(header: &[u8]) -> Option<&'static str> {
    // Images
    if header.len() >= 3 && header[0..3] == [0xFF, 0xD8, 0xFF] {
        return Some("image/jpeg");
    }
    if header.len() >= 8 && header[0..8] == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("image/png");
    }
    if header.len() >= 6 && (&header[0..6] == b"GIF87a" || &header[0..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if header.len() >= 2 && &header[0..2] == b"BM" {
        return Some("image/bmp");
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" {
        if &header[8..12] == b"WEBP" {
            return Some("image/webp");
        }
        if &header[8..12] == b"WAVE" {
            return Some("audio/wav");
        }
        if &header[8..12] == b"AVI " {
            return Some("video/x-msvideo");
        }
    }
    // Audio & Video containers
    if header.len() >= 4 && &header[0..4] == b"OggS" {
        return Some("audio/ogg");
    }
    if header.len() >= 4 && &header[0..4] == b"fLaC" {
        return Some("audio/flac");
    }
    if header.len() >= 3 && &header[0..3] == b"ID3" {
        return Some("audio/mpeg");
    }
    if header.len() >= 2 && header[0] == 0xFF && (header[1] & 0xE0) == 0xE0 && (header[1] & 0x06) != 0 {
        return Some("audio/mpeg");
    }
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        let brand = &header[8..12];
        if brand == b"M4A " || brand == b"M4B " {
            return Some("audio/mp4");
        }
        return Some("video/mp4");
    }
    if header.len() >= 4 && header[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some("video/webm");
    }
    // Text (.osu / .osb)
    let text_head = header.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(header);
    if text_head.starts_with(b"osu file format") || text_head.starts_with(b"[Events]") || text_head.starts_with(b"[General]") {
        return Some("text/plain; charset=utf-8");
    }
    None
}

fn resolve_mime_from_slice(file_path: &Path, uri_path: &str, head: &[u8]) -> &'static str {
    if let Some(sniffed) = sniff_mime_from_header(head) {
        return sniffed;
    }
    if let Some(ext) = file_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
    {
        if let Some(m) = mime_for_ext(&ext) {
            return m;
        }
    }
    if let Some(ext) = Path::new(uri_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
    {
        if let Some(m) = mime_for_ext(&ext) {
            return m;
        }
    }
    "application/octet-stream"
}

fn resolve_mime(file_path: &Path, uri_path: &str, file: &mut File) -> &'static str {
    // 1. Sniff first 16 bytes so extensionless lazer SHA256 files & misnamed PNG/JPG covers ALWAYS get the exact MIME!
    let mut head = [0u8; 16];
    let n = file.read(&mut head).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(0));
    resolve_mime_from_slice(file_path, uri_path, &head[..n])
}

fn parse_range(header_val: &str, total: u64) -> Option<(u64, u64)> {
    let spec = header_val.strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 || total == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        Some((start, total - 1))
    } else {
        let start: u64 = start_s.parse().ok()?;
        if start >= total {
            return None;
        }
        let end = if end_s.is_empty() {
            total - 1
        } else {
            end_s.parse::<u64>().ok()?.min(total - 1)
        };
        if start <= end {
            Some((start, end))
        } else {
            None
        }
    }
}

pub fn handle_media_request(allowlist: &MediaAllowlist, req: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let uri = req.uri().to_string();
    let path_part = req.uri().path();
    let decoded_path = if let Some(rest) = path_part.strip_prefix("/f/") {
        rest.split('/')
            .next()
            .and_then(|tok| URL_SAFE_NO_PAD.decode(tok).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .map(PathBuf::from)
    } else {
        media_url_to_path(&uri)
    };

    let Some(file_path) = decoded_path else {
        return empty_response(StatusCode::BAD_REQUEST);
    };

    if !allowlist.is_allowed(&file_path) {
        return empty_response(StatusCode::FORBIDDEN);
    }

    let mut file = match File::open(&file_path) {
        Ok(f) => f,
        Err(_) => return empty_response(StatusCode::NOT_FOUND),
    };
    let total = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => return empty_response(StatusCode::NOT_FOUND),
    };
    let mime = resolve_mime(&file_path, path_part, &mut file);
    let cache_ctrl = "public, max-age=86400";

    if let Some(range_hdr) = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some((start, end)) = parse_range(range_hdr, total) {
            // Cap initial/open-ended audio/video Range chunks at 2 MB so rapid track switching
            // starts playback in <10 ms instead of reading the entire file on every skip!
            let chunk_cap: u64 = 2 * 1024 * 1024;
            let capped_end = end.min(start.saturating_add(chunk_cap - 1)).min(total - 1);
            let len = (capped_end - start + 1) as usize;
            if file.seek(SeekFrom::Start(start)).is_err() {
                return empty_response(StatusCode::INTERNAL_SERVER_ERROR);
            }
            let mut buf = vec![0u8; len];
            if file.read_exact(&mut buf).is_err() {
                return empty_response(StatusCode::INTERNAL_SERVER_ERROR);
            }
            return Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CACHE_CONTROL, cache_ctrl)
                .header(header::CONTENT_LENGTH, len.to_string())
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{capped_end}/{total}"),
                )
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(buf)
                .unwrap_or_else(|_| empty_response(StatusCode::INTERNAL_SERVER_ERROR));
        } else {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{total}"))
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(Vec::new())
                .unwrap_or_else(|_| empty_response(StatusCode::RANGE_NOT_SATISFIABLE));
        }
    }

    // Full GET request (covers, .osu timing files, waveform fetch up to 64 MB)
    if total > 64 * 1024 * 1024 {
        return empty_response(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let mut buf = Vec::with_capacity(total as usize);
    if file.read_to_end(&mut buf).is_err() {
        return empty_response(StatusCode::INTERNAL_SERVER_ERROR);
    }

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, cache_ctrl)
        .header(header::CONTENT_LENGTH, buf.len().to_string())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(buf)
        .unwrap_or_else(|_| empty_response(StatusCode::INTERNAL_SERVER_ERROR))
}

fn empty_response(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(Vec::new())
        .unwrap()
}
