//! Bounded C2 pages. Store the sun intervals once, in catalog coordinates.
//! The shader projects each visited node into the first group's frame. The
//! bounds table therefore scales with the catalog, not sequences * catalog.
use crate::gpu_cull::GpuCullStatic;

struct Page {
    low: [f32; 3],
    high: [f32; 3],
    start: u32,
    end: u32,
}

// Preorder, no stack on the device. Internal nodes store (0, escape index),
// leaves store (start + 1, end) as bit patterns in the two fourth lanes.
fn emit(pages: &mut [Page], tree: &mut Vec<[f32; 4]>) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in pages.iter() {
        for k in 0..3 {
            lo[k] = lo[k].min(p.low[k]);
            hi[k] = hi[k].max(p.high[k]);
        }
    }
    let pos = tree.len();
    tree.push([lo[0], lo[1], lo[2], 0.0]);
    tree.push([hi[0], hi[1], hi[2], 0.0]);
    if pages.len() == 1 {
        tree[pos][3] = f32::from_bits(pages[0].start + 1);
        tree[pos + 1][3] = f32::from_bits(pages[0].end);
    } else {
        let axis = (0..3)
            .max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b])))
            .unwrap();
        let mid = pages.len() / 2;
        pages.select_nth_unstable_by(mid, |a, b| {
            (a.low[axis] + a.high[axis])
                .total_cmp(&(b.low[axis] + b.high[axis]))
                .then(a.start.cmp(&b.start))
        });
        let (left, right) = pages.split_at_mut(mid);
        emit(left, tree);
        emit(right, tree);
        tree[pos + 1][3] = f32::from_bits(tree.len() as u32);
    }
}

