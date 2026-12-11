// Stand-ins for the Core types the oracle's Swift sources reference.
import Foundation

public enum AppLanguage: String, CaseIterable {
    case en, ru, zh
    public var bcp47: String {
        switch self {
        case .en: "en-US"
        case .ru: "ru-RU"
        case .zh: "zh-CN"
        }
    }
    public static var current: AppLanguage { .en }
}

public enum ModelPaths {
    public static func appSupport() -> URL { URL(fileURLWithPath: NSTemporaryDirectory()) }
}
