//! Thin CoreML layer over objc2-core-ml: model loading, `MLMultiArray` helpers, prediction.
//!
//! WhisperKit reads and writes `MLMultiArray.dataPointer` directly (e.g. `TextDecoder.updateKVCache`,
//! `Extensions+Public.swift`), so this port does the same. Every access honours the real strides:
//! CoreML pads the last axis of model outputs to 64 bytes (`key_cache_updates [1,E,1,1]` has strides
//! `[.., 32, 32, 1]`), see research/whisperkit-coreml-findings.md §5.1.
#![allow(deprecated)] // MLMultiArray.dataPointer: deprecated since macOS 12.3 but still what WhisperKit uses.

use std::path::Path;

use half::f16;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_ml::{
    MLComputeUnits, MLDictionaryFeatureProvider, MLFeatureProvider, MLFeatureValue, MLModel,
    MLModelConfiguration, MLMultiArray, MLMultiArrayDataType, MLPredictionOptions,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSURL};

use super::error::WhisperError;

/// A loaded CoreML model.
///
/// SAFETY of `Send`/`Sync`: WhisperKit shares one `MLModel` between up to 16 concurrent VAD-chunk tasks
/// (`WhisperKit.transcribeWithOptions`, WhisperKit.swift:725-815) and between Ember's concurrent mic/system
/// passes; CoreML prediction on an immutable `MLModel` is documented thread-safe. The wrapper never mutates
/// the model after load.
pub(crate) struct Model {
    inner: Retained<MLModel>,
    name: String,
}

unsafe impl Send for Model {}
unsafe impl Sync for Model {}

/// One prediction's outputs (an `MLFeatureProvider`).
pub(crate) struct Features(Retained<ProtocolObject<dyn MLFeatureProvider>>);

/// An `MLMultiArray` owned by one decoding task. Not shared across threads concurrently.
pub(crate) struct Array(pub(crate) Retained<MLMultiArray>);

// SAFETY: arrays are moved between threads (decode tasks run on worker threads) but never accessed
// concurrently; MLMultiArray has no thread affinity.
unsafe impl Send for Array {}

impl std::ops::Deref for Array {
    type Target = MLMultiArray;
    fn deref(&self) -> &MLMultiArray {
        &self.0
    }
}

impl Model {
    /// `MLModel.load(contentsOf:configuration:)` with `MLModelConfiguration()` + `computeUnits`
    /// (WhisperKit `WhisperMLModel.loadModel`, Core/Models.swift:31-39).
    pub(crate) fn load(path: &Path, units: MLComputeUnits) -> Result<Model, WhisperError> {
        let url = NSURL::from_file_path(path).ok_or_else(|| {
            WhisperError::ModelsUnavailable(format!("Model file not found at {}", path.display()))
        })?;
        let model = autoreleasepool(|_| unsafe {
            let config = MLModelConfiguration::new();
            config.setComputeUnits(units);
            MLModel::modelWithContentsOfURL_configuration_error(&url, &config)
        })
        .map_err(|e| WhisperError::Native(e.localizedDescription().to_string()))?;
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Model { inner: model, name })
    }

    /// `model.prediction(from:options: MLPredictionOptions())`.
    pub(crate) fn predict(
        &self,
        inputs: &[(&str, &MLMultiArray)],
    ) -> Result<Features, WhisperError> {
        autoreleasepool(|_| {
            let keys: Vec<Retained<NSString>> =
                inputs.iter().map(|(k, _)| NSString::from_str(k)).collect();
            let vals: Vec<Retained<MLFeatureValue>> = inputs
                .iter()
                .map(|(_, a)| unsafe { MLFeatureValue::featureValueWithMultiArray(a) })
                .collect();
            let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
            let val_refs: Vec<&AnyObject> = vals.iter().map(|v| -> &AnyObject { v }).collect();
            let dict = NSDictionary::<NSString, AnyObject>::from_slices(&key_refs, &val_refs);
            unsafe {
                let provider = MLDictionaryFeatureProvider::initWithDictionary_error(
                    MLDictionaryFeatureProvider::alloc(),
                    &dict,
                )
                .map_err(|e| WhisperError::Native(e.localizedDescription().to_string()))?;
                let options = MLPredictionOptions::new();
                self.inner
                    .predictionFromFeatures_options_error(
                        ProtocolObject::from_ref(&*provider),
                        &options,
                    )
                    .map(Features)
                    .map_err(|e| {
                        WhisperError::Native(format!("{}: {}", self.name, e.localizedDescription()))
                    })
            }
        })
    }

    fn constraint_shape(&self, name: &str, input: bool) -> Option<Vec<usize>> {
        autoreleasepool(|_| unsafe {
            let desc = self.inner.modelDescription();
            let dict = if input {
                desc.inputDescriptionsByName()
            } else {
                desc.outputDescriptionsByName()
            };
            let d = dict.objectForKey(&NSString::from_str(name))?;
            Some(
                d.multiArrayConstraint()?
                    .shape()
                    .iter()
                    .map(|n| n.as_isize() as usize)
                    .collect(),
            )
        })
    }

    /// `ModelUtilities.getModelInputDimention` (Utilities/ModelUtilities.swift:202-216): whole shape.
    pub(crate) fn input_shape(&self, name: &str) -> Option<Vec<usize>> {
        self.constraint_shape(name, true)
    }

    /// `ModelUtilities.getModelOutputDimention`.
    pub(crate) fn output_shape(&self, name: &str) -> Option<Vec<usize>> {
        self.constraint_shape(name, false)
    }
}

