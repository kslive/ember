//! NSURLSession wrapper against a local one-shot HTTP/1.1 server (no external network).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::thread;

use ember_platform::http::{self, CancelToken, HttpError, Redirects, Request};

/// Serves `n` connections; `route(path, request_headers) -> raw response bytes`.
fn serve(n: usize, route: impl Fn(&str, &str) -> Vec<u8> + Send + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    thread::spawn(move || {
        for _ in 0..n {
            let Ok((mut s, _)) = l.accept() else { return };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut head = String::new();
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                head.push_str(&line);
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            head.push_str(&String::from_utf8_lossy(&body));
            let path = first.split(' ').nth(1).unwrap_or("/").to_owned();
            let _ = s.write_all(&route(&path, &head));
            let _ = s.flush();
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn ok(body: &str) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Test: yes\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

#[test]
fn send_get_post_headers_and_status() {
    let base = serve(2, |path, head| match path {
        "/a" => ok(if head.contains("x-key: v1") || head.contains("X-Key: v1") { "hdr" } else { "nohdr" }),
        _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope".to_vec(),
    });
    let b2 = base.clone();
    thread::spawn(move || {
        let r = http::send(Request {
            url: format!("{b2}/a"),
            method: "POST".into(),
            headers: vec![("X-Key".into(), "v1".into())],
            body: Some(b"{}".to_vec()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"hdr");
        assert_eq!(r.header("x-test"), Some("yes"));
        let r = http::send(Request::get(format!("{b2}/missing"))).unwrap();
        assert_eq!(r.status, 404);
        assert_eq!(r.body, b"nope");
    })
    .join()
    .unwrap();
}

#[test]
fn redirect_policies() {
    let base = serve(4, move |path, _| match path {
        "/rel" => b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        "/abs" => b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec(),
        _ => ok("final"),
    });
    thread::spawn(move || {
        let r = http::send(Request { url: format!("{base}/rel"), redirect: Redirects::RelativeOnly, ..Default::default() })
            .unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, &b"final"[..]));
        assert!(r.url.ends_with("/final"));
        let r = http::send(Request { url: format!("{base}/abs"), redirect: Redirects::RelativeOnly, ..Default::default() })
            .unwrap();
        assert_eq!(r.status, 302);
        assert_eq!(r.header("location"), Some("http://127.0.0.1:1/x"));
        let r = http::send(Request { url: format!("{base}/rel"), redirect: Redirects::None, ..Default::default() }).unwrap();
        assert_eq!(r.status, 302);
    })
    .join()
    .unwrap();
}

#[test]
fn stream_lines_like_async_line_sequence() {
    let base = serve(1, |_, _| {
        let body = "data: a\r\n\r\n: keep\n\ndata: b\rlast";
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
    });
    thread::spawn(move || {
        let s = http::stream_lines(Request::get(base), &CancelToken::new()).unwrap();
        assert_eq!(s.status, 200);
        let lines: Vec<String> = s.map(Result::unwrap).collect();
        assert_eq!(lines, ["data: a", ": keep", "data: b", "last"]);
    })
    .join()
    .unwrap();
}

#[test]
fn download_progress_status_and_cancel() {
    let payload = "x".repeat(200_000);
    let p2 = payload.clone();
    let base = serve(2, move |path, _| match path {
        "/f" => ok(&p2),
        _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 1\r\nConnection: close\r\n\r\n?".to_vec(),
    });
    thread::spawn(move || {
        let last = Mutex::new((0u64, None));
        let path = http::download(&format!("{base}/f"), &[], &|w, t| *last.lock().unwrap() = (w, t), &CancelToken::new())
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap().len(), payload.len());
        assert_eq!(*last.lock().unwrap(), (payload.len() as u64, Some(payload.len() as u64)));
        std::fs::remove_file(path).unwrap();
        let e = http::download(&format!("{base}/nope"), &[], &|_, _| {}, &CancelToken::new()).unwrap_err();
        assert_eq!(e, HttpError::Status(404));
        let c = CancelToken::new();
        c.cancel();
        let e = http::download("http://127.0.0.1:9/never", &[], &|_, _| {}, &c).unwrap_err();
        assert_eq!(e, HttpError::Cancelled);
    })
    .join()
    .unwrap();
}

#[test]
fn download_append_resumes() {
    let base = serve(2, |path, head| match path {
        "/f" if head.to_ascii_lowercase().contains("range: bytes=2-") => {
            b"HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nConnection: close\r\n\r\ncde".to_vec()
        }
        _ => b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 1\r\nConnection: close\r\n\r\n!".to_vec(),
    });
    let dir = std::env::temp_dir().join(format!("ember-platform-append-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("x.incomplete");
    std::fs::write(&dest, b"ab").unwrap();
    let d2 = dest.clone();
    thread::spawn(move || {
        let hdr = vec![("Range".to_string(), "bytes=2-".to_string())];
        let st = http::download_append(&format!("{base}/f"), &hdr, &d2, None, &|_, _| {}, &CancelToken::new()).unwrap();
        assert_eq!(st, 206);
        assert_eq!(std::fs::read(&d2).unwrap(), b"abcde");
        let e = http::download_append(&format!("{base}/g"), &[], &d2, None, &|_, _| {}, &CancelToken::new()).unwrap_err();
        assert_eq!(e, HttpError::Status(416));
        assert_eq!(std::fs::read(&d2).unwrap(), b"abcde");
    })
    .join()
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
