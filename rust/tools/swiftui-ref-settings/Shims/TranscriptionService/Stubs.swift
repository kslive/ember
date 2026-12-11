// Stub of native/Modules/Services/Transcription (surface used by Settings/Onboarding).
import Combine
import Core

@MainActor
public final class TranscriptionService: ObservableObject {
    @Published public var states: [String: ModelDownloadState] = [:]
    public init() {}
    public func startDownload(_ variant: String) {}
    public func cancelDownload(_ variant: String) {}
    public func cancelAllDownloads() {}
    public func delete(_ variant: String) {}
}
