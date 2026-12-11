// Minimal stand-ins for the Core types that LocalizedStrings.swift and BuiltinTemplates.swift
// reference, so those two files compile unmodified and Swift itself evaluates every literal.
import Foundation

public enum AppLanguage: String, Hashable, CaseIterable {
    case en, ru, zh
    public static var current: AppLanguage { .en }
}

public final class LocaleManager {
    public func t(_ key: String) -> String { key }
    public func t(_ key: String, _: [String: String]) -> String { key }
}

public enum TranscriptionEngine { case whisperKit, gigaAM, tinyASR }

public struct TranscriptionModelSpec {
    public let engine: TranscriptionEngine
    public let ramHintGB: Int
}

public enum SummaryTemplates {
    static func folder() -> URL { URL(fileURLWithPath: NSTemporaryDirectory()) }
    static func fileContent(name _: String, description _: String, body _: String) -> String { "" }
}
