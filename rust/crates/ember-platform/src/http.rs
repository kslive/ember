//! Blocking HTTP on `NSURLSession` — the same network stack as the Swift app (system proxies,
//! TLS, HTTP/2, `~/Library/Caches/<bundle id>` URL cache).
//!
//! Every call blocks the calling thread until the transfer ends; never call it on the main
//! thread (debug-asserted). Each call runs one task in its own `NSURLSession` (default or
//! ephemeral configuration) with a delegate that forwards events over a channel, so redirects,
//! streaming and download progress are observable, then invalidates the session.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use block2::DynBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{
    NSData, NSDictionary, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURL, NSURLRequest,
    NSURLResponse, NSURLSession, NSURLSessionConfiguration, NSURLSessionDataDelegate, NSURLSessionDataTask,
    NSURLSessionDelegate, NSURLSessionDownloadDelegate, NSURLSessionDownloadTask, NSURLSessionResponseDisposition,
    NSURLSessionTask, NSURLSessionTaskDelegate,
};

/// Redirect policy of a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Redirects {
    /// NSURLSession default: follow every redirect.
    #[default]
    Follow,
    /// Follow only redirects whose `Location` is relative (swift-transformers `RedirectDelegate`);
    /// an absolute `Location` ends the request with the 3xx response.
    RelativeOnly,
    /// Never follow; the 3xx response is returned.
    None,
}

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub url: String,
    /// `""` means `GET`.
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// `URLRequest.timeoutInterval` (default 60 s). With `ephemeral` it is also the session's
    /// `timeoutIntervalForRequest` and `timeoutIntervalForResource` (DeepSeekClient.swift:27-31).
    pub timeout: Option<Duration>,
    pub redirect: Redirects,
    /// `URLSessionConfiguration.ephemeral` instead of `.default` (no cache/cookies on disk).
    pub ephemeral: bool,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Request { url: url.into(), ..Default::default() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Final URL after redirects.
    pub url: String,
}

impl Response {
    /// Case-insensitive header lookup.
    pub fn header(&self, name: &str) -> Option<&str> {
        header_in(&self.headers, name)
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

fn header_in<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// Non-2xx status (only from APIs documented to fail on it).
    Status(u16),
    /// Cancelled through a [`CancelToken`].
    Cancelled,
    /// Transport error: `NSURLErrorDomain` code (e.g. -1009 offline, -1001 timeout) + description.
    Network { code: i64, message: String },
    /// Local file error (moving a download).
    Io(String),
    /// The URL string could not be parsed by `NSURL`.
    Url(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::Status(s) => write!(f, "HTTP {s}"),
            HttpError::Cancelled => write!(f, "cancelled"),
            HttpError::Network { code, message } => write!(f, "{message} ({code})"),
            HttpError::Io(m) => write!(f, "io: {m}"),
            HttpError::Url(u) => write!(f, "bad URL: {u}"),
        }
    }
}

impl std::error::Error for HttpError {}

/// Cooperative cancellation shared between the caller and the blocked transfer.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

// ---------------------------------------------------------------------------------------------
// Delegate

enum Event {
    Response { status: u16, headers: Vec<(String, String)>, url: String },
    Data(Vec<u8>),
    Progress { written: i64, expected: i64 },
    Downloaded(Result<PathBuf, String>),
    Complete(Option<(i64, String)>),
}

struct Ivars {
    tx: Sender<Event>,
    redirect: Redirects,
}

fn response_parts(resp: &NSURLResponse) -> (u16, Vec<(String, String)>, String) {
    let url = resp.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
    match resp.downcast_ref::<NSHTTPURLResponse>() {
        Some(http) => (http.statusCode() as u16, headers_of(&http.allHeaderFields()), url),
        None => (200, Vec::new(), url),
    }
}

fn headers_of(dict: &NSDictionary) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for key in dict.allKeys().iter() {
        let Some(k) = key.downcast_ref::<NSString>() else { continue };
        let Some(v) = dict.objectForKey(&key) else { continue };
        let v = match v.downcast_ref::<NSString>() {
            Some(s) => s.to_string(),
            None => continue,
        };
        out.push((k.to_string(), v));
    }
    out
}

