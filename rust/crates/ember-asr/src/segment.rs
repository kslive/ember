//! `TranscriptSegment(meetingId:text:startSeconds:endSeconds:)` with Swift's default fields.

use ember_core::{TranscriptSegment, TranscriptSource};

pub(crate) use ember_core::models::new_uuid_string as uuid_string;

/// `TranscriptSegment(meetingId:text:startSeconds:endSeconds:)` — fresh id, `source = .unknown`.
pub(crate) fn new_segment(meeting_id: &str, text: &str, start: f64, end: f64) -> TranscriptSegment {
    TranscriptSegment::new(meeting_id, text, start, end, TranscriptSource::Unknown)
}
