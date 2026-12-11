//! TinyASR — a separately downloaded command-line recognizer; audio and timecoded JSON are
//! exchanged with it through a local process (`TinyASR.swift`).

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use ember_core::TranscriptSegment;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::audio_file::{FILE_WRITE_UNKNOWN, WavError, write_wav_pcm16};
use crate::segment::{new_segment, uuid_string};
use crate::tinyasr_live::{TinyASRLiveStream, TinyASRLiveUpdate};

/// One downloadable TinyASR file (`TinyASR.Asset`).
#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub url: String,
    pub name: String,
    pub sha256: String,
    pub installed_bytes: Option<u64>,
    pub installed_sha256: Option<String>,
    pub unpack: bool,
    pub executable: bool,
}

const UPSTREAM: &str = "https://raw.githubusercontent.com/dkaraush/tinyasr/5ee3fa3c24119d34ef9789da3b27111e1c1d40c8/models";
const RELEASE: &str = "https://github.com/kslive/ember/releases/download/v1.7.1";
pub const EXECUTABLE_NAME: &str = "ember-tinyasr-macos-arm64";
pub const MODEL_NAME: &str = "en-ru-uk.tzf";
pub const VAD_NAME: &str = "silero_vad.onnx";

/// `TinyASR.assets` in download order (`TinyASR.swift:25-37`).
pub fn assets() -> Vec<Asset> {
    vec![
        Asset {
            url: format!("{RELEASE}/{EXECUTABLE_NAME}"),
            name: EXECUTABLE_NAME.into(),
            sha256: "0f5513a9956ffb990626f98aec442d690c1a0f965a8a6fa8c874ca831bf5ca4b".into(),
            installed_bytes: Some(1_957_440),
            installed_sha256: None,
            unpack: false,
            executable: true,
        },
        Asset {
            url: format!("{UPSTREAM}/{MODEL_NAME}.gz"),
            name: MODEL_NAME.into(),
            sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53".into(),
            installed_bytes: Some(38_257_705),
            installed_sha256: Some("78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69".into()),
            unpack: true,
            executable: false,
        },
        Asset {
            url: format!("{UPSTREAM}/{VAD_NAME}.gz"),
            name: VAD_NAME.into(),
            sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13".into(),
            installed_bytes: Some(2_204_103),
            installed_sha256: Some("f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31".into()),
            unpack: true,
            executable: false,
        },
    ]
}

/// Why TinyASR cannot be downloaded or loaded on an Intel Mac (the helper is arm64-only; see
/// `TranscriptionCatalog::is_available`), in the UI language.
pub fn needs_apple_silicon_message() -> String {
    ember_core::LocalizedStrings::current("speech.tinyasr.needsAppleSilicon")
}

/// `FileManager.isExecutableFile(atPath:)` (`access(X_OK)`).
fn is_executable_file(path: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return false };
    // SAFETY: valid NUL-terminated path.
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

/// Every asset present with its exact installed size; the executable must be executable.
pub fn installed(dir: &Path) -> bool {
    assets().iter().all(|asset| {
        let url = dir.join(&asset.name);
        matches_installed_size(asset, &url) && (!asset.executable || is_executable_file(&url))
    })
}

/// The unpacked weights are cached with their exact sizes (binary may be outdated).
pub fn has_cached_weights(dir: &Path) -> bool {
    assets().iter().filter(|a| a.unpack).all(|a| matches_installed_size(a, &dir.join(&a.name)))
}

/// `isRegularFileKey` + `fileSizeKey` (resource values describe the item itself, not a link target).
fn matches_installed_size(asset: &Asset, url: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(url) else { return false };
    if !meta.file_type().is_file() || meta.len() == 0 {
        return false;
    }
    asset.installed_bytes.is_none_or(|b| b == meta.len())
}

