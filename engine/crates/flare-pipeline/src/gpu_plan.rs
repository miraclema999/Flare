//! Optional legacy-cull preflight. The table chooses boundaries only.
//! Even a zero-cost range is dispatched and subject to all normal guards.
use super::{GpuWorkRange, SolveInput};
use flare_vulkan::GpuLoadPlan;
use std::ops::Range;

#[derive(Clone, Copy, Default, Debug)]
struct Cost {
    times: u64,
    items: u64,
    isolate: bool,
}

impl Cost {
    fn pair(row: &[u32; 4], limit: u32) -> Self {
        Self {
            times: row[0].into(),
            items: row[1].into(),
            isolate: row[0] > limit,
        }
    }
    fn add(self, rhs: Self) -> Self {
        Self {
            times: self.times.saturating_add(rhs.times),
            items: self.items.saturating_add(rhs.items),
            isolate: self.isolate || rhs.isolate,
        }
    }
}

/// Keep global order. A single oversized row becomes its own range and
/// remains eligible for the lower-level splitter (including clipped CSR).
fn pack(costs: impl Iterator<Item = Cost>, plan: &GpuLoadPlan) -> Vec<Range<usize>> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut end = 0;
    let mut sum = Cost::default();
    for cost in costs {
        let next = sum.add(cost);
        if start < end
            && (next.times > plan.times_cap.into()
                || next.items > plan.item_cap.into()
                || next.isolate)
        {
            result.push(start..end);
            sum = cost;
            start = end;
        } else {
            sum = next;
        }
        end += 1;
    }
    if start < end {
        result.push(start..end);
    }
    result
}

pub(super) fn detectors(initial: GpuWorkRange, plan: &GpuLoadPlan) -> Vec<GpuWorkRange> {
    let costs = plan.pairs.chunks_exact(initial.seq_end).map(|row| {
        row.iter()
            .map(|p| Cost::pair(p, plan.pair_cap))
            .fold(Cost::default(), Cost::add)
    });
    pack(costs, plan)
        .into_iter()
        .rev()
        .map(|part| GpuWorkRange {
            det_start: initial.det_start + part.start,
            det_end: initial.det_start + part.end,
            ..initial
        })
        .collect()
}

pub(super) fn sequences(
    initial: GpuWorkRange,
    plan: &GpuLoadPlan,
    base: usize,
) -> Vec<GpuWorkRange> {
    let offset = (initial.det_start - base) * initial.seq_end;
    let row = &plan.pairs[offset..offset + initial.seq_end];
    // Triangle stripes in the legacy shader handle the per-invocation cap.
    // Splitting by pair here would serialize thousands of independent jobs.
    let costs = row.iter().map(|p| Cost::pair(p, u32::MAX));
    pack(costs, plan)
        .into_iter()
        .rev()
        .map(|part| GpuWorkRange {
            seq_start: part.start,
            seq_end: part.end,
            ..initial
        })
        .collect()
}

pub(super) fn report(plan: &GpuLoadPlan, input: &SolveInput<'_>, ids: &[usize], elapsed: f64) {
    let mut orders = [(0usize, 0u64, Cost::default()); 4];
    let mut groups = vec![Cost::default(); input.groups.len()];
    let mut seqs = vec![Cost::default(); input.sequences.len()];
    let mut detectors = vec![Cost::default(); ids.len()];
    let mut peak_t = (0u32, 0usize, 0usize);
    let mut peak_i = peak_t;
    let mut peak_tri = peak_t;
    let mut total = Cost::default();
    let mut saturated = false;
    for (s, chain) in input.sequences.iter().enumerate() {
        let Some(&first) = chain.first() else {
            continue;
        };
        let order = &mut orders[chain.len().min(4) - 1];
        order.0 += 1;
        order.1 += input.group_triangles[first as usize].len() as u64;
        for (d, &id) in ids.iter().enumerate() {
            let p = &plan.pairs[d * seqs.len() + s];
            let c = Cost::pair(p, plan.pair_cap);
            order.2 = order.2.add(c);
            groups[first as usize] = groups[first as usize].add(c);
            seqs[s] = seqs[s].add(c);
            detectors[d] = detectors[d].add(c);
            total = total.add(c);
            peak_t = peak_t.max((p[0], id, s));
            peak_i = peak_i.max((p[1], id, s));
            peak_tri = peak_tri.max((p[2], id, s));
            saturated |= p.contains(&u32::MAX);
        }
    }
    let peak = |values: &[Cost], global: Option<&[usize]>| {
        let mut times = (0u64, 0usize);
        let mut items = times;
        for (idx, c) in values.iter().enumerate() {
            let id = global.map_or(idx, |a| a[idx]);
            times = times.max((c.times, id));
            items = items.max((c.items, id));
        }
        (times, items)
    };
    let r = &plan.reasons;
    eprintln!("[gpu_plan] elapsed={elapsed:.6} times={} items={} saturated={saturated} regular={} degenerate={} short={} mapped={} plane={} scaled={} near_coplanar={} axis={} zenith={} horizontal={} plane_skip={} behind={}",
        total.times,total.items,r[0],r[1],r[2],r[3],r[4],r[5],r[6],r[7],r[8],r[9],r[13],r[14]);
    for (i, (count, tri, cost)) in orders.iter().enumerate() {
        eprintln!(
            "[gpu_plan] order={} sequences={count} first_triangles={tri} times={} items={}",
            i + 1,
            cost.times,
            cost.items
        );
    }
    eprintln!("[gpu_plan] peak_detector={:?} peak_sequence={:?} peak_group={:?} pair_times={peak_t:?} pair_items={peak_i:?} triangle_times={peak_tri:?}",
         peak(&detectors,Some(ids)), peak(&seqs,None), peak(&groups,None));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_and_empty_rows_are_never_omitted() {
        let plan = GpuLoadPlan {
            pairs: vec![],
            reasons: vec![],
            rectangles: vec![],
            times_cap: 15,
            item_cap: 4,
            pair_cap: 11,
        };
        let rows = [
            [0, 0, 0, 0],
            [7, 2, 0, 0],
            [9, 2, 0, 0],
            [1, 3, 0, 0],
            [12, 1, 0, 0],
            [u32::MAX, 1, 0, 0],
            [0, 0, 0, 0],
        ];
        let parts = pack(rows.iter().map(|p| Cost::pair(p, plan.pair_cap)), &plan);
        assert_eq!(parts, vec![0..2, 2..3, 3..4, 4..5, 5..6, 6..7]);
    }
}