/// Absolute = starts with `scheme:` (RFC 3986) or is network-path relative (`//host`).
fn is_absolute_location(loc: &str) -> bool {
    if loc.starts_with("//") {
        return true;
    }
    let Some(colon) = loc.find(':') else { return false };
    let scheme = &loc[..colon];
    let mut chars = scheme.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "EmberPlatformHttpDelegate"]
    #[ivars = Ivars]
    struct HttpDelegate;

    unsafe impl NSObjectProtocol for HttpDelegate {}

    unsafe impl NSURLSessionDelegate for HttpDelegate {}

    unsafe impl NSURLSessionTaskDelegate for HttpDelegate {
        #[unsafe(method(URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:))]
        unsafe fn will_redirect(
            &self,
            _session: &NSURLSession,
            _task: &NSURLSessionTask,
            response: &NSHTTPURLResponse,
            request: &NSURLRequest,
            completion: &DynBlock<dyn Fn(*mut NSURLRequest)>,
        ) {
            let follow = match self.ivars().redirect {
                Redirects::Follow => true,
                Redirects::None => false,
                Redirects::RelativeOnly => {
                    let headers = headers_of(&response.allHeaderFields());
                    match header_in(&headers, "Location") {
                        Some(loc) => !is_absolute_location(loc),
                        None => true,
                    }
                }
            };
            let ptr: *mut NSURLRequest = if follow { request as *const NSURLRequest as *mut _ } else { std::ptr::null_mut() };
            completion.call((ptr,));
        }

        #[unsafe(method(URLSession:task:didCompleteWithError:))]
        fn did_complete(&self, _session: &NSURLSession, task: &NSURLSessionTask, error: Option<&NSError>) {
            if let Some(resp) = task.response() {
                let (status, headers, url) = response_parts(&resp);
                let _ = self.ivars().tx.send(Event::Response { status, headers, url });
            }
            let err = error.map(|e| (e.code() as i64, e.localizedDescription().to_string()));
            let _ = self.ivars().tx.send(Event::Complete(err));
        }
    }

    unsafe impl NSURLSessionDataDelegate for HttpDelegate {
        #[unsafe(method(URLSession:dataTask:didReceiveResponse:completionHandler:))]
        unsafe fn did_receive_response(
            &self,
            _session: &NSURLSession,
            _task: &NSURLSessionDataTask,
            response: &NSURLResponse,
            completion: &DynBlock<dyn Fn(NSURLSessionResponseDisposition)>,
        ) {
            let (status, headers, url) = response_parts(response);
            let _ = self.ivars().tx.send(Event::Response { status, headers, url });
            completion.call((NSURLSessionResponseDisposition::Allow,));
        }

        #[unsafe(method(URLSession:dataTask:didReceiveData:))]
        fn did_receive_data(&self, _session: &NSURLSession, _task: &NSURLSessionDataTask, data: &NSData) {
            let _ = self.ivars().tx.send(Event::Data(data.to_vec()));
        }
    }

    unsafe impl NSURLSessionDownloadDelegate for HttpDelegate {
        #[unsafe(method(URLSession:downloadTask:didFinishDownloadingToURL:))]
        fn did_finish(&self, _session: &NSURLSession, _task: &NSURLSessionDownloadTask, location: &NSURL) {
            // The system deletes `location` when this method returns: move it now.
            let res = match location.path() {
                Some(p) => {
                    let src = PathBuf::from(p.to_string());
                    let dst = std::env::temp_dir().join(format!("ember-dl-{}", uuid::Uuid::new_v4().to_string().to_uppercase()));
                    std::fs::rename(&src, &dst)
                        .or_else(|_| std::fs::copy(&src, &dst).map(|_| ()))
                        .map(|_| dst)
                        .map_err(|e| e.to_string())
                }
                None => Err("download location has no path".to_owned()),
            };
            let _ = self.ivars().tx.send(Event::Downloaded(res));
        }

        #[unsafe(method(URLSession:downloadTask:didWriteData:totalBytesWritten:totalBytesExpectedToWrite:))]
        fn did_write(
            &self,
            _session: &NSURLSession,
            _task: &NSURLSessionDownloadTask,
            _bytes: i64,
            written: i64,
            expected: i64,
        ) {
            let _ = self.ivars().tx.send(Event::Progress { written, expected });
        }
    }
);

// SAFETY: the only state is a channel sender (Send + Sync) and a Copy enum.
unsafe impl Send for HttpDelegate {}
unsafe impl Sync for HttpDelegate {}

impl HttpDelegate {
    fn new(tx: Sender<Event>, redirect: Redirects) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { tx, redirect });
        unsafe { msg_send![super(this), init] }
    }
}

// ---------------------------------------------------------------------------------------------
// Task plumbing

const NSURL_ERROR_CANCELLED: i64 = -999;

