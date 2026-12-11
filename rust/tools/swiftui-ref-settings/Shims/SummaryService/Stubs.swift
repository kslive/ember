// Stub of native/Modules/Services/Summary (only the surface SettingsView/OnboardingView use).
// Fixture state is assigned by the case before rendering.
import Combine
import Core
import Foundation

@MainActor
public final class SummaryService: ObservableObject {
    @Published public var states: [String: ModelDownloadState] = [:]
    public init() {}
    public func startDownload(id: String, repoId: String) {}
    public func cancelDownload(id: String, repoId: String) {}
    public func cancelAllDownloads() {}
    public func delete(id: String, repoId: String) {}
}

public enum DeepSeekClient {
    /// Fixture model list (nil = the request fails).
    nonisolated(unsafe) public static var fixtureModels: [String]? = nil
    public static func listModels(key: String) async throws -> [String] {
        guard let m = fixtureModels else { throw URLError(.userAuthenticationRequired) }
        return m
    }
}
