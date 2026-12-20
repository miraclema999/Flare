//! Additive R3 Annual assessment ABI: state, S2 evidence and accounting.
//! Legacy Annual/S2 buffers and entry points remain unchanged.

use super::*;

pub const FLARE_RULE_VERSION_CODE: u32 = 0x010B_0003;
pub const FLARE_RULE_VERSION: &str = "1.11.0-r3";

pub const ASSESSMENT_COVERAGE_COMPLETE: u8 = 0;
pub const ASSESSMENT_COVERAGE_INCOMPLETE: u8 = 1;
pub const ASSESSMENT_COVERAGE_NOT_APPLICABLE: u8 = 2;
pub const ASSESSMENT_COVERAGE_UNSUPPORTED: u8 = 3;

pub const ASSESSMENT_VERDICT_PASS: u8 = 0;
pub const ASSESSMENT_VERDICT_FAIL: u8 = 1;
pub const ASSESSMENT_VERDICT_UNKNOWN: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FlareAnnualAssessmentBuffersV1 {
    pub struct_size: u32,
    pub group_count: u32,
    pub standard: u32,
    pub requested_time_stride: u32,
    pub effective_time_stride: u32,
    pub _padding: u32,
    pub s2: FlareAnnualS2BuffersV1,
    pub rule_version: *mut u32,
    pub applicability: *mut u8,
    pub coverage_status: *mut u8,
    pub evaluation_verdict: *mut u8,
    pub evidence_status: *mut u8,
    pub accepted_total: *mut u64,
    pub retained_rows: *mut u64,
    pub summarized_total: *mut u64,
    pub peak_b_0_15: *mut f64,
    pub peak_b_15_30: *mut f64,
    pub worst_b: *mut f64,
    pub worst_limit: *mut f64,
    pub worst_excess_ratio: *mut f64,
    pub worst_elevation_deg: *mut f64,
    pub worst_detector: *mut u32,
    pub worst_sequence: *mut u32,
    pub worst_time_index: *mut u32,
    pub worst_first_face: *mut u32,
    pub worst_tier: *mut u8,
    pub worst_segment_start_microseconds: *mut i64,
    pub worst_segment_end_microseconds: *mut i64,
}

impl Default for FlareAnnualAssessmentBuffersV1 {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            group_count: 0,
            standard: 0,
            requested_time_stride: 1,
            effective_time_stride: 1,
            _padding: 0,
            s2: FlareAnnualS2BuffersV1::default(),
            rule_version: ptr::null_mut(),
            applicability: ptr::null_mut(),
            coverage_status: ptr::null_mut(),
            evaluation_verdict: ptr::null_mut(),
            evidence_status: ptr::null_mut(),
            accepted_total: ptr::null_mut(),
            retained_rows: ptr::null_mut(),
            summarized_total: ptr::null_mut(),
            peak_b_0_15: ptr::null_mut(),
            peak_b_15_30: ptr::null_mut(),
            worst_b: ptr::null_mut(),
            worst_limit: ptr::null_mut(),
            worst_excess_ratio: ptr::null_mut(),
            worst_elevation_deg: ptr::null_mut(),
            worst_detector: ptr::null_mut(),
            worst_sequence: ptr::null_mut(),
            worst_time_index: ptr::null_mut(),
            worst_first_face: ptr::null_mut(),
            worst_tier: ptr::null_mut(),
            worst_segment_start_microseconds: ptr::null_mut(),
            worst_segment_end_microseconds: ptr::null_mut(),
        }
    }
}

#[no_mangle]
pub extern "C" fn flare_annual_assessment_abi() -> u32 {
    1
}

#[no_mangle]
pub extern "C" fn flare_annual_assessment_v1_size() -> usize {
    std::mem::size_of::<FlareAnnualAssessmentBuffersV1>()
}