/// One running task in its own session. Dropping it cancels the task and invalidates the session
/// (which releases the delegate).
struct Running {
    session: Retained<NSURLSession>,
    task: Retained<NSURLSessionTask>,
    rx: Receiver<Event>,
    done: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.done {
            self.task.cancel();
        }
        self.session.invalidateAndCancel();
    }
}

enum TaskKind {
    Data,
    Download,
}

fn build_request(req: &Request) -> Result<Retained<NSMutableURLRequest>, HttpError> {
    let url = NSURL::URLWithString(&NSString::from_str(&req.url)).ok_or_else(|| HttpError::Url(req.url.clone()))?;
    let r = NSMutableURLRequest::requestWithURL(&url);
    if !req.method.is_empty() {
        r.setHTTPMethod(&NSString::from_str(&req.method));
    }
    for (k, v) in &req.headers {
        r.setValue_forHTTPHeaderField(Some(&NSString::from_str(v)), &NSString::from_str(k));
    }
    if let Some(body) = &req.body {
        r.setHTTPBody(Some(&NSData::with_bytes(body)));
    }
    if let Some(t) = req.timeout {
        r.setTimeoutInterval(t.as_secs_f64());
    }
    Ok(r)
}

fn start(req: &Request, kind: TaskKind) -> Result<Running, HttpError> {
    debug_assert!(!crate::main_thread::is_main_thread(), "ember_platform::http must not block the main thread");
    let request = build_request(req)?;
    let config = if req.ephemeral {
        NSURLSessionConfiguration::ephemeralSessionConfiguration()
    } else {
        NSURLSessionConfiguration::defaultSessionConfiguration()
    };
    if req.ephemeral
        && let Some(t) = req.timeout
    {
        config.setTimeoutIntervalForRequest(t.as_secs_f64());
        config.setTimeoutIntervalForResource(t.as_secs_f64());
    }
    let (tx, rx) = channel();
    let delegate = HttpDelegate::new(tx, req.redirect);
    let proto: &ProtocolObject<dyn NSURLSessionDelegate> = ProtocolObject::from_ref(&*delegate);
    // SAFETY: nil delegate queue = a private serial operation queue; the delegate is Send + Sync.
    let session = unsafe { NSURLSession::sessionWithConfiguration_delegate_delegateQueue(&config, Some(proto), None) };
    let task: Retained<NSURLSessionTask> = match kind {
        TaskKind::Data => Retained::into_super(session.dataTaskWithRequest(&request)),
        TaskKind::Download => Retained::into_super(session.downloadTaskWithRequest(&request)),
    };
    task.resume();
    Ok(Running { session, task, rx, done: false })
}

impl Running {
    /// Next event, honoring `cancel`. `Err(Cancelled)` once the token fires.
    fn next(&mut self, cancel: Option<&CancelToken>) -> Result<Event, HttpError> {
        loop {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                self.task.cancel();
                return Err(HttpError::Cancelled);
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(ev) => {
                    if matches!(ev, Event::Complete(_)) {
                        self.done = true;
                    }
                    return Ok(ev);
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(HttpError::Network { code: -1, message: "session ended".into() });
                }
            }
        }
    }
}

fn complete_error(err: Option<(i64, String)>, cancel: Option<&CancelToken>) -> Result<(), HttpError> {
    match err {
        None => Ok(()),
        Some((code, _)) if code == NSURL_ERROR_CANCELLED && cancel.is_some_and(CancelToken::is_cancelled) => {
            Err(HttpError::Cancelled)
        }
        Some((code, message)) => Err(HttpError::Network { code, message }),
    }
}

// ---------------------------------------------------------------------------------------------
// Public API

/// `URLSession.data(for:)`: whole response, any status (callers check `status`).
pub fn send(req: Request) -> Result<Response, HttpError> {
    send_cancellable(req, &CancelToken::new())
}

/// [`send`] that can be aborted from another thread.
pub fn send_cancellable(req: Request, cancel: &CancelToken) -> Result<Response, HttpError> {
    let mut run = start(&req, TaskKind::Data)?;
    let mut resp = Response { url: req.url.clone(), ..Default::default() };
    loop {
        match run.next(Some(cancel))? {
            Event::Response { status, headers, url } => {
                resp.status = status;
                resp.headers = headers;
                resp.url = url;
            }
            Event::Data(d) => resp.body.extend_from_slice(&d),
            Event::Complete(err) => {
                complete_error(err, Some(cancel))?;
                return Ok(resp);
            }
            Event::Progress { .. } | Event::Downloaded(_) => {}
        }
    }
}