fn sha256_of(file: &Path) -> std::io::Result<String> {
    let mut f = fs::File::open(file)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Error of TinyASR file operations, carrying Swift's `localizedDescription`.
#[derive(Debug, Clone, PartialEq)]
pub enum TinyASRError {
    /// `CancellationError` (task cancelled / aborted mid-write).
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for TinyASRError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TinyASRError::Cancelled => f.write_str("The operation couldn’t be completed. (Swift.CancellationError error 1.)"),
            TinyASRError::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for TinyASRError {}

impl From<std::io::Error> for TinyASRError {
    fn from(e: std::io::Error) -> Self {
        TinyASRError::Failed(e.to_string())
    }
}

/// `URLError(.cannotDecodeContentData).localizedDescription`.
pub(crate) const CANNOT_DECODE_CONTENT_DATA: &str = "The operation couldn’t be completed. (NSURLErrorDomain error -1016.)";
/// `DecodingError.localizedDescription`.
const DATA_CORRUPTED: &str = "The data couldn’t be read because it isn’t in the correct format.";

/// Keeps verified weights when an update only upgrades the command-line engine.
pub fn reuse_verified(asset: &Asset, cache: &Path, stage: &Path) -> Result<bool, TinyASRError> {
    let old = cache.join(&asset.name);
    let Some(hash) = &asset.installed_sha256 else { return Ok(false) };
    if !matches_installed_size(asset, &old) || sha256_of(&old).ok().as_ref() != Some(hash) {
        return Ok(false);
    }
    let dest = stage.join(&asset.name);
    if dest.exists() {
        // FileManager.copyItem fails when the destination exists.
        return Err(TinyASRError::Failed(format!("“{}” couldn’t be copied because an item with the same name already exists.", asset.name)));
    }
    fs::copy(&old, &dest)?;
    Ok(true)
}

/// Verifies the download's sha256, then gunzips (`/usr/bin/gzip -dc --`) or copies it into `dir`;
/// executables get 0755 (`TinyASR.swift:73-96`).
pub fn prepare(asset: &Asset, file: &Path, dir: &Path) -> Result<(), TinyASRError> {
    if sha256_of(file)? != asset.sha256 {
        return Err(TinyASRError::Failed(CANNOT_DECODE_CONTENT_DATA.into()));
    }
    let dest = dir.join(&asset.name);
    if asset.unpack {
        let output = fs::File::create(&dest).map_err(|_| TinyASRError::Failed(FILE_WRITE_UNKNOWN.into()))?;
        let status = Command::new("/usr/bin/gzip")
            .arg("-dc")
            .arg("--")
            .arg(file)
            .stdout(Stdio::from(output))
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(TinyASRError::Failed(CANNOT_DECODE_CONTENT_DATA.into()));
        }
    } else {
        if dest.exists() {
            return Err(TinyASRError::Failed(format!("“{}” couldn’t be copied because an item with the same name already exists.", asset.name)));
        }
        fs::copy(file, &dest)?;
    }
    if asset.executable {
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Word {
    text: String,
    start: f64,
    end: f64,
    join: Option<bool>,
}

#[derive(Deserialize)]
struct StreamEvent {
    #[serde(rename = "type")]
    kind: String,
    words: Option<Vec<Word>>,
    open: Option<Vec<Word>>,
    tail: Option<Vec<Word>>,
}

fn segment(words: &[Word], meeting_id: &str, duration: f64, provisional: bool) -> Option<TranscriptSegment> {
    let (first, last) = (words.first()?, words.last()?);
    let start = first.start.max(0.0).min(duration);
    let end = last.end.max(start).min(duration);
    let mut text = first.text.clone();
    for w in &words[1..] {
        if w.join != Some(true) {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
    let text = text.trim_matches(crate::filters::is_ws);
    if text.is_empty() || !(provisional || end > start) {
        return None;
    }
    Some(new_segment(meeting_id, text, start, end))
}

/// File-mode output: one JSON word array per non-empty line (`TinyASR.swift:124-130`).
pub fn segments(output: &[u8], meeting_id: &str, duration: f64) -> Result<Vec<TranscriptSegment>, TinyASRError> {
    let mut out = Vec::new();
    for line in output.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let words: Vec<Word> = serde_json::from_slice(line).map_err(|_| TinyASRError::Failed(DATA_CORRUPTED.into()))?;
        if let Some(s) = segment(&words, meeting_id, duration, false) {
            out.push(s);
        }
    }
    Ok(out)
}

/// Stream-mode reply: JSON array of events (`TinyASR.swift:132-146`).
pub fn live_updates(output: &[u8], meeting_id: &str, duration: f64) -> Result<Vec<TinyASRLiveUpdate>, TinyASRError> {
    let events: Vec<StreamEvent> = serde_json::from_slice(output).map_err(|_| TinyASRError::Failed(DATA_CORRUPTED.into()))?;
    Ok(events
        .into_iter()
        .filter_map(|event| match event.kind.as_str() {
            "commit" => {
                let text = segment(event.words.as_deref().unwrap_or(&[]), meeting_id, duration, false)?;
                Some(TinyASRLiveUpdate { committed: vec![text], partial: None })
            }
            "partial" => {
                let mut words = event.open.unwrap_or_default();
                words.extend(event.tail.unwrap_or_default());
                Some(TinyASRLiveUpdate { committed: vec![], partial: segment(&words, meeting_id, duration, true) })
            }
            _ => None,
        })
        .collect())
}

fn supported_language(language: Option<&str>) -> Option<&str> {
    language.filter(|l| ["en", "ru", "uk"].contains(l))
}

/// `--model <dir>/en-ru-uk.tzf --vad <dir>/silero_vad.onnx --language <en|ru|uk|auto> --beam N`.
pub fn model_arguments(dir: &Path, language: Option<&str>, beam: i32) -> Vec<String> {
    vec![
        "--model".into(),
        dir.join(MODEL_NAME).to_string_lossy().into_owned(),
        "--vad".into(),
        dir.join(VAD_NAME).to_string_lossy().into_owned(),
        "--language".into(),
        supported_language(language).unwrap_or("auto").into(),
        "--beam".into(),
        beam.to_string(),
    ]
}

/// Starts a live stream session (`TinyASR.swift:148-153`): beam 1 + `--stream --start-language`.
pub fn live_stream(dir: &Path, meeting_id: &str, language: Option<&str>, start_language: &str) -> Result<TinyASRLiveStream, TinyASRError> {
    let mut args = model_arguments(dir, language, 1);
    args.extend(["--stream".into(), "--start-language".into(), supported_language(Some(start_language)).unwrap_or("en").into()]);
    TinyASRLiveStream::new(&dir.join(EXECUTABLE_NAME), &args, meeting_id)
}

/// File-mode transcription (`TinyASR.swift:165-222`). `stopped` = task cancelled || abort.
pub fn transcribe(
    samples: &[f32],
    meeting_id: &str,
    language: Option<&str>,
    dir: &Path,
    beam: i32,
    stopped: &dyn Fn() -> bool,
) -> Result<Vec<TranscriptSegment>, TinyASRError> {
    if samples.is_empty() || stopped() {
        return Ok(Vec::new());
    }
    let temp = std::env::temp_dir().join(format!("ember-tinyasr-{}", uuid_string()));
    fs::DirBuilder::new().mode(0o700).create(&temp)?;
    let _cleanup = RemoveOnDrop(temp.clone());
    let audio = temp.join("audio.wav");
    write_wav_pcm16(samples, &audio, stopped).map_err(|e| match e {
        WavError::Cancelled => TinyASRError::Cancelled,
        WavError::Failed(m) => TinyASRError::Failed(m),
    })?;
    if stopped() {
        return Ok(Vec::new());
    }
    let json = temp.join("words.jsonl");
    let output = fs::File::create(&json).map_err(|_| TinyASRError::Failed(FILE_WRITE_UNKNOWN.into()))?;
    let mut process = Command::new(dir.join(EXECUTABLE_NAME))
        .args(model_arguments(dir, language, beam))
        .arg("--input")
        .arg(&audio)
        .stdout(Stdio::from(output))
        .stderr(Stdio::null())
        .spawn()?;
    let status = loop {
        if let Some(status) = process.try_wait()? {
            break Some(status);
        }
        if stopped() {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if stopped() {
        if status.is_none() {
            // Process.terminate() = SIGTERM.
            // SAFETY: signalling our own child.
            unsafe { libc::kill(process.id() as libc::pid_t, libc::SIGTERM) };
        }
        let _ = process.wait();
        return Ok(Vec::new());
    }
    let status = status.expect("loop only exits unstopped with a status");
    let code = termination_status(status);
    if code != 0 {
        return Err(TinyASRError::Failed(format!("TinyASR exited with code {code}")));
    }
    segments(&fs::read(&json)?, meeting_id, samples.len() as f64 / 16000.0)
}

/// `Process.terminationStatus`: exit code, or the signal number for an uncaught signal.
fn termination_status(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status.code().or_else(|| status.signal()).unwrap_or(0)
}

use std::os::unix::fs::DirBuilderExt;

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    //! Port of `TranscriptionLogicTests` TinyASR cases.
    use super::*;

    #[test]
    fn preserves_utterances_and_word_timing() {
        let json = "[{\"text\":\"Привет\",\"start\":-0.1,\"end\":0.1},{\"text\":\",\",\"start\":0.1,\"end\":0.1,\"join\":true},{\"text\":\"мир!\",\"start\":0.2,\"end\":0.5}]\n[]\n[{\"text\":\"Далі.\",\"start\":1.0,\"end\":2.1}]";
        let segs = segments(json.as_bytes(), "meeting", 2.0).unwrap();
        assert_eq!(segs.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["Привет, мир!", "Далі."]);
        assert_eq!(segs.iter().map(|s| s.meeting_id.as_str()).collect::<Vec<_>>(), ["meeting", "meeting"]);
        assert_eq!(segs.iter().map(|s| s.start_seconds).collect::<Vec<_>>(), [0.0, 1.0]);
        assert_eq!(segs.iter().map(|s| s.end_seconds).collect::<Vec<_>>(), [0.5, 2.0]);
    }

    #[test]
    fn stream_updates_partial_before_commit() {
        let json = r#"[{"type":"partial","open":[{"text":"Добрый","start":0.1,"end":0.2}],"tail":[{"text":"день","start":0.2,"end":0.4}]},
 {"type":"commit","words":[{"text":"Добрый","start":0.1,"end":0.2},{"text":"день.","start":0.2,"end":0.4}]},
 {"type":"partial","open":[],"tail":[]}]"#;
        let events = live_updates(json.as_bytes(), "meeting", 0.6).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].partial.as_ref().map(|p| p.text.as_str()), Some("Добрый день"));
        assert!(events[0].committed.is_empty());
        assert_eq!(events[1].committed.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["Добрый день."]);
        assert!(events[1].partial.is_none());
        assert!(events[2].partial.is_none());
    }

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(uuid_string());
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn update_reuses_only_verified_cached_weights() {
        let temp = temp_dir();
        let _cleanup = RemoveOnDrop(temp.clone());
        let cache = temp.join("cache");
        let stage = temp.join("stage");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir(&stage).unwrap();
        let asset = Asset {
            url: "file:///unused".into(),
            name: "test.tzf".into(),
            sha256: String::new(),
            installed_bytes: Some(3),
            installed_sha256: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()),
            unpack: true,
            executable: false,
        };
        let source = cache.join(&asset.name);
        fs::write(&source, b"bad").unwrap();
        assert!(!reuse_verified(&asset, &cache, &stage).unwrap());
        fs::write(&source, b"abc").unwrap();
        assert!(reuse_verified(&asset, &cache, &stage).unwrap());
        assert_eq!(fs::read(stage.join(&asset.name)).unwrap(), b"abc");
    }

    #[test]
    fn download_rejects_mismatched_checksum() {
        let temp = temp_dir();
        let _cleanup = RemoveOnDrop(temp.clone());
        let downloaded = temp.join("download");
        fs::write(&downloaded, b"invalid").unwrap();
        let asset = assets().into_iter().next().unwrap();
        assert!(prepare(&asset, &downloaded, &temp).is_err());
        assert!(!temp.join(&asset.name).exists());
        assert!(!installed(&temp));
    }

    #[test]
    fn model_arguments_language_fallbacks() {
        let dir = Path::new("/m");
        assert_eq!(
            model_arguments(dir, None, 4),
            ["--model", "/m/en-ru-uk.tzf", "--vad", "/m/silero_vad.onnx", "--language", "auto", "--beam", "4"]
        );
        assert_eq!(model_arguments(dir, Some("de"), 1)[5], "auto");
        assert_eq!(model_arguments(dir, Some("uk"), 1)[5], "uk");
    }
}
