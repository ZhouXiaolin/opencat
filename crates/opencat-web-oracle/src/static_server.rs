
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    thread::JoinHandle,
};

use anyhow::{Context, Result, anyhow};

fn harness_page() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("web")
        .join("test-oracle.html")
}

pub struct WebAppServer {
    base_url: String,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl WebAppServer {
    pub fn new(repo: &Path) -> Result<Self> {
        let listener =
            TcpListener::bind("127.0.0.1:0").context("failed to bind web oracle server")?;
        let port = listener
            .local_addr()
            .context("failed to inspect web oracle server address")?
            .port();
        let base_url = format!("http://127.0.0.1:{port}");
        let routes = StaticRoutes::new(repo);
        let shutdown = Arc::new(AtomicBool::new(false));
        let server_shutdown = Arc::clone(&shutdown);
        let join = thread::spawn(move || {
            for stream in listener.incoming() {
                if server_shutdown.load(Ordering::Relaxed) {
                    break;
                }

                match stream {
                    Ok(stream) => {
                        let routes = routes.clone();
                        let _ = thread::spawn(move || {
                            let _ = handle_static_request(stream, &routes);
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            base_url,
            shutdown,
            join: Some(join),
        })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }
}

impl Drop for WebAppServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.base_url.strip_prefix("http://").unwrap_or_default());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[derive(Clone)]
struct StaticRoutes {
    repo: PathBuf,
}

impl StaticRoutes {
    fn new(repo: &Path) -> Self {
        Self {
            repo: repo.to_path_buf(),
        }
    }

    fn resolve(&self, request_path: &str) -> Option<PathBuf> {
        if request_path == "/" || request_path == "/test-oracle.html" {
            return Some(harness_page());
        }

        if request_path == "/wasm/web-demuxer.wasm" {
            return Some(
                self.repo
                    .join("web/node_modules/web-demuxer/dist/wasm-files/web-demuxer.wasm"),
            );
        }

        if let Some(rest) = request_path.strip_prefix("/wasm/") {
            if rest.is_empty() || rest.contains("..") {
                return None;
            }
            return Some(self.repo.join("crates/opencat-web/web/dist").join(rest));
        }

        if request_path == "/mp4box.js" {
            return Some(
                self.repo
                    .join("web/node_modules/@webav/mp4box.js/dist/mp4box.all.js"),
            );
        }

        if let Some(rest) = request_path.strip_prefix("/canvaskit/") {
            if rest.is_empty() || rest.contains("..") {
                return None;
            }
            return Some(
                self.repo
                    .join("web/node_modules/canvaskit-wasm/bin/full")
                    .join(rest),
            );
        }

        if let Some(rest) = request_path.strip_prefix("/fonts/") {
            if rest.is_empty() || rest.contains("..") {
                return None;
            }
            return Some(self.repo.join("assets").join(rest));
        }

        if let Some(rest) = request_path.strip_prefix("/assets/") {
            let rest = percent_decode(rest);
            if rest.is_empty() || rest.contains("..") {
                return None;
            }
            let mut candidates = vec![
                self.repo.join("assets").join(&rest),
                self.repo.join("examples").join(&rest),
                self.repo.join(&rest),
            ];
            if let Some(parent) = self.repo.parent() {
                candidates.push(parent.join(&rest));
            }
            for candidate in &candidates {
                if candidate.is_file() {
                    return Some(candidate.clone());
                }
            }
            return Some(self.repo.join("assets").join(rest));
        }

        None
    }
}

fn handle_static_request(mut stream: TcpStream, routes: &StaticRoutes) -> Result<()> {
    let mut buffer = [0_u8; 8192];
    let len = stream.read(&mut buffer)?;
    if len == 0 {
        return Ok(());
    }

    let header_end = buffer[..len]
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(len, |p| p + 4);
    let request = String::from_utf8_lossy(&buffer[..header_end]);
    let Some(first_line) = request.lines().next() else {
        return Ok(());
    };
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let raw_path = parts.next().unwrap_or_default();
    if method == "POST" && raw_path.split('?').next() == Some("/oracle-video") {
        return handle_oracle_video_post(&mut stream, &request, &buffer[header_end..len]);
    }
    if method == "POST" && raw_path.split('?').next() == Some("/oracle-blob") {
        let file = raw_path
            .split_once('?')
            .and_then(|(_, q)| {
                q.strip_prefix("f=")
                    .map(|n| format!("opencat-oracle-blob-{n}.bin"))
            })
            .unwrap_or_else(|| "opencat-oracle-blob.bin".to_string());
        let path = std::env::temp_dir().join(file);
        return handle_oracle_video_post_at(&mut stream, &request, &buffer[header_end..len], &path);
    }
    if method == "POST" && raw_path.split('?').next() == Some("/oracle-log") {
        return handle_oracle_log_post(&mut stream, &request, &buffer[header_end..len]);
    }
    if method != "GET" && method != "HEAD" {
        write_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        )?;
        return Ok(());
    }

    let request_path = raw_path.split('?').next().unwrap_or(raw_path);
    if let Some(upstream_path) = request_path.strip_prefix("/assets-proxy/") {
        return proxy_asset_request(&mut stream, method, upstream_path);
    }

    let Some(path) = routes.resolve(request_path) else {
        write_response(&mut stream, "404 Not Found", "text/plain", b"not found")?;
        return Ok(());
    };

    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(_) => {
            write_response(&mut stream, "404 Not Found", "text/plain", b"not found")?;
            return Ok(());
        }
    };
    let content_type = content_type_for(&path);
    if method == "HEAD" {
        write_headers(&mut stream, "200 OK", content_type, bytes.len())?;
    } else {
        write_headers(&mut stream, "200 OK", content_type, bytes.len())?;
        stream.write_all(&bytes)?;
    }
    Ok(())
}

pub(crate) fn oracle_video_path() -> PathBuf {
    std::env::temp_dir().join("opencat-oracle-video.mp4")
}

fn handle_oracle_video_post(stream: &mut TcpStream, head: &str, body_prefix: &[u8]) -> Result<()> {
    handle_oracle_video_post_at(stream, head, body_prefix, &oracle_video_path())
}

fn handle_oracle_log_post(stream: &mut TcpStream, head: &str, body_prefix: &[u8]) -> Result<()> {
    let content_length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .ok_or_else(|| anyhow!("oracle log POST missing content-length"))?;
    let mut body = body_prefix.to_vec();
    let mut chunk = [0_u8; 16_384];
    while body.len() < content_length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    let line = String::from_utf8_lossy(&body);
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    eprintln!("[oc-live] {wall} {line}");
    let path = std::env::temp_dir().join("opencat-oracle-live.log");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{wall} {line}");
    }
    write_response(stream, "200 OK", "text/plain", b"ok")?;
    Ok(())
}

fn handle_oracle_video_post_at(
    stream: &mut TcpStream,
    head: &str,
    body_prefix: &[u8],
    path: &std::path::Path,
) -> Result<()> {
    let content_length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .ok_or_else(|| anyhow!("oracle blob POST missing content-length"))?;
    let mut mp4 = body_prefix.to_vec();
    let mut chunk = [0_u8; 65_536];
    while mp4.len() < content_length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        mp4.extend_from_slice(&chunk[..n]);
    }
    if mp4.len() < content_length {
        write_response(stream, "400 Bad Request", "text/plain", b"truncated body")?;
        return Ok(());
    }
    fs::write(path, &mp4)?;
    write_response(stream, "200 OK", "text/plain", b"ok")?;
    Ok(())
}

fn proxy_asset_request(stream: &mut TcpStream, method: &str, upstream_path: &str) -> Result<()> {
    if upstream_path.is_empty() || upstream_path.contains("..") {
        write_response(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid asset path",
        )?;
        return Ok(());
    }

    let mut upstream = TcpStream::connect("127.0.0.1:8080")
        .context("connect to profile-showcase asset server at 127.0.0.1:8080")?;
    write!(
        upstream,
        "{method} /{upstream_path} HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nConnection: close\r\n\r\n"
    )?;
    std::io::copy(&mut upstream, stream)?;
    Ok(())
}

fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or_default(),
                16,
            ) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    write_headers(stream, status, content_type, body.len())?;
    stream.write_all(body)?;
    Ok(())
}

fn write_headers(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    content_len: usize,
) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {content_len}\r\n\
         Cross-Origin-Opener-Policy: same-origin\r\n\
         Cross-Origin-Embedder-Policy: require-corp\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Connection: close\r\n\
         \r\n"
    )?;
    Ok(())
}

fn content_type_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
    {
        "html" => "text/html; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "wasm" => "application/wasm",
        "css" => "text/css; charset=utf-8",
        "otf" => "font/otf",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}