#[no_mangle]
pub extern "C" fn flare_rule_version_string(
    out_bytes: *mut u8,
    out_capacity: usize,
    out_written: *mut usize,
) -> i32 {
    status(|| {
        if out_bytes.is_null() || out_written.is_null() {
            return Err("out_bytes or out_written is null".into());
        }
        let text = FLARE_RULE_VERSION.as_bytes();
        unsafe { *out_written = text.len() };
        if out_capacity < text.len() {
            return Err(format!("rule-version buffer holds {out_capacity} bytes, {} required", text.len()));
        }
        unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out_bytes, text.len()) };
        Ok(())
    })
}

unsafe fn write_value<T: Copy>(pointer: *mut T, index: usize, value: T) {
    if !pointer.is_null() {
        unsafe { *pointer.add(index) = value };
    }
}

fn identity_groups(
    events: &FfiEvents,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
) -> Result<(usize, usize, Vec<u32>, Vec<u8>), String> {
    let detector_count = events.summary.as_ref()
        .map_or(events.store.detector_count as usize, |summary| summary.len());
    let effective_group_count = if detector_group_indices.is_null() {
        if group_count != 0 && group_count as usize != detector_count {
            return Err(format!("{group_count} groups for {detector_count} detectors without a group map"));
        }
        detector_count
    } else {
        group_count as usize
    };
    if effective_group_count == 0 {
        return Err("annual assessment requires at least one target group".into());
    }
    let groups = if detector_group_indices.is_null() {
        (0..detector_count as u32).collect()
    } else {
        read_u32_array(detector_group_indices, detector_count, "detector_group_indices")?
    };
    let types = read_u8_array(group_target_types, effective_group_count, "group_target_types")?;
    Ok((detector_count, effective_group_count, groups, types))
}

#[derive(Clone, Copy, Debug, Default)]
struct EvidenceRow {
    peak_0_15: f64,
    peak_15_30: f64,
    worst: Option<flare_core::S2WorstEvent>,
    segment: Option<flare_core::Segment>,
    available: bool,
    s2_pass: u8,
}

fn evidence_from_extras(
    extras: &flare_core::AnnualStandardExtras,
    group_count: usize,
) -> Vec<EvidenceRow> {
    (0..group_count).map(|group| EvidenceRow {
        peak_0_15: extras.s2_peak_b_0_15[group],
        peak_15_30: extras.s2_peak_b_15_30[group],
        worst: extras.s2_worst_luminance[group],
        segment: extras.s2_worst_segment[group],
        available: extras.s2_evidence_available,
        s2_pass: extras.s2_pass[group],
    }).collect()
}

fn full_evidence(
    events: &FfiEvents,
    catalog: &SolarCatalog,
    groups: &[u32],
    types: &[u8],
    group_count: usize,
    time_stride: u32,
) -> Result<Vec<EvidenceRow>, String> {
    let (_, extras) = counted_annual_analysis_standard_strided(
        &events.store,
        catalog,
        groups,
        types,
        flare_core::STANDARD_CN_SHANGHAI,
        false,
        time_stride,
    )
    .map_err(|error| error.to_string())?;
    Ok((0..group_count).map(|group| EvidenceRow {
        peak_0_15: extras.s2_peak_b_0_15[group],
        peak_15_30: extras.s2_peak_b_15_30[group],
        worst: extras.s2_worst_luminance[group],
        segment: extras.s2_worst_segment[group],
        available: extras.s2_evidence_available,
        s2_pass: extras.s2_pass[group],
    }).collect())
}

fn summary_evidence(
    summary: &flare_core::SummaryStore,
    groups: &[u32],
    group_count: usize,
) -> Result<Vec<EvidenceRow>, String> {
    let mut rows = vec![EvidenceRow::default(); group_count];
    for (detector, &group) in groups.iter().enumerate() {
        let group = group as usize;
        if group >= group_count {
            return Err("summary assessment group is out of range".into());
        }
        let row = summary.s2_rows[detector];
        rows[group] = EvidenceRow {
            peak_0_15: row.peak_b_0_15,
            peak_15_30: row.peak_b_15_30,
            worst: row.worst_luminance,
            segment: row.worst_segment,
            available: row.evidence_available,
            s2_pass: row.pass,
        };
    }
    Ok(rows)
}

