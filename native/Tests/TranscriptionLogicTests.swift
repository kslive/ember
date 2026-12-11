import Core
@testable import TranscriptionService
import WhisperKit
import XCTest

/// Live/file transcription text cleaning — strips WhisperKit control tokens.
final class TranscriptionLogicTests: XCTestCase {
    func testStripsControlTokens() {
        XCTAssertEqual(TranscriptionService.cleanText("<|startoftranscript|>Привет<|0.00|>"), "Привет")
    }

    func testStripsMultipleTokensAndTrims() {
        XCTAssertEqual(TranscriptionService.cleanText("  <|ru|><|transcribe|> Привет мир <|endoftext|> "), "Привет мир")
    }

    func testOnlyTokensBecomesEmpty() {
        XCTAssertEqual(TranscriptionService.cleanText("<|nospeech|>"), "")
    }

    func testPlainTextUnchanged() {
        XCTAssertEqual(TranscriptionService.cleanText("обычный текст"), "обычный текст")
    }

    func testHallucinationsAreDetected() {
        XCTAssertTrue(TranscriptionService.isHallucination("[музыка]"))
        XCTAssertTrue(TranscriptionService.isHallucination("Музыка"))
        XCTAssertTrue(TranscriptionService.isHallucination("Редактор субтитров А.Семкин"))
        XCTAssertTrue(TranscriptionService.isHallucination("Продолжение следует..."))
        XCTAssertTrue(TranscriptionService.isHallucination("[Music]"))
        XCTAssertTrue(TranscriptionService.isHallucination("Подписывайтесь"))
    }

    func testRealSpeechIsNotHallucination() {
        XCTAssertFalse(TranscriptionService.isHallucination("давай обсудим бюджет на квартал"))
        XCTAssertFalse(TranscriptionService.isHallucination("мне нравится эта музыка в проекте"))
        XCTAssertFalse(TranscriptionService.isHallucination("Привет, как дела"))
    }

    func testHallucinationPrefixBoundary() {
        XCTAssertTrue(TranscriptionService.isHallucination("музыка слышна"))
        XCTAssertFalse(TranscriptionService.isHallucination("музыка для релаксации и хорошего настроения вечером"))
    }

    /// YouTube-credits hallucinations detected ANYWHERE in the segment — the phantom
    /// recording produced "Субтитры создавал DimaTorzok" which slipped past the
    /// prefix+18 window and even reached the summary.
    func testHallucinationSubstringMarkers() {
        XCTAssertTrue(TranscriptionService.isHallucination("Субтитры создавал DimaTorzok"))
        XCTAssertTrue(TranscriptionService.isHallucination("Субтитры сделал DimaTorzok"))
        XCTAssertTrue(TranscriptionService.isHallucination("Subtitles by the Amara.org community"))
        XCTAssertFalse(TranscriptionService.isHallucination("нужно поправить субтитры к ролику до пятницы обязательно"))
    }

    func testDecodeOptionsStrictSetsThresholds() {
        let options = TranscriptionService.decodeOptions(language: "ru", strict: true)
        XCTAssertTrue(options.skipSpecialTokens)
        XCTAssertEqual(options.language, "ru")
        XCTAssertEqual(options.noSpeechThreshold ?? 0, 0.6, accuracy: 0.0001)
        XCTAssertEqual(options.compressionRatioThreshold ?? 0, 2.4, accuracy: 0.0001)
    }

    func testDecodeOptionsLenientKeepsBasics() {
        let options = TranscriptionService.decodeOptions(language: nil, strict: false)
        XCTAssertTrue(options.skipSpecialTokens)
        XCTAssertNil(options.language)
    }

    private func seg(_ text: String, _ start: Double, _ end: Double) -> TranscriptSegment {
        TranscriptSegment(meetingId: "m", text: text, startSeconds: start, endSeconds: end)
    }

    func testCollapseRepeatsDegenerateRun() {
        let run = (0 ..< 12).map { seg("и", Double($0), Double($0) + 0.5) }
        let out = TranscriptionService.collapseRepeats(run)
        XCTAssertEqual(out.count, 1)
        XCTAssertEqual(out[0].startSeconds, 0, accuracy: 0.001)
        XCTAssertEqual(out[0].endSeconds, 11.5, accuracy: 0.001)
    }

    func testCollapseRepeatsNormalizesCaseAndPunctuation() {
        let out = TranscriptionService.collapseRepeats([seg("И.", 0, 1), seg("и", 1, 2), seg(" и ", 2, 3)])
        XCTAssertEqual(out.count, 1)
        XCTAssertEqual(out[0].endSeconds, 3, accuracy: 0.001)
    }