/// `URLSessionDownloadTask` to a temp file (`$TMPDIR/ember-dl-<UUID>`, owned by the caller).
/// `progress(totalBytesWritten, totalBytesExpectedToWrite)` is called per written chunk on the
/// calling thread; expected is `None` when unknown. Redirects are followed. Non-2xx →
/// `Err(Status)` (the temp file is removed).
pub fn download(
    url: &str,
    headers: &[(String, String)],
    progress: &(dyn Fn(u64, Option<u64>) + Sync),
    cancel: &CancelToken,
) -> Result<PathBuf, HttpError> {
    let (path, status) = download_any_status(url, headers, progress, cancel)?;
    if (200..300).contains(&status) {
        Ok(path)
    } else {
        let _ = std::fs::remove_file(&path);
        Err(HttpError::Status(status))
    }
}

/// [`download`] that returns the body file and status for every status.
pub fn download_any_status(
    url: &str,
    headers: &[(String, String)],
    progress: &(dyn Fn(u64, Option<u64>) + Sync),
    cancel: &CancelToken,
) -> Result<(PathBuf, u16), HttpError> {
    let req = Request { url: url.to_owned(), headers: headers.to_vec(), ..Default::default() };
    let mut run = start(&req, TaskKind::Download)?;
    let mut status = 0u16;
    let mut file: Option<Result<PathBuf, String>> = None;
    let result = loop {
        let ev = match run.next(Some(cancel)) {
            Ok(ev) => ev,
            Err(e) => break Err(e),
        };
        match ev {
            Event::Progress { written, expected } => {
                progress(written.max(0) as u64, (expected > 0).then_some(expected as u64));
            }
            Event::Response { status: s, .. } => status = s,
            Event::Downloaded(r) => file = Some(r),
            Event::Data(_) => {}
            Event::Complete(err) => {
                if let Err(e) = complete_error(err, Some(cancel)) {
                    break Err(e);
                }
                break match file.take() {
                    Some(Ok(p)) => Ok((p, status)),
                    Some(Err(m)) => Err(HttpError::Io(m)),
                    None => Err(HttpError::Io("no file downloaded".into())),
                };
            }
        }
    };
    if result.is_err()
        && let Some(Ok(p)) = file
    {
        let _ = std::fs::remove_file(p);
    }
    result
}

/// Resumable download (swift-transformers `Downloader` parity): streams the body of `url` and
/// appends every chunk to `dest` (created if missing) as it arrives. Non-2xx → `Err(Status)`
/// before anything is written. Bytes already written stay in place on error/cancel.
/// `progress(bytes received in this request, Content-Length of this response)`.
/// `timeout` = `URLRequest.timeoutInterval`. Returns the HTTP status (200 / 206).
pub fn download_append(
    url: &str,
    headers: &[(String, String)],
    dest: &std::path::Path,
    timeout: Option<Duration>,
    progress: &(dyn Fn(u64, Option<u64>) + Sync),
    cancel: &CancelToken,
) -> Result<u16, HttpError> {
    use std::io::Write;
    let req = Request { url: url.to_owned(), headers: headers.to_vec(), timeout, ..Default::default() };
    let mut run = start(&req, TaskKind::Data)?;
    let mut file: Option<std::fs::File> = None;
    let mut status = 0u16;
    let mut expected: Option<u64> = None;
    let mut received = 0u64;
    loop {
        match run.next(Some(cancel))? {
            Event::Response { status: s, headers, .. } => {
                if status != 0 {
                    continue;
                }
                status = s;
                if !(200..300).contains(&s) {
                    return Err(HttpError::Status(s));
                }
                expected = header_in(&headers, "Content-Length").and_then(|v| v.trim().parse().ok());
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dest)
                    .map_err(|e| HttpError::Io(e.to_string()))?;
                file = Some(f);
            }
            Event::Data(d) => {
                if let Some(f) = file.as_mut() {
                    f.write_all(&d).map_err(|e| HttpError::Io(e.to_string()))?;
                    received += d.len() as u64;
                    progress(received, expected);
                }
            }
            Event::Complete(err) => {
                complete_error(err, Some(cancel))?;
                if let Some(f) = file.as_mut() {
                    f.flush().map_err(|e| HttpError::Io(e.to_string()))?;
                }
                return Ok(status);
            }
            Event::Progress { .. } | Event::Downloaded(_) => {}
        }
    }
}

/// Streaming response read line by line (`URLSession.bytes(for:)` + `.lines`).
/// Lines follow Foundation's `AsyncLineSequence`: split on LF, CR, CRLF, VT, FF, NEL, LS, PS;
/// empty lines are skipped; the trailing partial line is yielded at EOF. Dropping the stream
/// cancels the request.
pub struct LineStream {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    run: Running,
    cancel: CancelToken,
    buf: Vec<u8>,
    pending: std::collections::VecDeque<u8>,
    finished: bool,
}