fn write_empty_worst(buffers: &FlareAnnualAssessmentBuffersV1, group: usize) {
    unsafe {
        write_value(buffers.worst_b, group, f64::NAN);
        write_value(buffers.worst_limit, group, f64::NAN);
        write_value(buffers.worst_excess_ratio, group, f64::NAN);
        write_value(buffers.worst_elevation_deg, group, f64::NAN);
        write_value(buffers.worst_detector, group, u32::MAX);
        write_value(buffers.worst_sequence, group, u32::MAX);
        write_value(buffers.worst_time_index, group, u32::MAX);
        write_value(buffers.worst_first_face, group, u32::MAX);
        write_value(buffers.worst_tier, group, 0);
        write_value(buffers.worst_segment_start_microseconds, group, 0);
        write_value(buffers.worst_segment_end_microseconds, group, 0);
    }
}

fn coverage_for_run(events: &FfiEvents) -> u8 {
    if events.diagnostics.adaptive.incomplete {
        ASSESSMENT_COVERAGE_INCOMPLETE
    } else {
        ASSESSMENT_COVERAGE_COMPLETE
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_assessment(
    events: &FfiEvents,
    catalog: &SolarCatalog,
    standard: u32,
    time_stride: u32,
    detector_count: usize,
    group_count: usize,
    groups: Vec<u32>,
    types: Vec<u8>,
    buffers: &mut FlareAnnualAssessmentBuffersV1,
) -> Result<(), String> {
    let evidence = if let Some(summary) = events.summary.as_ref() {
        summary_evidence(summary, &groups, group_count)?
    } else {
        full_evidence(events, catalog, &groups, &types, group_count, time_stride)?
    };
    let full_analysis = if events.summary.is_none()
        && standard == flare_core::STANDARD_CN_NATIONAL as u32
    {
        Some(counted_annual_analysis_standard_strided(
            &events.store,
            catalog,
            &groups,
            &types,
            standard as u8,
            false,
            time_stride,
        ).map_err(|error| error.to_string())?.0)
    } else {
        None
    };
    fill_assessment_with(
        events,
        standard,
        detector_count,
        group_count,
        &groups,
        &types,
        Some(&evidence),
        full_analysis.as_ref(),
        true,
        buffers,
    )
}

/// 1.12.2: shared assessment writer. `evidence = None` with
/// `write_evidence = false` is the internal lean mode used by S1/S3 batteries
/// that only consume the verdict/coverage fields and must not trigger the
/// separate standard-2 evidence sweep. The legacy public path always passes
/// evidence and `write_evidence = true`, preserving its full output.
#[allow(clippy::too_many_arguments)]
fn fill_assessment_with(
    events: &FfiEvents,
    standard: u32,
    detector_count: usize,
    group_count: usize,
    groups: &[u32],
    types: &[u8],
    evidence: Option<&[EvidenceRow]>,
    full_analysis: Option<&flare_core::AnnualAnalysis>,
    write_evidence: bool,
    buffers: &mut FlareAnnualAssessmentBuffersV1,
) -> Result<(), String> {
    let run_coverage = coverage_for_run(events);
    let summary = events.summary.as_ref();
    // Per-group accepted totals, accumulated in ascending detector order,
    // exactly matching the old per-group loops.
    let mut accepted_by_group = vec![0_u64; group_count];
    if let Some(summary) = summary {
        for detector in 0..detector_count {
            let group = groups[detector] as usize;
            if group < group_count {
                accepted_by_group[group] += summary.geom_rows[detector].event_count;
            }
        }
    } else {
        for detector in 0..detector_count {
            let group = groups[detector] as usize;
            if group < group_count {
                accepted_by_group[group] +=
                    events.store.events_of_detector(detector as u32).len() as u64;
            }
        }
    }
    for group in 0..group_count {
        let applicable = !(standard == flare_core::STANDARD_DE_LAI as u32
            && types[group] != flare_core::WINDOW_TYPE);
        let coverage = if applicable { run_coverage } else { ASSESSMENT_COVERAGE_NOT_APPLICABLE };
        let mut verdict = if !applicable || standard == flare_core::STANDARD_LEGACY as u32
            || standard == flare_core::STANDARD_DE_LAI as u32
        {
            ASSESSMENT_VERDICT_UNKNOWN
        } else if standard == flare_core::STANDARD_CN_SHANGHAI as u32 {
            let rows = evidence.ok_or_else(|| {
                "S2 evidence is required for an S2 assessment".to_string()
            })?;
            if rows[group].s2_pass == 0 {
                ASSESSMENT_VERDICT_FAIL
            } else {
                ASSESSMENT_VERDICT_PASS
            }
        } else if let Some(analysis) = full_analysis {
            let target = &analysis.targets[group];
            let failed = target.over30_count > 0 || target.prohibited;
            if failed { ASSESSMENT_VERDICT_FAIL } else { ASSESSMENT_VERDICT_PASS }
        } else {
            ASSESSMENT_VERDICT_UNKNOWN
        };
        if standard == flare_core::STANDARD_CN_NATIONAL as u32 {
            if let Some(summary) = summary {
                let mut failed = false;
                let mut found = false;
                for (detector, &mapped) in groups.iter().enumerate() {
                    if mapped as usize != group {
                        continue;
                    }
                    found = true;
                    let row = &summary.annual_by_std[standard as usize][detector];
                    failed |= row.over30_days > 0 || row.prohibited != 0;
                }
                if !found {
                    return Err("summary assessment has no detector for a target".into());
                }
                verdict = if failed { ASSESSMENT_VERDICT_FAIL } else { ASSESSMENT_VERDICT_PASS };
            }
        }
        if coverage == ASSESSMENT_COVERAGE_INCOMPLETE && verdict == ASSESSMENT_VERDICT_PASS {
            verdict = ASSESSMENT_VERDICT_UNKNOWN;
        }
        let accepted = accepted_by_group[group];
        let (retained, summarized) = if summary.is_some() {
            (0, accepted)
        } else {
            (accepted, 0)
        };
        unsafe {
            write_value(buffers.rule_version, group, FLARE_RULE_VERSION_CODE);
            write_value(buffers.applicability, group, u8::from(applicable));
            write_value(buffers.coverage_status, group, coverage);
            write_value(buffers.evaluation_verdict, group, verdict);
            write_value(buffers.accepted_total, group, accepted);
            write_value(buffers.retained_rows, group, retained);
            write_value(buffers.summarized_total, group, summarized);
        }
        if !write_evidence {
            continue;
        }
        let rows = evidence.ok_or_else(|| {
            "S2 evidence is required for assessment evidence output".to_string()
        })?;
        let row = rows[group];
        let mut evidence_status = if types[group] != flare_core::WINDOW_TYPE {
            ASSESSMENT_COVERAGE_NOT_APPLICABLE
        } else if row.available {
            ASSESSMENT_COVERAGE_COMPLETE
        } else {
            ASSESSMENT_COVERAGE_UNSUPPORTED
        };
        if row.worst.is_some_and(|worst| worst.first_face == u32::MAX) {
            evidence_status = ASSESSMENT_COVERAGE_INCOMPLETE;
        }
        unsafe {
            write_value(buffers.evidence_status, group, evidence_status);
            write_value(buffers.peak_b_0_15, group,
                if row.available { row.peak_0_15 } else { f64::NAN });
            write_value(buffers.peak_b_15_30, group,
                if row.available { row.peak_15_30 } else { f64::NAN });
        }
        write_empty_worst(buffers, group);
        if let Some(worst) = row.worst {
            unsafe {
                write_value(buffers.worst_b, group, worst.luminance);
                write_value(buffers.worst_limit, group, worst.limit);
                write_value(buffers.worst_excess_ratio, group, worst.excess_ratio);
                write_value(buffers.worst_elevation_deg, group, worst.elevation_deg);
                write_value(buffers.worst_detector, group, worst.detector);
                write_value(buffers.worst_sequence, group, worst.sequence_index);
                write_value(buffers.worst_time_index, group, worst.time_index);
                write_value(buffers.worst_first_face, group, worst.first_face);
                write_value(buffers.worst_tier, group, worst.tier);
            }
        }
        if let Some(segment) = row.segment {
            unsafe {
                write_value(buffers.worst_segment_start_microseconds, group,
                    segment.start_microseconds);
                write_value(buffers.worst_segment_end_microseconds, group,
                    segment.end_microseconds);
            }
        }
    }
    Ok(())
}

fn fill_s2_buffers_from_extras(
    buffers: &mut FlareAnnualS2BuffersV1,
    extras: &flare_core::AnnualStandardExtras,
    group_count: usize,
) -> Result<(), String> {
    if buffers.struct_size < std::mem::size_of::<FlareAnnualS2BuffersV1>() as u32 {
        return Err(format!(
            "FlareAnnualS2BuffersV1.struct_size is {}, expected {}",
            buffers.struct_size,
            std::mem::size_of::<FlareAnnualS2BuffersV1>(),
        ));
    }
    if extras.s2_pass.len() != group_count {
        return Err("S2 extras were not produced".into());
    }
    buffers.group_count = group_count as u32;
    for group in 0..group_count {
        unsafe {
            write_value(buffers.time_fail, group, extras.s2_time_fail[group]);
            write_value(buffers.luminance_fail, group, extras.s2_luminance_fail[group]);
            write_value(buffers.pass, group, extras.s2_pass[group]);
            write_value(buffers.time_max_cont_min, group, extras.s2_time_max_cont_min[group]);
            write_value(buffers.peak_b_applicable, group, extras.s2_peak_b_applicable[group]);
            write_value(buffers.peak_b_violation, group, extras.s2_peak_b_violation[group]);
        }
    }
    Ok(())
}

#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn flare_annual_assessment_v1(
    events: *const c_void,
    catalog: *const c_void,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
    standard: u32,
    include_segments: u32,
    requested_time_stride: u32,
    out: *mut FlareAnnualBuffers,
    segment_capacity: usize,
    out_segments: *mut usize,
    extras: *mut FlareAnnualStandardBuffers,
    assessment: *mut FlareAnnualAssessmentBuffersV1,
) -> i32 {
    if assessment.is_null() || requested_time_stride == 0 || standard > 3 {
        return status(|| Err("assessment is null, stride is zero, or standard is outside 0..3".into()));
    }
    let assessment_ref = unsafe { &mut *assessment };
    if assessment_ref.struct_size < std::mem::size_of::<FlareAnnualAssessmentBuffersV1>() as u32 {
        return status(|| Err(format!(
            "FlareAnnualAssessmentBuffersV1.struct_size is {}, expected {}",
            assessment_ref.struct_size,
            std::mem::size_of::<FlareAnnualAssessmentBuffersV1>(),
        )));
    }
    if events.is_null() || catalog.is_null() {
        return status(|| Err("event or catalog handle is null".into()));
    }
    let events_ref = unsafe { &*events.cast::<FfiEvents>() };
    let (detector_count, effective_group_count, groups, types) =
        match identity_groups(events_ref, detector_group_indices, group_count, group_target_types) {
            Ok(value) => value,
            Err(error) => return status(|| Err(error)),
        };
    let effective_group_count_u32 = effective_group_count as u32;
    let code = annual_with_standard_impl(
        events,
        catalog,
        detector_group_indices,
        effective_group_count_u32,
        group_target_types,
        standard,
        include_segments,
        out,
        segment_capacity,
        out_segments,
        extras,
        requested_time_stride,
    );
    if code != 0 {
        return code;
    }
    let code = flare_annual_s2_v1(
        events,
        catalog,
        detector_group_indices,
        effective_group_count_u32,
        group_target_types,
        requested_time_stride,
        &mut assessment_ref.s2,
    );
    if code != 0 {
        return code;
    }
    assessment_ref.group_count = effective_group_count_u32;
    assessment_ref.standard = standard;
    assessment_ref.requested_time_stride = requested_time_stride;
    assessment_ref.effective_time_stride = requested_time_stride;
    let catalog_ref = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
    let result = fill_assessment(
        events_ref,
        catalog_ref,
        standard,
        requested_time_stride,
        detector_count,
        effective_group_count,
        groups,
        types,
        assessment_ref,
    );
    status(|| result)
}

/// 1.12.2 additive Annual bundle: one core analysis fills Annual rows/extras,
/// assessment verdict/coverage/accounting and (when requested) S2 channels +
/// evidence. A second standard-2 analysis is only run for a non-S2 public
/// assessment because the legacy assessment struct always exposes S2 evidence
/// fields; S1/S3 batteries pass include_s2_evidence = 0 and skip it entirely.
/// Output fields keep the exact arithmetic and write rules of the legacy
/// readers. When include_s2_evidence = 0 for standard != 2, evidence-dependent
/// assessment fields are not written (null or untouched).
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn flare_annual_bundle_v1(
    events: *const c_void,
    catalog: *const c_void,
    detector_group_indices: *const u32,
    group_count: u32,
    group_target_types: *const u8,
    standard: u32,
    include_segments: u32,
    requested_time_stride: u32,
    include_s2_evidence: u32,
    out: *mut FlareAnnualBuffers,
    segment_capacity: usize,
    out_segments: *mut usize,
    extras: *mut FlareAnnualStandardBuffers,
    assessment: *mut FlareAnnualAssessmentBuffersV1,
) -> i32 {
    if requested_time_stride == 0 || standard > 3 {
        return status(|| Err(
            "annual bundle: requested_time_stride is zero or standard is outside 0..3".into(),
        ));
    }
    if events.is_null() || catalog.is_null() {
        return status(|| Err("event or catalog handle is null".into()));
    }
    if !out.is_null() && out_segments.is_null() {
        return status(|| Err("out_segments is null with an Annual output buffer".into()));
    }
    let assessment_ref = if assessment.is_null() {
        None
    } else {
        let value = unsafe { &mut *assessment };
        if value.struct_size < std::mem::size_of::<FlareAnnualAssessmentBuffersV1>() as u32 {
            return status(|| Err(format!(
                "FlareAnnualAssessmentBuffersV1.struct_size is {}, expected {}",
                value.struct_size,
                std::mem::size_of::<FlareAnnualAssessmentBuffersV1>(),
            )));
        }
        if value.s2.struct_size < std::mem::size_of::<FlareAnnualS2BuffersV1>() as u32 {
            return status(|| Err(format!(
                "FlareAnnualS2BuffersV1.struct_size is {}, expected {}",
                value.s2.struct_size,
                std::mem::size_of::<FlareAnnualS2BuffersV1>(),
            )));
        }
        Some(value)
    };
    let events_ref = unsafe { &*events.cast::<FfiEvents>() };
    let catalog_ref = unsafe { &(*catalog.cast::<FfiCatalog>()).catalog };
    let (detector_count, effective_group_count, groups, types) =
        match identity_groups(events_ref, detector_group_indices, group_count, group_target_types) {
            Ok(value) => value,
            Err(error) => return status(|| Err(error)),
        };
    let effective_group_count_u32 = effective_group_count as u32;
    if events_ref.summary.is_some() {
        // Summary handles are O(D) copies; keep the existing validation and
        // S2/evidence paths, but do not run the Annual copy twice.
        let mut dummy_segments = 0_usize;
        let segments_ptr = if out_segments.is_null() {
            &mut dummy_segments as *mut usize
        } else {
            out_segments
        };
        if !out.is_null() || !out_segments.is_null() || assessment_ref.is_some() {
            let code = annual_with_standard_impl(
                events,
                catalog,
                detector_group_indices,
                effective_group_count_u32,
                group_target_types,
                standard,
                include_segments,
                out,
                if out.is_null() { 0 } else { segment_capacity },
                segments_ptr,
                extras,
                requested_time_stride,
            );
            if code != 0 {
                return code;
            }
        }
        if let Some(assessment_ref) = assessment_ref {
            let code = flare_annual_s2_v1(
                events,
                catalog,
                detector_group_indices,
                effective_group_count_u32,
                group_target_types,
                requested_time_stride,
                &mut assessment_ref.s2,
            );
            if code != 0 {
                return code;
            }
            assessment_ref.group_count = effective_group_count_u32;
            assessment_ref.standard = standard;
            assessment_ref.requested_time_stride = requested_time_stride;
            assessment_ref.effective_time_stride = requested_time_stride;
            let result = fill_assessment(
                events_ref,
                catalog_ref,
                standard,
                requested_time_stride,
                detector_count,
                effective_group_count,
                groups,
                types,
                assessment_ref,
            );
            return status(|| result);
        }
        return 0;
    }

    let annual_requested = !out.is_null() || !out_segments.is_null();
    let assessment_requested = assessment_ref.is_some();
    let needs_requested_analysis = annual_requested
        || !extras.is_null()
        || (assessment_requested
            && (standard == flare_core::STANDARD_CN_NATIONAL as u32
                || standard == flare_core::STANDARD_CN_SHANGHAI as u32));
    let requested_analysis = if needs_requested_analysis {
        let analysis_segments = include_segments != 0
            && (!out.is_null() || !out_segments.is_null());
        match counted_annual_analysis_standard_strided(
            &events_ref.store,
            catalog_ref,
            &groups,
            &types,
            standard as u8,
            analysis_segments,
            requested_time_stride,
        ) {
            Ok(pair) => Some(pair),
            Err(error) => return status(|| Err(error.to_string())),
        }
    } else {
        None
    };
    if let Some((analysis, standard_extras)) = requested_analysis.as_ref() {
        if annual_requested || !extras.is_null() {
            if let Err(error) = write_annual_analysis_outputs(
                detector_count,
                analysis,
                standard_extras,
                out,
                segment_capacity,
                out_segments,
                extras,
            ) {
                return status(|| Err(error));
            }
        }
    }
    if let Some(assessment_ref) = assessment_ref {
        let write_evidence = standard == flare_core::STANDARD_CN_SHANGHAI as u32
            || include_s2_evidence != 0;
        let separate_evidence = if write_evidence
            && standard != flare_core::STANDARD_CN_SHANGHAI as u32
        {
            match counted_annual_analysis_standard_strided(
                &events_ref.store,
                catalog_ref,
                &groups,
                &types,
                flare_core::STANDARD_CN_SHANGHAI,
                false,
                requested_time_stride,
            ) {
                Ok((_, standard_extras)) => Some(standard_extras),
                Err(error) => return status(|| Err(error.to_string())),
            }
        } else {
            None
        };
        let evidence_extras: Option<&flare_core::AnnualStandardExtras> =
            if standard == flare_core::STANDARD_CN_SHANGHAI as u32 {
                requested_analysis.as_ref().map(|(_, extras)| extras)
            } else {
                separate_evidence.as_ref()
            };
        let evidence_rows = if write_evidence {
            match evidence_extras {
                Some(extras) => Some(evidence_from_extras(extras, effective_group_count)),
                None => return status(|| Err("S2 evidence analysis was not produced".into())),
            }
        } else {
            None
        };
        if write_evidence {
            if let Some(extras) = evidence_extras {
                if let Err(error) = fill_s2_buffers_from_extras(
                    &mut assessment_ref.s2,
                    extras,
                    effective_group_count,
                ) {
                    return status(|| Err(error));
                }
            }
        } else {
            assessment_ref.s2.group_count = effective_group_count_u32;
        }
        assessment_ref.group_count = effective_group_count_u32;
        assessment_ref.standard = standard;
        assessment_ref.requested_time_stride = requested_time_stride;
        assessment_ref.effective_time_stride = requested_time_stride;
        let full_analysis = requested_analysis.as_ref().map(|(analysis, _)| analysis);
        if let Err(error) = fill_assessment_with(
            events_ref,
            standard,
            detector_count,
            effective_group_count,
            &groups,
            &types,
            evidence_rows.as_deref(),
            full_analysis,
            write_evidence,
            assessment_ref,
        ) {
            return status(|| Err(error));
        }
    }
    0
}