pub(crate) fn build(input: &GpuCullStatic<'_>, capacity: usize) -> Option<Vec<[f32; 4]>> {
    let grid = input.grid;
    let count = grid.cell_times.len();
    if count == 0
        || count > u32::MAX as usize
        || grid.cell_start.first() != Some(&0)
        || grid.cell_start.last().copied()? as usize != count
        || grid.cell_start.windows(2).any(|r| r[0] > r[1])
        || input.sequences.iter().any(|s| s.is_empty() || s.len() > 4)
    {
        return None;
    }
    let mut tree = Vec::new();
    // A tight local box avoids the large empty lobes of world AABBs on tilted
    // facades. Reuse axes and extents across all detectors and all chains.
    let group_slots = input.groups.len().checked_mul(4)?;
    let page_limit = capacity.min(u32::MAX as usize).checked_sub(group_slots)? / 4;
    if page_limit == 0 {
        return None;
    }
    for (g, group) in input.groups.iter().enumerate() {
        let n = group.normal;
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if !len.is_finite() || (len - 1.0).abs() > 1e-5 {
            return None;
        }
        let mut u = if n[2].abs() < 0.9 {
            [-n[1], n[0], 0.0]
        } else {
            [0.0, -n[2], n[1]]
        };
        let norm = u.iter().map(|x| x * x).sum::<f64>().sqrt();
        for x in &mut u {
            *x /= norm;
        }
        let v = [
            n[1] * u[2] - n[2] * u[1],
            n[2] * u[0] - n[0] * u[2],
            n[0] * u[1] - n[1] * u[0],
        ];
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut magnitude = 1.0_f64;
        for &t in &input.group_triangles[g] {
            let tri = &input.triangles[t as usize];
            for p in [tri.a, tri.b, tri.c] {
                let delta: [f64; 3] = std::array::from_fn(|i| p[i] - group.point[i]);
                for (k, axis) in [u, v, n].iter().enumerate() {
                    if !p[k].is_finite() {
                        return None;
                    }
                    magnitude = magnitude.max(p[k].abs()).max(group.point[k].abs());
                    let r = delta[0] * axis[0] + delta[1] * axis[1] + delta[2] * axis[2];
                    lo[k] = lo[k].min(r);
                    hi[k] = hi[k].max(r);
                }
            }
        }
        // Include Moller barycentric slack and f32 projection roundoff.
        let pad = magnitude * 32.0 * f32::EPSILON as f64;
        tree.push([u[0] as f32, u[1] as f32, u[2] as f32, 0.0]);
        tree.push([v[0] as f32, v[1] as f32, v[2] as f32, 0.0]);
        for (edge, sign) in [(lo, -1.0), (hi, 1.0)] {
            let mut a = [0.0; 4];
            for k in 0..3 {
                let slack = 4.0 * f64::from(input.bary_epsilon.abs()) * (hi[k] - lo[k]);
                a[k] = (edge[k] + sign * (pad + slack)) as f32;
            }
            tree.push(a);
        }
    }
    // Align the usual leaves with legacy cells. For smaller budgets grow
    // contiguous CSR pages and emit their intersecting 64-lane pieces lazily.
    let normal_pages: usize = grid
        .cell_start
        .windows(2)
        .map(|r| ((r[1] - r[0]) as usize).div_ceil(64))
        .sum();
    let mut pages = Vec::new();
    let mut page = |start: usize, end: usize| -> Option<()> {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for &time in &grid.cell_times[start..end] {
            let sun = input.suns.get(time as usize)?;
            let norm2 = sun.iter().map(|x| x * x).sum::<f64>();
            if !norm2.is_finite() || (norm2 - 1.0).abs() > 1e-5 {
                return None;
            }
            for k in 0..3 {
                low[k] = low[k].min(sun[k] as f32);
                high[k] = high[k].max(sun[k] as f32);
            }
        }
        pages.push(Page {
            low,
            high,
            start: start as u32,
            end: end as u32,
        });
        Some(())
    };
    if normal_pages <= page_limit {
        for r in grid.cell_start.windows(2) {
            for start in (r[0] as usize..r[1] as usize).step_by(64) {
                page(start, (start + 64).min(r[1] as usize))?;
            }
        }
    } else {
        let stride = count.div_ceil(page_limit).div_ceil(64) * 64;
        for start in (0..count).step_by(stride) {
            page(start, (start + stride).min(count))?;
        }
    }
    emit(&mut pages, &mut tree);
    debug_assert!(tree.len() <= capacity);
    Some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flare_core::{CullGroup, CullTriangle, SkyGrid};

    #[test]
    fn limited_pages_partition_csr_and_preserve_intervals() {
        let suns = (0..193)
            .map(|i| {
                let angle = i as f64 * 0.071;
                [angle.cos(), angle.sin(), 0.0]
            })
            .collect::<Vec<_>>();
        let grid = SkyGrid {
            azimuth_cells: 4,
            altitude_cells: 1,
            cell_start: vec![0, 0, 1, 128, 193],
            cell_times: (0..193).rev().collect(),
        };
        let groups = [CullGroup {
            normal: [1., 0., 0.],
            point: [1., 0., 0.],
        }];
        let facet = CullTriangle {
            a: [1., 0., 0.],
            b: [1., 1., 0.],
            c: [1., 0., 1.],
        };
        let prepare = |suns, capacity| {
            build(
                &GpuCullStatic {
                    suns,
                    illuminances: &[],
                    groups: &groups,
                    sequences: &[vec![0]],
                    group_triangles: &[vec![0, 1]],
                    triangles: &[facet, facet],
                    grid: &grid,
                    bary_epsilon: 1e-5,
                    vram_budget_mb: 0,
                    triangle_faces_identity: true,
                    c2_zenith_safe: false,
                    mixed_cull: false,
                },
                capacity,
            )
        };
        assert!(prepare(&suns, 7).is_none());
        for pages in [1, 2, 3, 4, 5, 12] {
            let table = prepare(&suns, 4 + pages * 4).unwrap();
            assert!(table.len() <= 4 + pages * 4);
            let mut coverage = vec![0u8; suns.len()];
            for j in (4..table.len()).step_by(2) {
                let a = table[j][3].to_bits() as usize;
                let b = table[j + 1][3].to_bits() as usize;
                if a == 0 {
                    assert!(b > j + 2 && b <= table.len() && b % 2 == 0);
                    for k in (j + 2..b).step_by(2) {
                        for axis in 0..3 {
                            assert!(table[j][axis] <= table[k][axis]);
                            assert!(table[j + 1][axis] >= table[k + 1][axis]);
                        }
                    }
                    continue;
                }
                for slot in a - 1..b {
                    coverage[slot] += 1;
                    for axis in 0..3 {
                        let v = suns[grid.cell_times[slot] as usize][axis] as f32;
                        assert!(table[j][axis] <= v && v <= table[j + 1][axis]);
                    }
                }
            }
            assert!(coverage.iter().all(|&n| n == 1));
        }
        let mut invalid = suns.clone();
        invalid[3][0] = f64::NAN;
        assert!(prepare(&invalid, 8).is_none());
    }
}
