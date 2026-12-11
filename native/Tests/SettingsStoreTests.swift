@testable import Core
import XCTest

/// SettingsStore static getters (UserDefaults-backed): defaults, stored reads, and
/// catalog validation of the persisted model ids.
@MainActor
final class SettingsStoreTests: XCTestCase {
    private let touchedKeys = [
        SettingsStore.notificationsKey, SettingsStore.notifyOnStartKey,
        SettingsStore.micDeviceKey, SettingsStore.exportFolderKey,
        SettingsStore.summaryKey, SettingsStore.whisperKey, SettingsStore.tinyASRLanguageKey,
        SettingsStore.deferredProcessingKey
    ]

    override func tearDown() {
        for key in touchedKeys {
            UserDefaults.standard.removeObject(forKey: key)
        }
        super.tearDown()
    }

    func testNotificationsDefaultsOn() {
        UserDefaults.standard.removeObject(forKey: SettingsStore.notificationsKey)
        XCTAssertTrue(SettingsStore.notificationsOn())
    }

    func testNotificationsReadsStored() {
        UserDefaults.standard.set(false, forKey: SettingsStore.notificationsKey)
        XCTAssertFalse(SettingsStore.notificationsOn())
    }

    func testNotifyOnStartDefaultsOn() {
        UserDefaults.standard.removeObject(forKey: SettingsStore.notifyOnStartKey)
        XCTAssertTrue(SettingsStore.notifyOnStartOn())
    }

    func testNotifyOnStartReadsStored() {
        UserDefaults.standard.set(false, forKey: SettingsStore.notifyOnStartKey)
        XCTAssertFalse(SettingsStore.notifyOnStartOn())
    }

    func testPreferredMicUIDNilWhenUnset() {
        UserDefaults.standard.removeObject(forKey: SettingsStore.micDeviceKey)
        XCTAssertNil(SettingsStore.preferredMicUID())
    }

    func testPreferredMicUIDNilWhenEmpty() {
        UserDefaults.standard.set("", forKey: SettingsStore.micDeviceKey)
        XCTAssertNil(SettingsStore.preferredMicUID())
    }

    func testPreferredMicUIDReadsValue() {
        UserDefaults.standard.set("BuiltInMicrophoneDevice", forKey: SettingsStore.micDeviceKey)
        XCTAssertEqual(SettingsStore.preferredMicUID(), "BuiltInMicrophoneDevice")
    }

    func testExportFolderDefaultsToDocumentsEmberSubfolder() {
        UserDefaults.standard.removeObject(forKey: SettingsStore.exportFolderKey)
        XCTAssertEqual(SettingsStore.exportFolder(), SettingsStore.defaultExportFolder())
        XCTAssertTrue(SettingsStore.defaultExportFolder().hasSuffix("/Documents/Ember"))
    }

    func testExportFolderReadsStored() {
        UserDefaults.standard.set("/tmp/ember-export", forKey: SettingsStore.exportFolderKey)
        XCTAssertEqual(SettingsStore.exportFolder(), "/tmp/ember-export")
    }

    func testCurrentSummaryModelIdValid() {
        UserDefaults.standard.set(SummaryCatalog.defaultId, forKey: SettingsStore.summaryKey)
        XCTAssertEqual(SettingsStore.currentSummaryModelId(), SummaryCatalog.defaultId)
    }

    func testCurrentSummaryModelIdGarbageFallsBackToDefault() {
        UserDefaults.standard.set("nonsense-model-id", forKey: SettingsStore.summaryKey)
        XCTAssertEqual(SettingsStore.currentSummaryModelId(), SummaryCatalog.defaultId)
    }

    func testCurrentSummaryModelIdUnsetIsDefault() {
        UserDefaults.standard.removeObject(forKey: SettingsStore.summaryKey)
        XCTAssertEqual(SettingsStore.currentSummaryModelId(), SummaryCatalog.defaultId)
    }

    func testCurrentWhisperModelIdGarbageFallsBackToDefault() {
        UserDefaults.standard.set("nonsense", forKey: SettingsStore.whisperKey)
        XCTAssertEqual(SettingsStore.currentWhisperModelId(), TranscriptionCatalog.defaultId)
    }

    func testTinyASRLanguagePersistsAndHandlesInvalidValues() {
        UserDefaults.standard.removeObject(forKey: SettingsStore.tinyASRLanguageKey)
        let settings = SettingsStore()
        XCTAssertEqual(settings.tinyASRLanguage, .interface)

        settings.tinyASRLanguage = .uk
        XCTAssertEqual(UserDefaults.standard.string(forKey: SettingsStore.tinyASRLanguageKey), "uk")
        XCTAssertEqual(SettingsStore().tinyASRLanguage, .uk)
        XCTAssertEqual(SettingsStore.currentTinyASRLanguage(), "uk")

        settings.tinyASRLanguage = .auto
        XCTAssertNil(SettingsStore.currentTinyASRLanguage())

        UserDefaults.standard.set("unsupported", forKey: SettingsStore.tinyASRLanguageKey)
        XCTAssertEqual(SettingsStore().tinyASRLanguage, .interface)
    }

    func testTinyASRLanguageMapsInterfaceAndExplicitCodes() {
        XCTAssertEqual(TinyASRLanguage.interface.languageCode(interfaceLanguage: .en), "en")
        XCTAssertEqual(TinyASRLanguage.interface.languageCode(interfaceLanguage: .ru), "ru")
        XCTAssertNil(TinyASRLanguage.interface.languageCode(interfaceLanguage: .zh))
        XCTAssertNil(TinyASRLanguage.auto.languageCode(interfaceLanguage: .ru))
        XCTAssertEqual(TinyASRLanguage.en.languageCode(interfaceLanguage: .ru), "en")
        XCTAssertEqual(TinyASRLanguage.ru.languageCode(interfaceLanguage: .en), "ru")
        XCTAssertEqual(TinyASRLanguage.uk.languageCode(interfaceLanguage: .zh), "uk")
    }

    func testDeferredProcessingDefaultsOff() {
        UserDefaults.standard.removeObject(forKey: SettingsStore.deferredProcessingKey)
        XCTAssertFalse(SettingsStore.deferredProcessingOn())
    }

    func testDeferredProcessingReadsStored() {
        UserDefaults.standard.set(true, forKey: SettingsStore.deferredProcessingKey)
        XCTAssertTrue(SettingsStore.deferredProcessingOn())
    }
}
