//! `WhisperError` (WhisperKit Utilities/WhisperError.swift) and the swift-transformers Hub errors
//! (`Hub.HubClientError`, Hub.swift:13-52; `HubApi.EnvironmentError`, HubApi.swift:237-255).

use std::fmt;

/// Mirrors `WhisperError`. `Display` == Swift `localizedDescription` (the associated message).
#[derive(Debug, Clone, PartialEq)]
pub enum WhisperError {
    TokenizerUnavailable(String),
    ModelsUnavailable(String),
    PrefillFailed(String),
    AudioProcessingFailed(String),
    DecodingLogitsFailed(String),
    SegmentingFailed(String),
    LoadAudioFailed(String),
    PrepareDecoderInputsFailed(String),
    TranscriptionFailed(String),
    DecodingFailed(String),
    InitializationError(String),
    /// A Hub (swift-transformers) error that escaped unwrapped (tokenizer download path).
    Hub(HubError),
    /// An `NSError` from CoreML/AVFoundation; the string is its `localizedDescription`.
    Native(String),
    /// The download was cancelled (Swift `CancellationError` / `URLError(.cancelled)`).
    Cancelled,
}

impl fmt::Display for WhisperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WhisperError::TokenizerUnavailable(m)
            | WhisperError::ModelsUnavailable(m)
            | WhisperError::PrefillFailed(m)
            | WhisperError::AudioProcessingFailed(m)
            | WhisperError::DecodingLogitsFailed(m)
            | WhisperError::SegmentingFailed(m)
            | WhisperError::LoadAudioFailed(m)
            | WhisperError::PrepareDecoderInputsFailed(m)
            | WhisperError::TranscriptionFailed(m)
            | WhisperError::DecodingFailed(m)
            | WhisperError::InitializationError(m)
            | WhisperError::Native(m) => f.write_str(m),
            WhisperError::Hub(e) => write!(f, "{e}"),
            // URLError(.cancelled).localizedDescription
            WhisperError::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for WhisperError {}

impl From<HubError> for WhisperError {
    fn from(e: HubError) -> Self {
        match e {
            HubError::Cancelled => WhisperError::Cancelled,
            e => WhisperError::Hub(e),
        }
    }
}

/// `Hub.HubClientError` + `HubApi.EnvironmentError` + the Downloader's `DownloadError`.
#[derive(Debug, Clone, PartialEq)]
pub enum HubError {
    AuthorizationRequired,
    HttpStatusCode(i64),
    Parse,
    UnexpectedError,
    DownloadError(String),
    FileNotFound(String),
    ConfigurationMissing(String),
    ParseError(String),
    InvalidMetadataError(String),
    OfflineModeError(String),
    FileIntegrityError(String),
    FileWriteError(String),
    /// A transport error (Swift `URLError`): NSURLError code + localizedDescription.
    Network {
        code: i64,
        message: String,
    },
    /// A filesystem error (Swift `CocoaError`): its description.
    FileSystem(String),
    Cancelled,
}

impl HubError {
    /// Swift `"\(error)"` (`String(describing:)`) of the enum value, used by WhisperKit in
    /// `"Model not found. …\nError: \(error)"` (WhisperKit.swift:340-345).
    /// [INFERENCE] Swift prints the case name with its payload; URLError/CocoaError print their full
    /// `Error Domain=… Code=…` description, approximated here with domain, code and message.
    pub fn swift_description(&self) -> String {
        match self {
            HubError::AuthorizationRequired => "authorizationRequired".into(),
            HubError::HttpStatusCode(c) => format!("httpStatusCode({c})"),
            HubError::Parse => "parse".into(),
            HubError::UnexpectedError => "unexpectedError".into(),
            HubError::DownloadError(m) => format!("downloadError({m:?})"),
            HubError::FileNotFound(m) => format!("fileNotFound({m:?})"),
            HubError::ConfigurationMissing(m) => format!("configurationMissing({m:?})"),
            HubError::ParseError(m) => format!("parseError({m:?})"),
            HubError::InvalidMetadataError(m) => format!("invalidMetadataError({m:?})"),
            HubError::OfflineModeError(m) => format!("offlineModeError({m:?})"),
            HubError::FileIntegrityError(m) => format!("fileIntegrityError({m:?})"),
            HubError::FileWriteError(m) => format!("fileWriteError({m:?})"),
            HubError::Network { code, message } => {
                format!("Error Domain=NSURLErrorDomain Code={code} \"{message}\"")
            }
            HubError::FileSystem(m) => m.clone(),
            HubError::Cancelled => "Error Domain=NSURLErrorDomain Code=-999 \"cancelled\"".into(),
        }
    }
}

impl fmt::Display for HubError {
    /// `errorDescription` (localizedDescription).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HubError::AuthorizationRequired => {
                f.write_str("Authentication required. Please provide a valid Hugging Face token.")
            }
            HubError::HttpStatusCode(c) => write!(f, "HTTP error with status code: {c}"),
            HubError::Parse => f.write_str("Failed to parse server response."),
            HubError::UnexpectedError => f.write_str("An unexpected error occurred."),
            HubError::DownloadError(m) => write!(f, "Download failed: {m}"),
            HubError::FileNotFound(m) => write!(f, "File not found: {m}"),
            HubError::ConfigurationMissing(m) => {
                write!(f, "Required configuration file missing: {m}")
            }
            HubError::ParseError(m) => write!(f, "Parse error: {m}"),
            HubError::InvalidMetadataError(m) => write!(f, "Invalid metadata: {m}"),
            HubError::OfflineModeError(m) => write!(f, "Offline mode error: {m}"),
            HubError::FileIntegrityError(m) => write!(f, "File integrity check failed: {m}"),
            HubError::FileWriteError(m) => write!(f, "Failed to write file: {m}"),
            HubError::Network { message, .. } => f.write_str(message),
            HubError::FileSystem(m) => f.write_str(m),
            HubError::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for HubError {}