/// Starts `req` and returns once the response head arrived.
pub fn stream_lines(req: Request, cancel: &CancelToken) -> Result<LineStream, HttpError> {
    let mut run = start(&req, TaskKind::Data)?;
    let mut pending = std::collections::VecDeque::new();
    loop {
        match run.next(Some(cancel))? {
            Event::Response { status, headers, .. } => {
                return Ok(LineStream {
                    status,
                    headers,
                    run,
                    cancel: cancel.clone(),
                    buf: Vec::new(),
                    pending,
                    finished: false,
                });
            }
            Event::Data(d) => pending.extend(d),
            Event::Complete(err) => {
                complete_error(err, Some(cancel))?;
                return Err(HttpError::Network { code: -1, message: "no response".into() });
            }
            Event::Progress { .. } | Event::Downloaded(_) => {}
        }
    }
}

impl LineStream {
    pub fn header(&self, name: &str) -> Option<&str> {
        header_in(&self.headers, name)
    }

    fn next_byte(&mut self) -> Result<Option<u8>, HttpError> {
        loop {
            if let Some(b) = self.pending.pop_front() {
                return Ok(Some(b));
            }
            if self.finished {
                return Ok(None);
            }
            match self.run.next(Some(&self.cancel))? {
                Event::Data(d) => self.pending.extend(d),
                Event::Complete(err) => {
                    self.finished = true;
                    complete_error(err, Some(&self.cancel))?;
                }
                _ => {}
            }
        }
    }

    fn peek_byte(&mut self) -> Result<Option<u8>, HttpError> {
        let b = self.next_byte()?;
        if let Some(b) = b {
            self.pending.push_front(b);
        }
        Ok(b)
    }

    fn take_line(&mut self) -> Option<String> {
        if self.buf.is_empty() {
            return None;
        }
        let s = String::from_utf8_lossy(&self.buf).into_owned();
        self.buf.clear();
        Some(s)
    }

    fn next_line(&mut self) -> Result<Option<String>, HttpError> {
        const CR: u8 = 0x0D;
        const LF: u8 = 0x0A;
        loop {
            let Some(b) = self.next_byte()? else { return Ok(self.take_line()) };
            match b {
                CR => {
                    let line = self.take_line();
                    if self.peek_byte()? == Some(LF) {
                        self.next_byte()?;
                    }
                    if line.is_some() {
                        return Ok(line);
                    }
                }
                0x0A..=0x0C => {
                    if let Some(line) = self.take_line() {
                        return Ok(Some(line));
                    }
                }
                // NEL U+0085 = C2 85
                0xC2 => {
                    if self.peek_byte()? == Some(0x85) {
                        self.next_byte()?;
                        if let Some(line) = self.take_line() {
                            return Ok(Some(line));
                        }
                    } else {
                        self.buf.push(b);
                    }
                }
                // LS U+2028 = E2 80 A8, PS U+2029 = E2 80 A9
                0xE2 => {
                    let b1 = self.peek_byte()?;
                    if b1 == Some(0x80) {
                        self.next_byte()?;
                        let b2 = self.peek_byte()?;
                        if matches!(b2, Some(0xA8 | 0xA9)) {
                            self.next_byte()?;
                            if let Some(line) = self.take_line() {
                                return Ok(Some(line));
                            }
                        } else {
                            self.buf.extend_from_slice(&[0xE2, 0x80]);
                        }
                    } else {
                        self.buf.push(b);
                    }
                }
                _ => self.buf.push(b),
            }
        }
    }
}

impl Iterator for LineStream {
    type Item = Result<String, HttpError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.next_line() {
            Ok(Some(l)) => Some(Ok(l)),
            Ok(None) => None,
            Err(e) => {
                self.finished = true;
                self.pending.clear();
                Some(Err(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_locations() {
        assert!(is_absolute_location("https://cdn.example.com/x"));
        assert!(is_absolute_location("//cdn.example.com/x"));
        assert!(!is_absolute_location("/api/resolve-cache/x"));
        assert!(!is_absolute_location("x?a=b:c"));
    }

    #[test]
    fn bad_url_is_error() {
        let e = std::thread::spawn(|| send(Request::get("ht tp://\u{0}"))).join().unwrap();
        assert!(matches!(e, Err(HttpError::Url(_)) | Err(HttpError::Network { .. })));
    }
}
