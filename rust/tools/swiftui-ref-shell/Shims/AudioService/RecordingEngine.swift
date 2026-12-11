// Stub of AudioService.RecordingEngine with exactly the members RecordingView.swift reads
// (status / elapsed / levels / pause / resume / stop), fed with fixture values.
import Combine
import Core
import Foundation

public final class RecordingEngine: ObservableObject {
    @Published public var status: RecordingStatus
    @Published public var elapsed: TimeInterval
    @Published public var levels: [CGFloat]

    public init(status: RecordingStatus, elapsed: TimeInterval, levels: [CGFloat]) {
        self.status = status
        self.elapsed = elapsed
        self.levels = levels
    }

    public func pause() { status = .paused }
    public func resume() { status = .recording }
    public func stop() { status = .completed }
}
