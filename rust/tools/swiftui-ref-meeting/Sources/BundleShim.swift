import Foundation

/// SwiftPM's generated `Bundle.module` for the Meetings target. Points at an empty scratch folder so
/// the web editor never loads in the reference (offscreen renders cannot capture WKWebView; the
/// skeleton is what both sides draw while the editor is not ready).
extension Foundation.Bundle {
    static let module: Bundle = {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("ember-meeting-ref-empty-bundle")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return Bundle(path: dir.path) ?? .main
    }()
}