    func testCollapseRepeatsKeepsAlternatingAndNormalSpeech() {
        let alt = [seg("и", 0, 1), seg("да", 1, 2), seg("и", 2, 3)]
        XCTAssertEqual(TranscriptionService.collapseRepeats(alt).count, 3)
        let speech = [seg("привет как дела", 0, 2), seg("нормально а у тебя", 2, 4)]
        XCTAssertEqual(TranscriptionService.collapseRepeats(speech).count, 2)
        XCTAssertTrue(TranscriptionService.collapseRepeats([]).isEmpty)
        XCTAssertEqual(TranscriptionService.collapseRepeats([seg("одно", 0, 1)]).count, 1)
    }

    func testCatalogEngineMapping() {
        XCTAssertEqual(TranscriptionCatalog.engine(for: "gigaam-v3-rnnt"), .gigaAM)
        XCTAssertEqual(TranscriptionCatalog.engine(for: "openai_whisper-large-v3_turbo"), .whisperKit)
        XCTAssertEqual(TranscriptionCatalog.engine(for: "unknown-id"), .whisperKit)
        XCTAssertEqual(TranscriptionCatalog.engine(for: TranscriptionCatalog.tinyASRId), .tinyASR)
        XCTAssertEqual(GigaAMFiles.names.count, 4)
    }

    func testTinyASRPreservesUtterancesAndWordTiming() throws {
        let json = """
        [{"text":"Привет","start":-0.1,"end":0.1},{"text":",","start":0.1,"end":0.1,"join":true},{"text":"мир!","start":0.2,"end":0.5}]
        []
        [{"text":"Далі.","start":1.0,"end":2.1}]
        """
        let segments = try TinyASR.segments(from: Data(json.utf8), meetingId: "meeting", duration: 2)
        XCTAssertEqual(segments.map(\.text), ["Привет, мир!", "Далі."])
        XCTAssertEqual(segments.map(\.meetingId), ["meeting", "meeting"])
        XCTAssertEqual(segments.map(\.startSeconds), [0, 1])
        XCTAssertEqual(segments.map(\.endSeconds), [0.5, 2])
    }

    func testTinyASRStreamUpdatesPartialBeforeCommit() throws {
        let json = """
        [{"type":"partial","open":[{"text":"Добрый","start":0.1,"end":0.2}],"tail":[{"text":"день","start":0.2,"end":0.4}]},
         {"type":"commit","words":[{"text":"Добрый","start":0.1,"end":0.2},{"text":"день.","start":0.2,"end":0.4}]},
         {"type":"partial","open":[],"tail":[]}]
        """
        let events = try TinyASR.liveUpdates(from: Data(json.utf8), meetingId: "meeting", duration: 0.6)
        XCTAssertEqual(events.count, 3)
        XCTAssertEqual(events[0].partial?.text, "Добрый день")
        XCTAssertTrue(events[0].committed.isEmpty)
        XCTAssertEqual(events[1].committed.map(\.text), ["Добрый день."])
        XCTAssertNil(events[1].partial)
        XCTAssertNil(events[2].partial)
    }

    func testTinyASRPCMFrameUsesLittleEndianAndClampsInvalidSamples() {
        let packet = TinyASRLiveStream.pcmFrame([0, 1, -2, .nan])
        XCTAssertEqual(Array(packet), [4, 0, 0, 0, 0, 0, 255, 127, 1, 128, 0, 0])
    }

    func testTinyASRStreamReadsSmallReplyBeforePipeCloses() async throws {
        let stream = try TinyASRLiveStream(executable: URL(fileURLWithPath: "/bin/sh"),
                                          arguments: ["-c", "printf '[]\n'; IFS= read -r line"],
                                          meetingId: "test")
        let timeout = Task {
            try? await Task.sleep(for: .seconds(3))
            if !Task.isCancelled { stream.stop() }
        }
        defer {
            timeout.cancel()
            stream.stop()
        }
        let updates = try await stream.push([0])
        XCTAssertTrue(updates.isEmpty)
    }

    func testTinyASRUpdateReusesOnlyVerifiedCachedWeights() throws {
        let fm = FileManager.default
        let temp = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let cache = temp.appendingPathComponent("cache")
        let stage = temp.appendingPathComponent("stage")
        try fm.createDirectory(at: cache, withIntermediateDirectories: true)
        try fm.createDirectory(at: stage, withIntermediateDirectories: false)
        defer { try? fm.removeItem(at: temp) }
        let bytes = Data("abc".utf8)
        let asset = TinyASR.Asset(url: URL(fileURLWithPath: "/unused"), name: "test.tzf", sha256: "",
                                  installedBytes: 3,
                                  installedSHA256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
                                  unpack: true)
        let source = cache.appendingPathComponent(asset.name)
        try Data("bad".utf8).write(to: source)
        XCTAssertFalse(try TinyASR.reuseVerified(asset, from: cache, in: stage))
        try bytes.write(to: source)
        XCTAssertTrue(try TinyASR.reuseVerified(asset, from: cache, in: stage))
        XCTAssertEqual(try Data(contentsOf: stage.appendingPathComponent(asset.name)), bytes)
    }