impl Features {
    pub(crate) fn array(&self, name: &str) -> Result<Array, WhisperError> {
        autoreleasepool(|_| unsafe {
            self.0
                .featureValueForName(&NSString::from_str(name))
                .and_then(|v| v.multiArrayValue())
                .map(Array)
                .ok_or(WhisperError::DecodingLogitsFailed(
                    "Unable to decode logits from the model output".into(),
                ))
        })
    }
}

/// `MLMultiArray(shape:dataType:)` (plain, heap-backed).
pub(crate) fn new_array(
    shape: &[usize],
    dtype: MLMultiArrayDataType,
) -> Result<Array, WhisperError> {
    autoreleasepool(|_| {
        let nums: Vec<Retained<NSNumber>> = shape
            .iter()
            .map(|&s| NSNumber::new_isize(s as isize))
            .collect();
        let shape = NSArray::from_retained_slice(&nums);
        unsafe { MLMultiArray::initWithShape_dataType_error(MLMultiArray::alloc(), &shape, dtype) }
            .map(Array)
            .map_err(|e| WhisperError::Native(e.localizedDescription().to_string()))
    })
}

/// WhisperKit's `MLMultiArray(shape:dataType:.float16,initialValue:)` (Utilities/Extensions+Public.swift:58-95):
/// every F16 array is backed by an IOSurface `CVPixelBuffer` (`OneComponent16Half`, width = last dim,
/// height = product of the other dims), then filled with `initialValue`.
pub(crate) fn new_f16(shape: &[usize], initial: f32) -> Result<Array, WhisperError> {
    use objc2_core_foundation::{CFDictionary, CFString};
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferCreate, kCVPixelBufferIOSurfacePropertiesKey,
        kCVPixelFormatType_OneComponent16Half,
    };
    let arr = autoreleasepool(|_| -> Result<Array, WhisperError> {
        let width = *shape.last().expect("non-empty shape");
        let height: usize = shape[..shape.len() - 1].iter().product();
        let empty = NSDictionary::<NSString, AnyObject>::new();
        let key: &CFString = unsafe { kCVPixelBufferIOSurfacePropertiesKey };
        // CFString / CFDictionary are toll-free bridged with NSString / NSDictionary.
        let key_ns: &NSString = unsafe { &*(key as *const CFString as *const NSString) };
        let empty_obj: &AnyObject = &empty;
        let attrs = NSDictionary::<NSString, AnyObject>::from_slices(&[key_ns], &[empty_obj]);
        let attrs_cf: &CFDictionary =
            unsafe { &*(Retained::as_ptr(&attrs) as *const CFDictionary) };
        let mut pb: *mut CVPixelBuffer = std::ptr::null_mut();
        let rc = unsafe {
            CVPixelBufferCreate(
                None,
                width,
                height,
                kCVPixelFormatType_OneComponent16Half,
                Some(attrs_cf),
                std::ptr::NonNull::from(&mut pb),
            )
        };
        if rc != 0 || pb.is_null() {
            return Err(WhisperError::Native(format!(
                "CVPixelBufferCreate failed ({rc})"
            )));
        }
        // SAFETY: CVPixelBufferCreate returns a +1 reference.
        let pb: Retained<CVPixelBuffer> = unsafe { Retained::from_raw(pb) }.expect("non-null");
        let nums: Vec<Retained<NSNumber>> = shape
            .iter()
            .map(|&s| NSNumber::new_isize(s as isize))
            .collect();
        let shape_arr = NSArray::from_retained_slice(&nums);
        Ok(Array(unsafe {
            MLMultiArray::initWithPixelBuffer_shape(MLMultiArray::alloc(), &pb, &shape_arr)
        }))
    })?;
    fill_f16(&arr, initial);
    Ok(arr)
}

