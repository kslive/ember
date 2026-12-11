// Differential-test oracle: runs the UNMODIFIED Swift logic over tests/fixtures/oracle_inputs.json
// and writes the expected outputs to tests/fixtures/oracle_expected.json.
// Usage: oracle <inputs.json> <expected.json>
import Foundation

let input = try! JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1]))) as! [String: Any]
func list(_ k: String) -> [String] { input[k] as! [String] }
func opt(_ s: String?) -> Any { s ?? NSNull() }

var out: [String: Any] = [:]

out["strings"] = list("strings").map { s -> [String: Any] in
    let ordered = TranscriptMerge.tokenizeOrdered(s)
    return [
        "tokenize_ordered": ordered,
        "content_tokens": TranscriptMerge.contentTokens(ordered),
        "lowercased": s.lowercased(),
        "normalize_bullet": SummarySanitize.normalizeBullet("- " + s),
        "strip_speaker": SummarySanitize.stripSpeaker(s),
        "trim_ws": s.trimmingCharacters(in: .whitespaces),
        "trim_wsnl": s.trimmingCharacters(in: .whitespacesAndNewlines),
        "count": s.count,
        "slug": SummaryTemplates.slug(s),
        "extract_title": opt(SummaryMarkdown.extractTitle("# " + s)),
    ]
}

let transcripts = list("transcripts")
out["markdown"] = list("markdown").map { md -> [String: Any] in
    [
        "extract_title": opt(SummaryMarkdown.extractTitle(md)),
        "tldr_title": opt(SummaryMarkdown.tldrTitle(md)),
        "title": opt(SummaryMarkdown.title(from: md)),
        "dedupe_sections": SummarySanitize.dedupeSections(md),
        "clean": transcripts.map { SummarySanitize.clean(md, transcript: $0) },
    ]
}

out["transcripts"] = transcripts.map { t -> [String: Any] in
    [
        "roster": SummaryGrounding.roster(fromTranscript: t),
        "key_numbers": SummaryGrounding.keyNumbers(fromTranscript: t),
        "key_numbers_cap3": SummaryGrounding.keyNumbers(fromTranscript: t, cap: 3),
    ]
}

out["facts"] = list("facts").map { f in transcripts.map { SummaryGrounding.verifiedFacts(f, transcript: $0) } }

out["merge"] = (input["merge"] as! [[String: [[Any]]]]).map { c -> [[String]] in
    func segs(_ rows: [[Any]], _ src: TranscriptSource) -> [TranscriptSegment] {
        rows.map { TranscriptSegment(meetingId: "m", text: $0[0] as! String, startSeconds: ($0[1] as! NSNumber).doubleValue,
                                     endSeconds: ($0[2] as! NSNumber).doubleValue, source: src) }
    }
    return TranscriptMerge.merge(mic: segs(c["mic"]!, .mic), system: segs(c["sys"]!, .system)).map { [$0.text, $0.source.rawValue] }
}

let fixedDate = Date(timeIntervalSince1970: 1_780_000_000)
out["titles"] = list("titles").map { SummaryExport.fileName(title: $0, createdAt: fixedDate) }

out["templates"] = list("templates").map { c -> [String: Any] in
    let p = SummaryTemplates.parse(c, fallbackName: "fb")
    return ["parse": [p.name, p.description, p.body], "strip_front_matter": SummaryExport.stripFrontMatter(c)]
}

out["slugs"] = list("slugs").map { SummaryTemplates.slug($0) }
out["language_codes"] = list("language_codes").map { SummaryTemplates.languageName($0) }

let data = try! JSONSerialization.data(withJSONObject: out, options: [.prettyPrinted, .sortedKeys])
try! data.write(to: URL(fileURLWithPath: CommandLine.arguments[2]))
