import AVFAudio
import Core
import CryptoKit
import Foundation

/// TinyASR is a separately downloaded command-line recognizer. Ember exchanges
/// standard WAV files and timecoded JSON with it through a local process.
enum TinyASR {
    struct Asset: Sendable {
        let url: URL
        let name: String
        let sha256: String
        var installedBytes: Int?
        var unpack = false
        var executable = false
    }

    private static let upstream = "https://raw.githubusercontent.com/dkaraush/tinyasr/5ee3fa3c24119d34ef9789da3b27111e1c1d40c8/models"
    private static let release = "https://github.com/kslive/ember/releases/download/v1.7.0"
    private static let executableName = "ember-tinyasr-macos-arm64"
    private static let modelName = "en-ru-uk.tzf"
    private static let vadName = "silero_vad.onnx"

    static let assets: [Asset] = [
        Asset(url: URL(string: "\(release)/\(executableName)")!, name: executableName,
              sha256: "f7684f6fd5e69b4c14c2ff41d500736f635fb0d2eb3ce3750ca0306ecd999519",
              installedBytes: 1_943_760, executable: true),
        Asset(url: URL(string: "\(upstream)/\(modelName).gz")!, name: modelName,
              sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
              installedBytes: 38_257_705, unpack: true),
        Asset(url: URL(string: "\(upstream)/\(vadName).gz")!, name: vadName,
              sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
              installedBytes: 2_204_103, unpack: true)
    ]

    static func installed(in dir: URL) -> Bool {
        let fm = FileManager.default
        return assets.allSatisfy { asset in
            let url = dir.appendingPathComponent(asset.name)
            guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
                  values.isRegularFile == true, let size = values.fileSize, size > 0,
                  asset.installedBytes == nil || asset.installedBytes == size else { return false }
            return !asset.executable || fm.isExecutableFile(atPath: url.path)
        }
    }

    static func prepare(_ asset: Asset, file: URL, in dir: URL) throws {
        let bytes = try Data(contentsOf: file, options: .mappedIfSafe)
        let hash = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
        guard hash == asset.sha256 else { throw URLError(.cannotDecodeContentData) }
        let dest = dir.appendingPathComponent(asset.name)
        if asset.unpack {
            guard FileManager.default.createFile(atPath: dest.path, contents: nil) else {
                throw CocoaError(.fileWriteUnknown)
            }
            let output = try FileHandle(forWritingTo: dest)
            defer { try? output.close() }
            let gzip = Process()
            gzip.executableURL = URL(fileURLWithPath: "/usr/bin/gzip")
            gzip.arguments = ["-dc", "--", file.path]
            gzip.standardOutput = output
            gzip.standardError = FileHandle.nullDevice
            try gzip.run()
            gzip.waitUntilExit()
            guard gzip.terminationStatus == 0 else { throw URLError(.cannotDecodeContentData) }
        } else {
            try FileManager.default.copyItem(at: file, to: dest)
        }
        if asset.executable {
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: dest.path)
        }
    }

    private struct Word: Decodable {
        let text: String
        let start: Double
        let end: Double
        let join: Bool?
    }

    static func segments(from output: Data, meetingId: String, duration: Double) throws -> [TranscriptSegment] {
        let decoder = JSONDecoder()
        return try output.split(separator: 0x0A).compactMap { line in
            let words = try decoder.decode([Word].self, from: Data(line))
            guard let first = words.first, let last = words.last else { return nil }
            let start = min(max(first.start, 0), duration)
            let end = min(max(last.end, start), duration)
            let text = words.dropFirst().reduce(first.text) { text, word in
                text + (word.join == true ? "" : " ") + word.text
            }.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty, end > start else { return nil }
            return TranscriptSegment(meetingId: meetingId, text: text, startSeconds: start, endSeconds: end)
        }
    }

    static func transcribe(samples: [Float], meetingId: String, language: String?, dir: URL, beam: Int,
                           shouldAbort: @escaping @Sendable () -> Bool) async throws -> [TranscriptSegment] {
        let cancellation = Cancellation()
        return try await withTaskCancellationHandler {
            try await Task.detached(priority: .userInitiated) {
                let stopped = { cancellation.isCancelled || shouldAbort() }
                return try run(samples: samples, meetingId: meetingId, language: language, dir: dir,
                               beam: beam, stopped: stopped)
            }.value
        } onCancel: {
            cancellation.cancel()
        }
    }

    private final class Cancellation: @unchecked Sendable {
        private let lock = NSLock()
        private var value = false
        var isCancelled: Bool { lock.withLock { value } }
        func cancel() { lock.withLock { value = true } }
    }

    private static func run(samples: [Float], meetingId: String, language: String?, dir: URL, beam: Int,
                            stopped: () -> Bool) throws -> [TranscriptSegment] {
        guard !samples.isEmpty, !stopped() else { return [] }
        let fm = FileManager.default
        let temp = fm.temporaryDirectory.appendingPathComponent("ember-tinyasr-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: temp, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        defer { try? fm.removeItem(at: temp) }
        let audio = temp.appendingPathComponent("audio.wav")
        try writeWAV(samples, to: audio, stopped: stopped)
        guard !stopped() else { return [] }

        let json = temp.appendingPathComponent("words.jsonl")
        guard fm.createFile(atPath: json.path, contents: nil) else { throw CocoaError(.fileWriteUnknown) }
        let output = try FileHandle(forWritingTo: json)
        defer { try? output.close() }

        let lang = language.flatMap { ["en", "ru", "uk"].contains($0) ? $0 : nil } ?? "auto"
        let process = Process()
        process.executableURL = dir.appendingPathComponent(executableName)
        process.arguments = ["--model", dir.appendingPathComponent(modelName).path,
                             "--vad", dir.appendingPathComponent(vadName).path,
                             "--language", lang, "--beam", String(beam), "--input", audio.path]
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
        while process.isRunning, !stopped() { Thread.sleep(forTimeInterval: 0.02) }
        if stopped() {
            if process.isRunning { process.terminate() }
            process.waitUntilExit()
            return []
        }
        guard process.terminationStatus == 0 else {
            throw NSError(domain: "TinyASR", code: Int(process.terminationStatus), userInfo: [
                NSLocalizedDescriptionKey: "TinyASR exited with code " + String(process.terminationStatus)
            ])
        }

        return try segments(from: Data(contentsOf: json), meetingId: meetingId,
                            duration: Double(samples.count) / 16000)
    }

    private static func writeWAV(_ samples: [Float], to url: URL, stopped: () -> Bool) throws {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16000, AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false
        ]
        let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 16000),
              let destination = buffer.floatChannelData?[0] else { throw CocoaError(.fileWriteUnknown) }
        try samples.withUnsafeBufferPointer { source in
            guard let base = source.baseAddress else { return }
            for start in stride(from: 0, to: samples.count, by: 16000) {
                guard !stopped() else { throw CancellationError() }
                let count = min(16000, samples.count - start)
                destination.update(from: base.advanced(by: start), count: count)
                buffer.frameLength = AVAudioFrameCount(count)
                try file.write(from: buffer)
            }
        }
    }
}