pub(crate) fn shape(a: &MLMultiArray) -> Vec<usize> {
    autoreleasepool(|_| {
        unsafe { a.shape() }
            .iter()
            .map(|n| n.as_isize() as usize)
            .collect()
    })
}

pub(crate) fn strides(a: &MLMultiArray) -> Vec<usize> {
    autoreleasepool(|_| {
        unsafe { a.strides() }
            .iter()
            .map(|n| n.as_isize() as usize)
            .collect()
    })
}

fn dtype(a: &MLMultiArray) -> MLMultiArrayDataType {
    unsafe { a.dataType() }
}

fn ptr<T>(a: &MLMultiArray) -> *mut T {
    unsafe { a.dataPointer().as_ptr() as *mut T }
}

/// Fills every logical element of an F16 array, walking real strides (IOSurface rows may be padded).
pub(crate) fn fill_f16(a: &MLMultiArray, v: f32) {
    assert_eq!(dtype(a), MLMultiArrayDataType::Float16);
    let sh = shape(a);
    let st = strides(a);
    let p = ptr::<f16>(a);
    let v = f16::from_f32(v);
    let total: usize = sh.iter().product();
    let last = sh.len() - 1;
    let mut idx = vec![0usize; sh.len()];
    let mut done = 0;
    while done < total {
        let base: usize = idx[..last]
            .iter()
            .zip(&st[..last])
            .map(|(i, s)| i * s)
            .sum();
        for k in 0..sh[last] {
            unsafe { *p.add(base + k * st[last]) = v };
        }
        done += sh[last];
        for d in (0..last).rev() {
            idx[d] += 1;
            if idx[d] < sh[d] {
                break;
            }
            idx[d] = 0;
        }
    }
}

/// Writes element `i` of the last axis of a `[1, n]` F16 array.
pub(crate) fn set_f16_last(a: &MLMultiArray, i: usize, v: f32) {
    let st = *strides(a).last().expect("rank >= 1");
    unsafe { *ptr::<f16>(a).add(i * st) = f16::from_f32(v) };
}

pub(crate) fn set_i32(a: &MLMultiArray, v: i32) {
    assert_eq!(dtype(a), MLMultiArrayDataType::Int32);
    unsafe { *ptr::<i32>(a) = v };
}

pub(crate) fn get_i32(a: &MLMultiArray) -> i32 {
    unsafe { *ptr::<i32>(a) }
}

/// Copies `src` into a contiguous Float32 array and zero-fills the rest
/// (`AudioProcessor.padOrTrimAudio`, Core/Audio/AudioProcessor.swift:140-163).
pub(crate) fn write_f32_padded(a: &MLMultiArray, src: &[f32], len: usize) {
    assert_eq!(dtype(a), MLMultiArrayDataType::Float32);
    let p = unsafe { std::slice::from_raw_parts_mut(ptr::<f32>(a), len) };
    p[..src.len()].copy_from_slice(src);
    p[src.len()..].fill(0.0);
}

/// Reads the last axis of a `[1,1,V]` logits array into f32, honouring stride and dtype.
pub(crate) fn last_axis_f32(a: &MLMultiArray) -> Result<Vec<f32>, WhisperError> {
    let sh = shape(a);
    let st = *strides(a).last().expect("rank >= 1");
    let n = *sh.last().expect("rank >= 1");
    match dtype(a) {
        MLMultiArrayDataType::Float16 => {
            let p = ptr::<f16>(a);
            Ok((0..n)
                .map(|i| unsafe { (*p.add(i * st)).to_f32() })
                .collect())
        }
        MLMultiArrayDataType::Float32 => {
            let p = ptr::<f32>(a);
            Ok((0..n).map(|i| unsafe { *p.add(i * st) }).collect())
        }
        _ => Err(WhisperError::DecodingLogitsFailed(
            "Unable to decode logits from the model output".into(),
        )),
    }
}

/// `TextDecoder.updateKVCache` (Core/TextDecoder.swift:414-452):
/// `tensor[0, j, 0, index + k] = slice[0, j, 0, k]` for every embed row j and slice column k.
pub(crate) fn update_kv_cache(tensor: &MLMultiArray, slice: &MLMultiArray, index: usize) {
    assert_eq!(dtype(tensor), MLMultiArrayDataType::Float16);
    assert_eq!(dtype(slice), MLMultiArrayDataType::Float16);
    let tsh = shape(tensor);
    let ssh = shape(slice);
    let tst = strides(tensor);
    let sst = strides(slice);
    let tp = ptr::<f16>(tensor);
    let sp = ptr::<f16>(slice);
    for j in 0..tsh[1] {
        for k in 0..ssh[3] {
            unsafe {
                *tp.add(j * tst[1] + (index + k) * tst[3]) = *sp.add(j * sst[1] + k * sst[3])
            };
        }
    }
}
