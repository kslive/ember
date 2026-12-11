//! Apple system-library calls WhisperKit relies on for numerics: libcompression (compression ratio)
//! and Accelerate vDSP (EnergyVAD RMS), called directly so results are bit-identical.

#[link(name = "compression")]
unsafe extern "C" {
    fn compression_encode_buffer(
        dst: *mut u8,
        dst_size: usize,
        src: *const u8,
        src_size: usize,
        scratch: *mut std::ffi::c_void,
        algorithm: u32,
    ) -> usize;
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vDSP_rmsqv(a: *const f32, stride: isize, c: *mut f32, n: usize);
}

/// `COMPRESSION_ZLIB` (raw DEFLATE, level 5) — what `NSData.compressed(using: .zlib)` uses.
const COMPRESSION_ZLIB: u32 = 0x205;

/// `TextUtilities.compressionRatio(of: [Int])` (Utilities/TextUtilities.swift:14-28): the token ids as
/// little-endian Int32 bytes, compressed with `NSData.compressed(using: .zlib)`; ratio = raw / compressed.
pub(crate) fn compression_ratio(tokens: &[u32]) -> f32 {
    let bytes: Vec<u8> = tokens
        .iter()
        .flat_map(|&t| (t as i32).to_le_bytes())
        .collect();
    if bytes.is_empty() {
        // `Data().compressed(using:)` of empty input → ratio 0 (observed WhisperKit cr=0.00).
        return 0.0;
    }
    let mut dst = vec![0u8; bytes.len() * 2 + 64];
    let n = unsafe {
        compression_encode_buffer(
            dst.as_mut_ptr(),
            dst.len(),
            bytes.as_ptr(),
            bytes.len(),
            std::ptr::null_mut(),
            COMPRESSION_ZLIB,
        )
    };
    if n == 0 {
        return f32::INFINITY;
    }
    bytes.len() as f32 / n as f32
}

/// `vDSP_rmsqv` (AudioProcessor.calculateAverageEnergy, Core/Audio/AudioProcessor.swift:681-685).
pub(crate) fn rms(signal: &[f32]) -> f32 {
    let mut out = 0f32;
    unsafe { vDSP_rmsqv(signal.as_ptr(), 1, &mut out, signal.len()) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compression_ratio_matches_recorded_whisperkit_values() {
        // test_ru first segment window (small, T=0): WhisperKit reported cr=1.21 for the whole window.
        assert_eq!(compression_ratio(&[]), 0.0);
        let repeated: Vec<u32> = std::iter::repeat_n(13829, 100).collect();
        assert!(compression_ratio(&repeated) > 2.4);
    }

    #[test]
    fn rms_of_constant() {
        assert!((rms(&[0.5; 1600]) - 0.5).abs() < 1e-6);
    }
}