    func testTinyASRDownloadRejectsMismatchedChecksum() throws {
        let fm = FileManager.default
        let temp = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try fm.createDirectory(at: temp, withIntermediateDirectories: false)
        defer { try? fm.removeItem(at: temp) }
        let downloaded = temp.appendingPathComponent("download")
        try Data("invalid".utf8).write(to: downloaded)
        let asset = try XCTUnwrap(TinyASR.assets.first)
        XCTAssertThrowsError(try TinyASR.prepare(asset, file: downloaded, in: temp))
        XCTAssertFalse(fm.fileExists(atPath: temp.appendingPathComponent(asset.name).path))
        XCTAssertFalse(TinyASR.installed(in: temp))
    }

    func testGigaChunksShortAudioSingleChunk() {
        let short = [Float](repeating: 0.1, count: 16000 * 10)
        let chunks = TranscriptionService.gigaChunks(short)
        XCTAssertEqual(chunks.count, 1)
        XCTAssertEqual(chunks[0].offset, 0)
        XCTAssertEqual(chunks[0].samples.count, short.count)
        XCTAssertTrue(TranscriptionService.gigaChunks([]).isEmpty)
    }

    func testGigaChunksLongAudioSplitsAtQuietPoint() {
        var audio = [Float](repeating: 0.3, count: 16000 * 60)
        let silentAt = 16000 * 24
        for i in silentAt ..< (silentAt + 16000) {
            audio[i] = 0.0005
        }
        let chunks = TranscriptionService.gigaChunks(audio)
        XCTAssertGreaterThan(chunks.count, 1)
        for c in chunks {
            XCTAssertLessThanOrEqual(c.samples.count, 16000 * 28)
        }
        var expected = 0
        var total = 0
        for c in chunks {
            XCTAssertEqual(c.offset, expected)
            expected += c.samples.count
            total += c.samples.count
        }
        XCTAssertEqual(total, audio.count)
        let cut = chunks[0].samples.count
        XCTAssertTrue(cut >= silentAt && cut <= silentAt + 16000, "cut \(cut) should land in the silent second")
    }

    func testGigaUtterancesSplitsAtPause() {
        let tokens = ["▁при", "вет", "▁мир", "▁как", "▁дела"]
        let stamps: [Float] = [0.0, 0.2, 0.5, 2.0, 2.3]
        let out = TranscriptionService.gigaUtterances(tokens: tokens, timestamps: stamps)
        XCTAssertEqual(out.count, 2)
        XCTAssertEqual(out[0].text, "привет мир")
        XCTAssertEqual(out[1].text, "как дела")
        XCTAssertEqual(out[0].start, 0.0, accuracy: 0.001)
        XCTAssertEqual(out[0].end, 0.8, accuracy: 0.001)
        XCTAssertEqual(out[1].start, 2.0, accuracy: 0.001)
        XCTAssertEqual(out[1].end, 2.6, accuracy: 0.001)
    }

    func testGigaUtterancesNoPauseSingleUtterance() {
        let out = TranscriptionService.gigaUtterances(
            tokens: ["▁раз", "▁два", "▁три"], timestamps: [0.0, 0.4, 0.8]
        )
        XCTAssertEqual(out.count, 1)
        XCTAssertEqual(out[0].text, "раз два три")
    }

    func testGigaUtterancesEdgeCases() {
        XCTAssertTrue(TranscriptionService.gigaUtterances(tokens: [], timestamps: []).isEmpty)
        XCTAssertTrue(TranscriptionService.gigaUtterances(tokens: ["▁а"], timestamps: [1.0, 2.0]).isEmpty)
        let single = TranscriptionService.gigaUtterances(tokens: ["▁ага"], timestamps: [5.0])
        XCTAssertEqual(single.count, 1)
        XCTAssertEqual(single[0].text, "ага")
        XCTAssertEqual(single[0].start, 5.0, accuracy: 0.001)
    }

    func testHasSpeechFiltersPunctuationOnly() {
        XCTAssertFalse(TranscriptionService.hasSpeech("-"))
        XCTAssertFalse(TranscriptionService.hasSpeech("—"))
        XCTAssertFalse(TranscriptionService.hasSpeech("..."))
        XCTAssertFalse(TranscriptionService.hasSpeech("   "))
        XCTAssertFalse(TranscriptionService.hasSpeech(""))
        XCTAssertTrue(TranscriptionService.hasSpeech("привет"))
        XCTAssertTrue(TranscriptionService.hasSpeech("АЗС 2025"))
        XCTAssertTrue(TranscriptionService.hasSpeech("- Выложи"))
    }
}
