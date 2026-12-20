//! Opt-in, bounded solve diagnostics. Disabled runs allocate no path samples.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolveCoverageCounters {
    pub generated: Option<u64>,
    pub traced: Option<u64>,
    pub sequence_matched: Option<u64>,
    pub valid_fields: Option<u64>,
    pub unique: Option<u64>,
    pub disk_accepted: Option<u64>,
    pub stored: Option<u64>,
    pub summarized: Option<u64>,
}

fn add(slot: &mut Option<u64>, value: u64) {
    *slot = Some(slot.unwrap_or(0) + value);
}

impl SolveCoverageCounters {
    pub fn add_generated(&mut self, value: u64) { add(&mut self.generated, value); }
    pub fn add_traced(&mut self, value: u64) { add(&mut self.traced, value); }
    pub fn add_sequence_matched(&mut self, value: u64) { add(&mut self.sequence_matched, value); }
    pub fn add_valid_fields(&mut self, value: u64) { add(&mut self.valid_fields, value); }
    pub fn add_unique(&mut self, value: u64) { add(&mut self.unique, value); }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraceSampleRecord {
    pub backend: &'static str,
    pub detector: u32,
    pub time: u32,
    pub sequence: u32,
    pub hit_triangles: Vec<u32>,
    pub direction: [f64; 3],
    pub rule_direction: [f64; 3],
    pub eye: [f64; 3],
    pub sun: [f64; 3],
    pub throughput: f64,
    pub distance: f64,
    pub luminance: f64,
    pub theta: f64,
    pub flags: u8,
    pub fill: f64,
    pub limit: f64,
    pub accepted: bool,
    pub reason: &'static str,
}

fn array3(value: [f64; 3]) -> String {
    format!("[{:.17e},{:.17e},{:.17e}]", value[0], value[1], value[2])
}

impl TraceSampleRecord {
    pub fn to_json(&self) -> String {
        let faces = self.hit_triangles.iter().map(u32::to_string)
            .collect::<Vec<_>>().join(",");
        format!(
            "{{\"backend\":\"{}\",\"detector\":{},\"time\":{},\"sequence\":{},\"hit_triangles\":[{}],\"direction\":{},\"rule_direction\":{},\"eye\":{},\"sun\":{},\"throughput\":{:.17e},\"distance\":{:.17e},\"luminance\":{:.17e},\"theta\":{:.17e},\"flags\":{},\"fill\":{:.17e},\"limit\":{:.17e},\"accepted\":{},\"reason\":\"{}\"}}",
            self.backend,
            self.detector,
            self.time,
            self.sequence,
            faces,
            array3(self.direction),
            array3(self.rule_direction),
            array3(self.eye),
            array3(self.sun),
            self.throughput,
            self.distance,
            self.luminance,
            self.theta,
            self.flags,
            self.fill,
            self.limit,
            self.accepted,
            self.reason,
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct SolveDiagnostics {
    pub counters: SolveCoverageCounters,
    pub samples: Vec<TraceSampleRecord>,
    pub dropped_samples: u64,
    pub adaptive: crate::AdaptiveSamplingReport,
}

pub struct DiagnosticSink {
    modulus: u32,
    cap: usize,
    records: Mutex<Vec<TraceSampleRecord>>,
    dropped: AtomicU64,
}

impl DiagnosticSink {
    pub fn from_env() -> Self {
        let modulus = std::env::var("FLARE_TRACE_SAMPLE_MODULUS")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or_else(|| {
                if std::env::var("FLARE_TRACE_SAMPLE").as_deref() == Ok("1") { 1 } else { 0 }
            });
        let cap = std::env::var("FLARE_TRACE_SAMPLE_CAP")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(4096)
            .min(100_000);
        Self {
            modulus,
            cap,
            records: Mutex::new(Vec::new()),
            dropped: AtomicU64::new(0),
        }
    }

    pub fn enabled(&self) -> bool {
        self.modulus != 0
    }

    pub fn sampled(&self, detector: u32, time: u32, sequence: u32) -> bool {
        if self.modulus == 0 {
            return false;
        }
        let mut value = u64::from(detector)
            | (u64::from(time) << 21)
            | (u64::from(sequence) << 42);
        value ^= value >> 30;
        value = value.wrapping_mul(0xbf58476d1ce4e5b9);
        value ^= value >> 27;
        value = value.wrapping_mul(0x94d049bb133111eb);
        value ^= value >> 31;
        value % u64::from(self.modulus) == 0
    }

    pub fn push(&self, record: TraceSampleRecord) {
        let mut records = self.records.lock().expect("diagnostic sink lock");
        if records.len() < self.cap {
            records.push(record);
        } else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn finish(self, counters: SolveCoverageCounters) -> SolveDiagnostics {
        let mut samples = self.records.into_inner().expect("diagnostic sink lock");
        samples.sort_by(|first, second| {
            (first.detector, first.time, first.sequence, first.reason)
                .cmp(&(second.detector, second.time, second.sequence, second.reason))
                .then_with(|| first.hit_triangles.cmp(&second.hit_triangles))
        });
        SolveDiagnostics {
            counters,
            samples,
            dropped_samples: self.dropped.load(Ordering::Relaxed),
            adaptive: crate::AdaptiveSamplingReport::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(reason: &'static str) -> TraceSampleRecord {
        TraceSampleRecord {
            backend: "test",
            detector: 1,
            time: 2,
            sequence: 3,
            hit_triangles: vec![4, 5],
            direction: [1.0, 0.0, 0.0],
            rule_direction: [1.0, 0.0, 0.0],
            eye: [0.0, 1.0, 0.0],
            sun: [0.0, 0.0, 1.0],
            throughput: 0.5,
            distance: 10.0,
            luminance: 2500.0,
            theta: 15.0,
            flags: 3,
            fill: 0.25,
            limit: 0.266,
            accepted: false,
            reason,
        }
    }

    #[test]
    fn rejected_sample_json_and_cap_are_explicit() {
        let sink = DiagnosticSink {
            modulus: 1,
            cap: 1,
            records: Mutex::new(Vec::new()),
            dropped: AtomicU64::new(0),
        };
        assert!(sink.sampled(1, 2, 3));
        sink.push(record("solar_disk"));
        sink.push(record("accepted"));
        let diagnostics = sink.finish(SolveCoverageCounters {
            generated: Some(4),
            ..SolveCoverageCounters::default()
        });
        assert_eq!(diagnostics.counters.generated, Some(4));
        assert_eq!(diagnostics.samples.len(), 1);
        assert_eq!(diagnostics.dropped_samples, 1);
        let json = diagnostics.samples[0].to_json();
        assert!(json.contains("\"reason\":\"solar_disk\""));
        assert!(json.contains("\"accepted\":false"));
        assert!(json.contains("\"hit_triangles\":[4,5]"));
    }
}
